//! XML text handling shared by the part parsers.

use std::borrow::Cow;

use quick_xml::escape::unescape;
use quick_xml::events::BytesText;

/// Decodes the text of a cell or shared string.
///
/// Literal CRLF and CR are read as LF. XML requires that (1.0, section 2.11)
/// but quick-xml leaves it to the caller. It happens before unescaping, so an
/// explicit `&#13;` or `_x000D_` stays a carriage return.
pub(crate) fn decode_text<'a>(text: &'a BytesText<'_>) -> quick_xml::Result<Cow<'a, str>> {
    let decoded = if text.contains(&b'\r') {
        let raw = std::str::from_utf8(text)?
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        Cow::Owned(unescape(&raw)?.into_owned())
    } else {
        text.unescape()?
    };
    Ok(match decode_excel_escapes(&decoded) {
        Some(text) => Cow::Owned(text),
        None => decoded,
    })
}

/// Replaces Excel's `_xHHHH_` escapes. `None` when there are none.
fn decode_excel_escapes(text: &str) -> Option<String> {
    if !text.contains("_x") {
        return None;
    }
    let mut decoded = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("_x") {
        let escaped = rest
            .get(start + 2..start + 7)
            .and_then(|code| code.strip_suffix('_'))
            .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .and_then(char::from_u32);
        // What was decoded is not looked at again: `_x005F_x000D_` is `_x000D_`.
        let end = match escaped {
            Some(c) => {
                decoded.push_str(&rest[..start]);
                decoded.push(c);
                start + 7
            }
            None => {
                decoded.push_str(&rest[..start + 2]);
                start + 2
            }
        };
        rest = &rest[end..];
    }
    decoded.push_str(rest);
    Some(decoded)
}
