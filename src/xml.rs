//! XML text handling shared by the part parsers.

use std::borrow::Cow;

use quick_xml::XmlVersion;
use quick_xml::escape::{EscapeError, resolve_predefined_entity};
use quick_xml::events::attributes::Attribute;
use quick_xml::events::{BytesRef, BytesText};

/// The value of an attribute with its entity references resolved. Falls back
/// to the raw value when one cannot be, as a value is better than none.
pub(crate) fn attr_value<'a>(attribute: &Attribute<'a>) -> Cow<'a, str> {
    attribute
        .normalized_value(XmlVersion::Implicit1_0)
        .unwrap_or_else(|_| attribute.value.clone())
}

/// Collects the text of a cell or shared string.
///
/// Since quick-xml 0.38 the reader hands text over in pieces: `a &amp; b` is
/// the text `a `, the reference `amp` and the text ` b`. Each piece is pushed
/// here and the whole is decoded by [`finish_into`](Self::finish_into), so
/// Excel's `_xHHHH_` escapes are looked for after the references are resolved,
/// as they were when quick-xml unescaped a whole text at once.
///
/// Nothing is trimmed: the reader's `trim_text` options stay off, so the
/// spaces around a reference are kept (tafia/quick-xml#900).
#[derive(Debug, Default)]
pub(crate) struct TextBuf {
    raw: String,
}

impl TextBuf {
    /// Bytes collected so far. Decoding never makes the text longer.
    pub(crate) fn len(&self) -> usize {
        self.raw.len()
    }

    /// Literal CRLF and CR are read as LF. XML requires that (1.0, section
    /// 2.11). A `&#13;` reference or `_x000D_` escape stays a carriage return.
    pub(crate) fn push_text(&mut self, text: &BytesText<'_>) {
        self.raw.push_str(&text.xml10_content());
    }

    /// Resolves a character reference or one of the five predefined entities.
    /// Any other entity is an error, as a workbook declares none.
    pub(crate) fn push_ref(&mut self, reference: &BytesRef<'_>) -> quick_xml::Result<()> {
        if let Some(c) = reference.resolve_char_ref()? {
            self.raw.push(c);
        } else if let Some(s) = resolve_predefined_entity(reference) {
            self.raw.push_str(s);
        } else {
            let name = reference.to_string();
            return Err(EscapeError::UnrecognizedEntity(0..name.len(), name).into());
        }
        Ok(())
    }

    /// Decodes Excel's escapes, appends the text to `out` and clears the buffer.
    pub(crate) fn finish_into(&mut self, out: &mut String) {
        match decode_excel_escapes(&self.raw) {
            Some(text) => out.push_str(&text),
            None => out.push_str(&self.raw),
        }
        self.raw.clear();
    }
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

#[cfg(test)]
mod tests {
    use quick_xml::events::Event;
    use quick_xml::reader::Reader;

    use super::*;

    /// The text of a one-element document, read as the part parsers read it.
    fn text_of(xml: &str) -> quick_xml::Result<String> {
        let mut reader = Reader::from_str(xml);
        let mut buf = TextBuf::default();
        let mut out = String::new();
        loop {
            match reader.read_event()? {
                Event::Text(t) => buf.push_text(&t),
                Event::GeneralRef(r) => buf.push_ref(&r)?,
                Event::End(_) => buf.finish_into(&mut out),
                Event::Eof => return Ok(out),
                _ => {}
            }
        }
    }

    #[test]
    fn references_are_resolved_where_they_are() {
        assert_eq!(text_of("<t>&amp;</t>").unwrap(), "&");
        assert_eq!(text_of("<t> &lt; </t>").unwrap(), " < ");
        assert_eq!(text_of("<t>a&amp;&amp;b</t>").unwrap(), "a&&b");
        assert_eq!(text_of("<t>&#x41;&#66;</t>").unwrap(), "AB");
    }

    #[test]
    fn literal_line_breaks_are_line_feeds_but_references_are_kept() {
        assert_eq!(text_of("<t>a\r\nb\rc&#13;d</t>").unwrap(), "a\nb\nc\rd");
    }

    #[test]
    fn unknown_entities_and_bad_character_references_are_errors() {
        assert!(text_of("<t>&nbsp;</t>").is_err());
        assert!(text_of("<t>&#xZZ;</t>").is_err());
        assert!(text_of("<t>&#0;</t>").is_err());
    }

    #[test]
    fn attribute_values_are_unescaped() {
        let mut reader = Reader::from_str(r#"<s name="Q1 &amp; Q2 &#x3C;draft&#62;"/>"#);
        let Event::Empty(e) = reader.read_event().unwrap() else {
            panic!("expected an empty element");
        };
        let a = e.attributes().next().unwrap().unwrap();
        assert_eq!(attr_value(&a), "Q1 & Q2 <draft>");
    }
}
