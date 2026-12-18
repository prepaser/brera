use brera_core::EraString;
use indexmap::IndexMap;
use quick_xml::{Reader, XmlVersion, events::Event};
use thiserror::Error;

pub type XmlDocuments = IndexMap<EraString, String>;
pub type XmlDocumentIds = IndexMap<EraString, u64>;
pub type XmlRetiredDocuments = IndexMap<u64, (EraString, String)>;

pub(crate) const MAX_XML_NODES: usize = 1_000_000;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const MAX_XML_DEPTH: usize = 8_192;
#[cfg(target_arch = "wasm32")]
pub(crate) const MAX_XML_DEPTH: usize = 512;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum XmlDocumentError {
    #[error("invalid XML: {0}")]
    Invalid(String),
    #[error("XML DTDs and custom entities are not supported")]
    UnsupportedDocumentType,
}

pub fn validate_document(xml: &str) -> Result<(), XmlDocumentError> {
    validate_document_with_root_policy(xml, false).map(|_| ())
}

#[derive(Clone, Copy)]
struct XmlTextState {
    preserve: bool,
    pending: bool,
    non_whitespace: bool,
}

fn flush_pending_text(
    text_states: &mut [XmlTextState],
    nodes: &mut usize,
) -> Result<(), XmlDocumentError> {
    let depth = text_states.len();
    if let Some(state) = text_states.last_mut()
        && state.pending
    {
        if state.preserve || state.non_whitespace {
            if depth >= MAX_XML_DEPTH {
                return Err(XmlDocumentError::Invalid(
                    "XML nesting exceeds its budget".into(),
                ));
            }
            add_xml_nodes(nodes, 1)?;
        }
        state.pending = false;
        state.non_whitespace = false;
    }
    Ok(())
}

fn element_preserves_whitespace(
    start: &quick_xml::events::BytesStart<'_>,
    parent: Option<&XmlTextState>,
) -> bool {
    start
        .attributes()
        .find_map(|attribute| {
            let attribute = attribute.ok()?;
            (attribute.key.as_ref() == b"xml:space").then(|| {
                attribute
                    .normalized_value(XmlVersion::Implicit1_0)
                    .map(|value| value == "preserve")
                    .unwrap_or(false)
            })
        })
        .unwrap_or_else(|| parent.is_some_and(|state| state.preserve))
}

fn general_ref_is_whitespace(
    reference: &quick_xml::events::BytesRef<'_>,
) -> Result<bool, XmlDocumentError> {
    if let Some(value) = reference
        .resolve_char_ref()
        .map_err(|error| XmlDocumentError::Invalid(error.to_string()))?
    {
        return Ok(is_xml_whitespace_char(value)
            && !reference.as_ref().get(1).is_some_and(u8::is_ascii_digit));
    }
    Ok(false)
}

fn add_xml_nodes(nodes: &mut usize, count: usize) -> Result<(), XmlDocumentError> {
    *nodes = nodes.checked_add(count).ok_or_else(|| {
        XmlDocumentError::Invalid("XML document node count exceeds its budget".into())
    })?;
    if *nodes > MAX_XML_NODES {
        return Err(XmlDocumentError::Invalid(
            "XML document node count exceeds its budget".into(),
        ));
    }
    Ok(())
}

pub(crate) fn validate_document_allow_empty(xml: &str) -> Result<usize, XmlDocumentError> {
    validate_document_with_root_policy(xml, true)
}

fn validate_document_with_root_policy(
    xml: &str,
    allow_zero_roots: bool,
) -> Result<usize, XmlDocumentError> {
    if !xml.chars().all(is_xml_char) {
        return Err(XmlDocumentError::Invalid(
            "XML contains a character that is not allowed by XML 1.0".into(),
        ));
    }
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = true;
    reader.config_mut().trim_text(false);

    let mut depth = 0_usize;
    let mut roots = 0_usize;
    let mut text_states = Vec::new();
    let mut nodes = 1_usize;
    loop {
        let event = reader
            .read_event()
            .map_err(|error| XmlDocumentError::Invalid(error.to_string()))?;
        match event {
            Event::Start(start) => {
                flush_pending_text(&mut text_states, &mut nodes)?;
                let attribute_count = validate_attributes(&start)?;
                add_xml_nodes(&mut nodes, 1 + attribute_count)?;
                if depth == 0 {
                    roots += 1;
                }
                depth += 1;
                if depth > MAX_XML_DEPTH {
                    return Err(XmlDocumentError::Invalid(
                        "XML nesting exceeds its budget".into(),
                    ));
                }
                if attribute_count > 0
                    && depth
                        .checked_add(1)
                        .is_some_and(|depth| depth > MAX_XML_DEPTH)
                {
                    return Err(XmlDocumentError::Invalid(
                        "XML nesting exceeds its budget".into(),
                    ));
                }
                let preserve = element_preserves_whitespace(&start, text_states.last());
                text_states.push(XmlTextState {
                    preserve,
                    pending: false,
                    non_whitespace: false,
                });
            }
            Event::Empty(start) => {
                flush_pending_text(&mut text_states, &mut nodes)?;
                let attribute_count = validate_attributes(&start)?;
                add_xml_nodes(&mut nodes, 1 + attribute_count)?;
                if depth == 0 {
                    roots += 1;
                }
                if depth
                    .checked_add(1)
                    .is_some_and(|depth| depth > MAX_XML_DEPTH)
                {
                    return Err(XmlDocumentError::Invalid(
                        "XML nesting exceeds its budget".into(),
                    ));
                }
                if attribute_count > 0
                    && depth
                        .checked_add(2)
                        .is_some_and(|depth| depth > MAX_XML_DEPTH)
                {
                    return Err(XmlDocumentError::Invalid(
                        "XML nesting exceeds its budget".into(),
                    ));
                }
            }
            Event::End(_) => {
                flush_pending_text(&mut text_states, &mut nodes)?;
                text_states.pop();
                depth = depth.saturating_sub(1);
            }
            Event::Text(text) => {
                let text = text
                    .xml_content(XmlVersion::Implicit1_0)
                    .map_err(|error| XmlDocumentError::Invalid(error.to_string()))?;
                if depth == 0 {
                    if !is_xml_whitespace(text.as_ref()) {
                        return Err(XmlDocumentError::Invalid(
                            "text is not allowed outside the root element".into(),
                        ));
                    }
                } else if let Some(state) = text_states.last_mut() {
                    state.pending = true;
                    state.non_whitespace |= !is_xml_whitespace(text.as_ref());
                }
            }
            Event::CData(_) if depth == 0 => {
                return Err(XmlDocumentError::Invalid(
                    "content is not allowed outside the root element".into(),
                ));
            }
            Event::CData(_) => {
                if depth >= MAX_XML_DEPTH {
                    return Err(XmlDocumentError::Invalid(
                        "XML nesting exceeds its budget".into(),
                    ));
                }
                flush_pending_text(&mut text_states, &mut nodes)?;
                add_xml_nodes(&mut nodes, 1)?;
            }
            Event::GeneralRef(reference) => {
                if depth == 0 {
                    return Err(XmlDocumentError::Invalid(
                        "content is not allowed outside the root element".into(),
                    ));
                }
                let name = reference
                    .decode()
                    .map_err(|error| XmlDocumentError::Invalid(error.to_string()))?;
                let resolved = reference
                    .resolve_char_ref()
                    .map_err(|error| XmlDocumentError::Invalid(error.to_string()))?;
                if resolved.is_some_and(|value| !is_xml_char(value)) {
                    return Err(XmlDocumentError::Invalid(
                        "XML contains a character that is not allowed by XML 1.0".into(),
                    ));
                }
                if resolved.is_none()
                    && !matches!(name.as_ref(), "amp" | "lt" | "gt" | "apos" | "quot")
                {
                    return Err(XmlDocumentError::UnsupportedDocumentType);
                }
                if let Some(state) = text_states.last_mut() {
                    state.pending = true;
                    state.non_whitespace |= !general_ref_is_whitespace(&reference)?;
                }
            }
            Event::DocType(_) => return Err(XmlDocumentError::UnsupportedDocumentType),
            Event::Comment(_) | Event::PI(_) => {
                if depth >= MAX_XML_DEPTH {
                    return Err(XmlDocumentError::Invalid(
                        "XML nesting exceeds its budget".into(),
                    ));
                }
                flush_pending_text(&mut text_states, &mut nodes)?;
                add_xml_nodes(&mut nodes, 1)?;
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if depth != 0 || (roots != 1 && !(allow_zero_roots && roots == 0)) {
        return Err(XmlDocumentError::Invalid(
            "XML must contain exactly one root element".into(),
        ));
    }
    Ok(roots)
}

fn is_xml_char(character: char) -> bool {
    matches!(
        character as u32,
        0x9 | 0xa | 0xd | 0x20..=0xd7ff | 0xe000..=0xfffd | 0x10000..=0x10ffff
    )
}

pub(crate) fn is_xml_whitespace(value: &str) -> bool {
    value.chars().all(is_xml_whitespace_char)
}

fn is_xml_whitespace_char(character: char) -> bool {
    matches!(character, '\u{9}' | '\u{a}' | '\u{d}' | ' ')
}

fn validate_attributes(
    start: &quick_xml::events::BytesStart<'_>,
) -> Result<usize, XmlDocumentError> {
    let mut count = 0;
    for attribute in start.attributes() {
        let attribute = attribute.map_err(|error| XmlDocumentError::Invalid(error.to_string()))?;
        let value = attribute
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(|error| XmlDocumentError::Invalid(error.to_string()))?;
        if !value.chars().all(is_xml_char) {
            return Err(XmlDocumentError::Invalid(
                "XML contains a character that is not allowed by XML 1.0".into(),
            ));
        }
        count += 1;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::{MAX_XML_DEPTH, XmlDocumentError, validate_document};

    #[test]
    fn validates_single_root_documents() {
        assert_eq!(
            validate_document("<?xml version=\"1.0\"?><!--before--><root a=\"1\"><x /></root>"),
            Ok(())
        );
    }

    #[test]
    fn rejects_malformed_and_unsafe_documents() {
        assert!(matches!(
            validate_document("<root><x></root>"),
            Err(XmlDocumentError::Invalid(_))
        ));
        assert!(matches!(
            validate_document("<a/><b/>"),
            Err(XmlDocumentError::Invalid(_))
        ));
        assert_eq!(
            validate_document("<!DOCTYPE root><root/>"),
            Err(XmlDocumentError::UnsupportedDocumentType)
        );
        assert_eq!(
            validate_document("<root>&custom;</root>"),
            Err(XmlDocumentError::UnsupportedDocumentType)
        );
        assert!(matches!(
            validate_document("<root>\0</root>"),
            Err(XmlDocumentError::Invalid(_))
        ));
        assert!(matches!(
            validate_document("<root>&#1;</root>"),
            Err(XmlDocumentError::Invalid(_))
        ));
        assert!(matches!(
            validate_document("<root a=\"&#1;\" />"),
            Err(XmlDocumentError::Invalid(_))
        ));
    }

    #[test]
    fn decimal_whitespace_references_count_against_depth_budget() {
        let start = "<x>".repeat(MAX_XML_DEPTH);
        let end = "</x>".repeat(MAX_XML_DEPTH);
        assert!(validate_document(&format!("{start}&#32;{end}")).is_err());
        assert!(validate_document(&format!("{start}&#x20;{end}")).is_ok());
    }
}
