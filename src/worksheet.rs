//! Incremental worksheet XML → CSV conversion.
//!
//! Cells are parsed event-by-event and rows are written incrementally; the
//! worksheet is never materialized in memory. Memory use is bounded by the XML
//! scratch buffer, the current row, the current cell, and the CSV writer buffer -
//! all configurable via [`crate::workbook::Options`].

use std::io::{BufRead, Write};
use std::ops::ControlFlow;

use csv::WriterBuilder;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use tracing::{debug, instrument};

use crate::cell::{CellKind, convert_cell_value, parse_cell_ref};
use crate::error::{Error, Result};
use crate::shared_strings::SharedStringResolver;
use crate::styles::StyleInfo;
use crate::workbook::{Limits, Options};
use crate::xml::{TextBuf, attr_value};

/// The columns of a sheet's CSV, 1-based: from the first to the last that has a
/// value in any row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Columns {
    first: u32,
    last: u32,
}

/// Finds the columns of a sheet, or `None` if it has no values.
///
/// They must be known before the first row is written. Reading stops early once
/// the cells reach column A and the last column of `<dimension>`, usually in the
/// header row. The dimension alone is not enough: it also covers cells with only
/// formatting. If it is too small, rows beyond it come out longer than the rest.
#[instrument(level = "debug", skip_all)]
pub(crate) fn find_columns(reader: impl BufRead, options: &Options) -> Result<Option<Columns>> {
    let mut columns: Option<Columns> = None;
    let mut declared_last = None;
    read_sheet(reader, options, |item| {
        match item {
            Item::Dimension(range) => {
                // A single cell means nothing: streaming writers put `A1` there
                // before they know the size.
                declared_last = range
                    .split_once(':')
                    .and_then(|(_, last)| parse_cell_ref(last))
                    .filter(|last| last.row > 1)
                    .map(|last| last.col);
            }
            Item::Cell { col, .. } => {
                let found = columns.get_or_insert(Columns {
                    first: col,
                    last: col,
                });
                found.first = found.first.min(col);
                found.last = found.last.max(col);
                if found.first == 1 && Some(found.last) == declared_last {
                    return Ok(ControlFlow::Break(()));
                }
            }
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(columns)
}

/// Converts one worksheet XML stream, writing CSV records to `writer`.
///
/// Starts at the first row with a value and ends at the last. All rows have the
/// same number of fields.
#[instrument(level = "debug", skip_all)]
pub(crate) fn export_sheet_xml<W: Write>(
    reader: impl BufRead,
    columns: Columns,
    resolver: &dyn SharedStringResolver,
    styles: &[StyleInfo],
    is_1904: bool,
    writer: W,
    options: &Options,
) -> Result<()> {
    let mut wtr = WriterBuilder::new()
        .flexible(true)
        .delimiter(options.delimiter)
        .buffer_capacity(options.csv_buffer_size)
        .from_writer(writer);

    let width = (columns.last - columns.first + 1) as usize;
    let mut fields = vec![String::new(); width];
    let mut current_row = None;
    let mut is_header = true;

    read_sheet(reader, options, |item| {
        let Item::Cell { row, col, cell } = item else {
            return Ok(ControlFlow::Continue(()));
        };
        if current_row != Some(row) {
            if let Some(previous) = current_row {
                wtr.write_record(&fields)?;
                fields.truncate(width);
                fields.iter_mut().for_each(String::clear);
                is_header = false;
                for _ in previous + 1..row {
                    wtr.write_record(&fields)?;
                }
            }
            current_row = Some(row);
        }
        // Never before `first`: that is 1 unless the whole sheet was searched.
        let index = (col - columns.first) as usize;
        if index >= fields.len() {
            fields.resize(index + 1, String::new());
        }
        let value = convert_cell_value(
            cell.kind,
            &cell.text,
            cell.style.filter(|_| !is_header),
            is_header,
            styles,
            resolver,
            is_1904,
        )?;
        fields[index].clear();
        fields[index].push_str(&value);
        Ok(ControlFlow::Continue(()))
    })?;
    if current_row.is_some() {
        wtr.write_record(&fields)?;
    }
    wtr.flush()?;
    debug!(last_row = current_row, "Exported sheet to CSV");
    Ok(())
}

enum Item<'a> {
    /// The `ref` of `<dimension>`, such as `A1:AF2000`.
    Dimension(&'a str),
    /// A cell that has a value.
    Cell { row: u32, col: u32, cell: &'a Cell },
}

/// Calls `f` for the dimension and every cell with a value, in file order, until
/// it breaks.
fn read_sheet(
    reader: impl BufRead,
    options: &Options,
    mut f: impl FnMut(Item) -> Result<ControlFlow<()>>,
) -> Result<()> {
    let limits = &options.limits;
    let mut xml = Reader::from_reader(reader);
    let mut buf = Vec::with_capacity(options.xml_buffer_size);

    let mut row: u32 = 0;
    let mut col: u32 = 0;
    let mut cell = Cell::default();
    let mut in_text = false;
    let mut in_phonetic = false;
    let mut depth: usize = 0;
    let mut text = TextBuf::default();

    loop {
        match xml.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth > limits.max_xml_depth {
                    return Err(Error::LimitExceeded {
                        limit: "XML nesting depth",
                        value: depth as u64,
                        max: limits.max_xml_depth as u64,
                    });
                }
                match e.local_name().as_ref() {
                    "row" => {
                        row = row_number(&e, row, limits)?;
                        col = 0;
                    }
                    "c" => col = cell.start(&e, col, limits)?,
                    // The value is in `<v>` or `<is><t>`. `<f>` is the formula.
                    "v" => {
                        cell.has_v = true;
                        in_text = !cell.is_inline;
                    }
                    "is" => cell.start_inline(),
                    "t" => in_text = cell.is_inline && !in_phonetic,
                    "rPh" => in_phonetic = true,
                    "dimension" => read_dimension(&e, &mut f)?,
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => match e.local_name().as_ref() {
                "row" => row = row_number(&e, row, limits)?,
                "c" => col = cell.start(&e, col, limits)?,
                "v" => cell.has_v = true,
                "is" => cell.start_inline(),
                "dimension" => read_dimension(&e, &mut f)?,
                _ => {}
            },
            Ok(Event::End(e)) => {
                depth = depth.saturating_sub(1);
                match e.local_name().as_ref() {
                    "v" | "t" => {
                        if in_text {
                            text.finish_into(&mut cell.text);
                        }
                        in_text = false;
                    }
                    "rPh" => in_phonetic = false,
                    "c" if cell.has_value() => {
                        if f(Item::Cell {
                            row,
                            col,
                            cell: &cell,
                        })?
                        .is_break()
                        {
                            return Ok(());
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) if in_text => {
                text.push_text(&t);
                check_cell_size(cell.text.len() + text.len(), limits)?;
            }
            Ok(Event::GeneralRef(r)) if in_text => {
                text.push_ref(&r).map_err(|e| Error::Xml {
                    part: "worksheet",
                    source: e,
                })?;
                check_cell_size(cell.text.len() + text.len(), limits)?;
            }
            Ok(Event::Eof) => return Ok(()),
            Err(e) => {
                return Err(Error::Xml {
                    part: "worksheet",
                    source: e,
                });
            }
            _ => {}
        }
        buf.clear();
    }
}

fn check_cell_size(len: usize, limits: &Limits) -> Result<()> {
    if len > limits.max_cell_bytes {
        return Err(Error::LimitExceeded {
            limit: "cell size",
            value: len as u64,
            max: limits.max_cell_bytes as u64,
        });
    }
    Ok(())
}

/// The cell being read. Reused, so its text buffer is too.
#[derive(Default)]
struct Cell {
    kind: CellKind,
    style: Option<u32>,
    text: String,
    has_v: bool,
    is_inline: bool,
}

impl Cell {
    /// Starts a new cell and returns its 1-based column. Without a reference,
    /// which is allowed, that is the one after `previous_col`.
    fn start(&mut self, element: &BytesStart, previous_col: u32, limits: &Limits) -> Result<u32> {
        self.kind = CellKind::default();
        self.style = None;
        self.text.clear();
        self.has_v = false;
        self.is_inline = false;

        let mut col = previous_col + 1;
        for a in element.attributes().flatten() {
            match a.key.as_ref() {
                "r" => {
                    if let Some(r) = parse_cell_ref(&attr_value(&a)) {
                        col = r.col;
                    }
                }
                "t" => self.kind = CellKind::parse(&a.value),
                "s" => self.style = attr_value(&a).parse().ok(),
                _ => {}
            }
        }
        if col > limits.max_cols {
            return Err(Error::LimitExceeded {
                limit: "worksheet columns",
                value: col as u64,
                max: limits.max_cols as u64,
            });
        }
        Ok(col)
    }

    fn start_inline(&mut self) {
        self.is_inline = true;
        self.text.clear();
    }

    /// Cells without a value only carry formatting or a formula that was never
    /// calculated. An empty text is a value.
    fn has_value(&self) -> bool {
        match self.kind {
            _ if self.is_inline => true,
            CellKind::InlineText => false,
            CellKind::Text => self.has_v,
            _ => self.has_v && !self.text.is_empty(),
        }
    }
}

fn read_dimension(
    element: &BytesStart,
    f: &mut impl FnMut(Item) -> Result<ControlFlow<()>>,
) -> Result<()> {
    if let Some(range) = element
        .attributes()
        .flatten()
        .find(|a| a.key.as_ref() == "ref")
    {
        // Only cells can end the reading.
        let _ = f(Item::Dimension(&attr_value(&range)))?;
    }
    Ok(())
}

/// The 1-based number of a `<row>`: its `r` attribute, or else the next one.
fn row_number(element: &BytesStart, previous: u32, limits: &Limits) -> Result<u32> {
    let explicit = element
        .attributes()
        .flatten()
        .find(|a| a.key.as_ref() == "r")
        .and_then(|a| attr_value(&a).parse().ok());
    let row = explicit.unwrap_or(previous + 1);
    if row > limits.max_rows {
        return Err(Error::LimitExceeded {
            limit: "worksheet rows",
            value: row as u64,
            max: limits.max_rows as u64,
        });
    }
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::{export_sheet_xml as export, *};
    use crate::shared_strings::InMemorySharedStrings;
    use crate::workbook::Options;

    /// Finds the columns and converts, like `Workbook::export_sheet`.
    fn export_sheet_xml<W: Write>(
        xml: &[u8],
        resolver: &dyn SharedStringResolver,
        styles: &[StyleInfo],
        is_1904: bool,
        writer: W,
        options: &Options,
    ) -> Result<()> {
        match find_columns(xml, options)? {
            Some(columns) => export(xml, columns, resolver, styles, is_1904, writer, options),
            None => Ok(()),
        }
    }

    const WORKSHEET_XML: &str = r#"
        <worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
            <sheetData>
                <row r="1">
                    <c r="A1" t="s"><v>0</v></c>
                    <c r="B1" t="s"><v>1</v></c>
                </row>
                <row r="2">
                    <c r="A2"><v>10.123</v></c>
                    <c r="B2"><v>-20.456</v></c>
                </row>
            </sheetData>
        </worksheet>
    "#;

    #[test]
    fn test_geo_coordinate_parsing_from_xml() {
        let shared_strings = InMemorySharedStrings::from_table(vec![
            "origin_latitude".into(),
            "origin_longitude".into(),
        ]);
        let mut out = Vec::new();
        export_sheet_xml(
            WORKSHEET_XML.as_bytes(),
            &shared_strings,
            &[],
            false,
            &mut out,
            &Options::default(),
        )
        .unwrap();

        assert_eq!(
            String::from_utf8(out).unwrap(),
            "origin_latitude,origin_longitude\n10.123,-20.456\n"
        );
    }

    /// A writer that fails after emitting `n` bytes.
    struct FailingWriter {
        n: usize,
        failed: bool,
    }

    impl Write for FailingWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.failed {
                return Err(std::io::Error::other("writer failed"));
            }
            if self.n >= buf.len() {
                self.n -= buf.len();
                Ok(buf.len())
            } else {
                self.failed = true;
                Ok(self.n)
            }
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn writer_failures_propagate() {
        let shared_strings = InMemorySharedStrings::from_table(vec![
            "origin_latitude".into(),
            "origin_longitude".into(),
        ]);
        let mut out = FailingWriter {
            n: 8,
            failed: false,
        };
        let err = export_sheet_xml(
            WORKSHEET_XML.as_bytes(),
            &shared_strings,
            &[],
            false,
            &mut out,
            &Options::default(),
        )
        .unwrap_err();
        assert!(
            matches!(err, Error::Io(_)),
            "expected Io error, got {err:?}"
        );
    }

    #[test]
    fn oversized_cell_fails_explicitly() {
        let long = "x".repeat(64);
        let xml = format!(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
                <sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>{long}</t></is></c></row></sheetData>
            </worksheet>"#
        );
        let mut options = Options::default();
        options.limits.max_cell_bytes = 32;
        let err = export_sheet_xml(
            xml.as_bytes(),
            &InMemorySharedStrings::empty(),
            &[],
            false,
            Vec::new(),
            &options,
        )
        .unwrap_err();
        assert!(
            matches!(
                err,
                Error::LimitExceeded {
                    limit: "cell size",
                    ..
                }
            ),
            "expected LimitExceeded, got {err:?}"
        );
    }

    /// A deliberately slow writer: accepts one byte at a time and records the
    /// largest write the converter ever attempts.
    struct OneByteWriter {
        max_write: usize,
    }

    impl Write for OneByteWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.max_write = self.max_write.max(buf.len());
            Ok(1) // accept a single byte; the rest will be retried by write_all
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn slow_writers_receive_only_buffered_chunks() {
        // The converter must never attempt to write the whole CSV at once:
        // each write is bounded by the CSV writer's internal buffer, so slow
        // downstream consumers create backpressure instead of unbounded
        // buffering.
        let shared_strings = InMemorySharedStrings::from_table(
            (0..50).map(|i| format!("string_value_{i}")).collect(),
        );
        let xml = format!(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
                <sheetData>{}</sheetData>
            </worksheet>"#,
            (0..50)
                .map(|r| format!(
                    r#"<row r="{}"><c r="A{}" t="s"><v>{}</v></c><c r="B{}"><v>{}</v></c></row>"#,
                    r + 1,
                    r + 1,
                    r,
                    r + 1,
                    r
                ))
                .collect::<String>()
        );
        let options = Options {
            csv_buffer_size: 8 * 1024,
            ..Options::default()
        };
        let mut writer = OneByteWriter { max_write: 0 };
        export_sheet_xml(
            xml.as_bytes(),
            &shared_strings,
            &[],
            false,
            &mut writer,
            &options,
        )
        .unwrap();
        // csv::Writer flushes its internal buffer; single writes must never
        // exceed that buffer (plus one record's worth of slack).
        assert!(
            writer.max_write <= options.csv_buffer_size + 4096,
            "converter attempted a write of {} bytes",
            writer.max_write
        );
    }
}
