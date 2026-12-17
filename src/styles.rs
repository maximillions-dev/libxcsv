//! Style table parsing: determines which cell styles carry date values.

use std::collections::BTreeMap;

use quick_xml::events::Event;
use quick_xml::reader::Reader;
use tracing::{debug, instrument};

use crate::error::{Error, Result};

/// Style metadata relevant to CSV conversion.
#[derive(Debug, Clone, Default)]
pub struct StyleInfo {
    /// Dates and times of day.
    pub is_date: bool,
    /// Elapsed time, such as `[h]:mm`.
    pub is_duration: bool,
}

#[instrument(level = "debug", skip(reader))]
pub fn parse_styles<R: std::io::BufRead>(reader: R) -> Result<Vec<StyleInfo>> {
    let mut xml = Reader::from_reader(reader);
    let mut buf = Vec::new();
    let mut styles = Vec::new();
    let mut num_fmts = BTreeMap::new();
    let mut in_cell_xfs = false;

    // Helper closure to process attributes of an <xf> tag
    // `applyNumberFormat="0"` is ignored, as Excel does.
    let process_xf = |attrs: quick_xml::events::attributes::Attributes,
                      num_fmts: &BTreeMap<u32, String>|
     -> StyleInfo {
        let id = attrs
            .flatten()
            .find(|a| a.key.as_ref() == b"numFmtId")
            .and_then(|a| String::from_utf8_lossy(&a.value).parse::<u32>().ok());
        match id {
            Some(id) => match num_fmts.get(&id) {
                Some(code) => classify_format(code),
                None => StyleInfo {
                    is_date: matches!(id, 14..=22 | 45 | 47),
                    is_duration: id == 46,
                },
            },
            None => StyleInfo::default(),
        }
    };

    loop {
        match xml.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match e.name().as_ref() {
                b"numFmt" => {
                    let mut num_fmt_id = None;
                    let mut format_code = None;

                    e.attributes().flatten().for_each(|a| match a.key.as_ref() {
                        b"numFmtId" => {
                            num_fmt_id = String::from_utf8_lossy(&a.value).parse::<u32>().ok();
                        }
                        b"formatCode" => {
                            format_code = Some(String::from_utf8_lossy(&a.value).into_owned());
                        }
                        _ => {}
                    });

                    if let (Some(id), Some(code)) = (num_fmt_id, format_code) {
                        num_fmts.insert(id, code);
                    }
                    xml.read_to_end_into(e.name(), &mut Vec::new())
                        .map_err(|e| Error::Xml {
                            part: "styles",
                            source: e,
                        })?;
                }
                b"cellXfs" => in_cell_xfs = true,
                b"xf" if in_cell_xfs => {
                    styles.push(process_xf(e.attributes(), &num_fmts));
                    xml.read_to_end_into(e.name(), &mut Vec::new())
                        .map_err(|e| Error::Xml {
                            part: "styles",
                            source: e,
                        })?;
                }
                _ => {}
            },
            Ok(Event::Empty(e)) => match e.name().as_ref() {
                b"numFmt" => {
                    let mut num_fmt_id = None;
                    let mut format_code = None;

                    e.attributes().flatten().for_each(|a| match a.key.as_ref() {
                        b"numFmtId" => {
                            num_fmt_id = String::from_utf8_lossy(&a.value).parse::<u32>().ok();
                        }
                        b"formatCode" => {
                            format_code = Some(String::from_utf8_lossy(&a.value).into_owned());
                        }
                        _ => {}
                    });

                    if let (Some(id), Some(code)) = (num_fmt_id, format_code) {
                        num_fmts.insert(id, code);
                    }
                }
                b"xf" if in_cell_xfs => {
                    styles.push(process_xf(e.attributes(), &num_fmts));
                }
                _ => {}
            },
            Ok(Event::End(e)) => {
                if e.name().as_ref() == b"cellXfs" {
                    in_cell_xfs = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(Error::Xml {
                    part: "styles",
                    source: e,
                });
            }
            _ => {}
        }
        buf.clear();
    }
    debug!(style_count = styles.len(), "Parsed styles");
    Ok(styles)
}

/// Whether a number format code shows a date (`dd-mm-yyyy`) or elapsed time
/// (`[h]:mm`).
///
/// Decides as `qsv` does: by the first date letter outside brackets, quotes and
/// escapes, in the first section. `code` is the attribute as it is in the XML, so
/// a quote is `&quot;` and its `;` ends the section: formats with quoted text
/// before the first date letter are not dates.
fn classify_format(code: &str) -> StyleInfo {
    let date = StyleInfo {
        is_date: true,
        is_duration: false,
    };
    let mut is_escaped = false;
    let mut is_quoted = false;
    let mut brackets = 0u32;
    // `[h]`, `[mm]` and so on: only one letter, right after the bracket.
    let mut is_elapsed = false;
    // After an `A`, which may start `AM/PM` or `A/P`.
    let mut is_am_pm = false;
    let mut previous = ' ';

    for c in code.chars().map(|c| c.to_ascii_lowercase()) {
        match c {
            _ if is_escaped => is_escaped = false,
            _ if is_quoted => is_quoted = c != '"',
            '_' | '\\' => is_escaped = true,
            '"' => is_quoted = true,
            ';' => break,
            '[' => brackets += 1,
            ']' if brackets == 1 && is_elapsed => {
                return StyleInfo {
                    is_date: false,
                    is_duration: true,
                };
            }
            ']' => brackets = brackets.saturating_sub(1),
            _ if brackets > 0 => {
                is_elapsed = matches!(c, 'h' | 'm' | 's')
                    && (previous == '[' || (is_elapsed && previous == c));
            }
            'a' if !is_am_pm => is_am_pm = true,
            'p' | 'm' | '/' if is_am_pm => return date,
            'd' | 'm' | 'h' | 'y' | 's' if !is_am_pm => return date,
            _ => {}
        }
        previous = c;
    }
    StyleInfo::default()
}
