//! Cell references and cell value conversion.

use std::borrow::Cow;

use crate::error::Result;
use crate::shared_strings::SharedStringResolver;
use crate::styles::StyleInfo;

/// A resolved cell coordinate. Columns are 1-based (`A1` → col 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellRef {
    pub col: u32,
    pub row: u32,
}

pub(crate) fn col_to_index(col: &str) -> u32 {
    let mut n: u32 = 0;

    col.bytes().for_each(|b: u8| {
        if !b.is_ascii_uppercase() {
            return;
        }
        n = n * 26 + ((b - b'A' + 1) as u32);
    });

    n
}

pub(crate) fn parse_cell_ref(s: &str) -> Option<CellRef> {
    let mut col = String::new();
    let mut row = String::new();

    s.chars().for_each(|c| {
        if c.is_ascii_alphabetic() {
            col.push(c.to_ascii_uppercase());
        } else {
            row.push(c);
        }
    });

    if col.is_empty() || row.is_empty() {
        return None;
    }

    Some(CellRef {
        col: col_to_index(&col),
        row: row.parse().ok()?,
    })
}

const MS_PER_DAY: f64 = 86_400_000.0;

/// What a cell holds: its `t` attribute.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) enum CellKind {
    /// Also dates, which are numbers with a date format.
    #[default]
    Number,
    SharedString,
    /// The text of a formula, or an ISO 8601 date.
    Text,
    InlineText,
    Boolean,
    Error,
}

impl CellKind {
    pub(crate) fn parse(attribute: &[u8]) -> Self {
        match attribute {
            b"s" => Self::SharedString,
            b"str" | b"d" => Self::Text,
            b"inlineStr" => Self::InlineText,
            b"b" => Self::Boolean,
            b"e" => Self::Error,
            _ => Self::Number,
        }
    }
}

/// Formats an Excel serial date: `2026-01-22`, or `2026-01-22 08:00:00` when it
/// has a time, with milliseconds if there are any. Excel dates have no time zone.
fn format_date(serial: f64, is_1904: bool) -> Option<String> {
    // Days from each system's day 0 to 1970-01-01.
    let epoch_days = if is_1904 {
        24107.0
    } else if serial < 60.0 {
        // Excel has a 29 February 1900 (serial 60) that never existed, so dates
        // before it are one day later than counting back from today gives.
        25568.0
    } else {
        25569.0
    };

    // Rounded as a whole, so 23:59:59.9999 becomes the next day.
    let unix_ms = ((serial - epoch_days) * MS_PER_DAY).round();
    let datetime = chrono::DateTime::from_timestamp_millis(unix_ms as i64)?;
    let format = if unix_ms % MS_PER_DAY == 0.0 {
        "%Y-%m-%d"
    } else if unix_ms % 1000.0 == 0.0 {
        "%Y-%m-%d %H:%M:%S"
    } else {
        "%Y-%m-%d %H:%M:%S%.3f"
    };
    Some(datetime.format(format).to_string())
}

/// Formats an amount of days as an ISO 8601 duration, such as `PT129600S`.
fn format_duration(days: f64) -> Option<String> {
    let ms = (days * MS_PER_DAY).round() as i64;
    Some(chrono::TimeDelta::try_milliseconds(ms)?.to_string())
}

/// Files store numbers with 17 digits (`280.02999999999997`). This gives the
/// shortest text for the same number (`280.03`), with an exponent for whole
/// numbers beyond an i64 and fractions below 0.00001.
fn format_number(num: f64) -> String {
    if num.fract() == 0.0 && num.abs() < i64::MAX as f64 {
        return (num as i64).to_string();
    }
    let mut buffer = ryu::Buffer::new();
    let text = buffer.format(num);
    match text.split_once('e') {
        Some((digits, exponent)) if !exponent.starts_with('-') => format!("{digits}e+{exponent}"),
        _ => text.to_string(),
    }
}

/// The digits of a whole number that an f64 cannot hold exactly, such as an
/// 18-digit shipping code. Rounding those would make them point at something else.
fn exact_integer(stored: &str, num: f64) -> Option<String> {
    // All integers of up to 15 digits fit.
    if stored.len() <= 15 {
        return None;
    }
    let integer: i128 = stored.parse().ok()?;
    (num as i128 != integer).then(|| integer.to_string())
}

/// Converts the stored text of a cell that has a value into its CSV field.
///
/// `in_header` is for the first row, where numbers are written without their
/// format.
pub(crate) fn convert_cell_value<'a>(
    kind: CellKind,
    stored: &'a str,
    style: Option<u32>,
    in_header: bool,
    styles: &[StyleInfo],
    shared_strings: &'a dyn SharedStringResolver,
    is_1904: bool,
) -> Result<Cow<'a, str>> {
    Ok(match kind {
        // Out-of-range or unparseable indexes resolve to "" (lenient, preserved
        // from 0.1.x); genuine resolver errors propagate.
        CellKind::SharedString => match stored.trim().parse::<u32>() {
            Ok(index) => shared_strings.resolve(index)?,
            Err(_) => Cow::Borrowed(""),
        },
        CellKind::Boolean => match stored.trim() {
            "0" | "false" => Cow::Borrowed("false"),
            _ => Cow::Borrowed("true"),
        },
        CellKind::Text | CellKind::InlineText | CellKind::Error => Cow::Borrowed(stored),
        CellKind::Number => {
            let num = match stored.parse::<f64>() {
                Ok(num) if num.is_finite() => num,
                _ => return Ok(Cow::Borrowed(stored)),
            };
            if in_header {
                return Ok(exact_integer(stored, num)
                    .unwrap_or_else(|| num.to_string())
                    .into());
            }
            let style = style.and_then(|index| styles.get(index as usize));
            let formatted = match style {
                Some(style) if style.is_duration => format_duration(num),
                Some(style) if style.is_date => format_date(num, is_1904),
                _ => None,
            };
            formatted
                .or_else(|| exact_integer(stored, num))
                .unwrap_or_else(|| format_number(num))
                .into()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared_strings::InMemorySharedStrings;

    fn convert(kind: CellKind, stored: &str, strings: &InMemorySharedStrings) -> String {
        convert_cell_value(kind, stored, None, false, &[], strings, false)
            .unwrap()
            .into_owned()
    }

    #[test]
    fn parses_cell_references() {
        assert_eq!(parse_cell_ref("A1"), Some(CellRef { col: 1, row: 1 }));
        assert_eq!(parse_cell_ref("AB12"), Some(CellRef { col: 28, row: 12 }));
        assert_eq!(parse_cell_ref("ab12"), Some(CellRef { col: 28, row: 12 }));
        assert_eq!(parse_cell_ref("12"), None);
        assert_eq!(parse_cell_ref("AB"), None);
    }

    #[test]
    fn resolves_shared_strings_leniently() {
        let strings = InMemorySharedStrings::from_table(vec!["hello".to_string()]);
        // Valid index resolves; out-of-range indexes become an empty string.
        assert_eq!(convert(CellKind::SharedString, "0", &strings), "hello");
        assert_eq!(convert(CellKind::SharedString, "99", &strings), "");
        assert_eq!(convert(CellKind::SharedString, "abc", &strings), "");
    }
}
