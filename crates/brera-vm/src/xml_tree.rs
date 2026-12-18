use crate::xml_document::{
    XmlDocumentError, is_xml_whitespace, validate_document, validate_document_allow_empty,
};
use quick_xml::{Reader, XmlVersion, events::Event};
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicU64, Ordering},
};
use sxd_document::{Package, dom, parser};

pub(crate) fn parse_document(xml: &str) -> Result<(Package, LexicalMarkers), XmlDocumentError> {
    validate_document(xml)?;
    let (protected, markers) = protect_cdata(xml)?;
    let package =
        parser::parse(&protected).map_err(|error| XmlDocumentError::Invalid(error.to_string()))?;
    Ok((package, markers))
}

pub(crate) fn parse_document_with_empty(
    xml: &str,
    allow_empty: bool,
) -> Result<(Package, LexicalMarkers), XmlDocumentError> {
    if !allow_empty {
        return parse_document(xml);
    }
    let roots = validate_document_allow_empty(xml)?;
    if xml.is_empty() {
        return Ok((Package::new(), LexicalMarkers::default()));
    }
    let (mut protected, markers) = protect_cdata(xml)?;
    if roots == 0 {
        protected.push_str("<root />");
    }
    let package =
        parser::parse(&protected).map_err(|error| XmlDocumentError::Invalid(error.to_string()))?;
    if roots == 0 {
        let root = package
            .as_document()
            .root()
            .children()
            .into_iter()
            .find_map(dom::ChildOfRoot::element)
            .ok_or_else(|| XmlDocumentError::Invalid("missing XML root".into()))?;
        root.remove_from_parent();
    }
    Ok((package, markers))
}

#[derive(Default)]
pub(crate) struct LexicalMarkers {
    pub(crate) cdata: Vec<(String, String)>,
    pub(crate) expanded: Vec<String>,
    decimal_whitespace: Vec<String>,
    default_namespace_declarations: Vec<(usize, String)>,
    namespace_declarations: Vec<(usize, String)>,
    attribute_orders: Vec<(usize, Vec<String>)>,
}

#[derive(Default)]
pub(crate) struct CdataNodes<'d> {
    pub(crate) cdata: HashMap<dom::Text<'d>, String>,
    pub(crate) expanded: HashSet<dom::Element<'d>>,
    pub(crate) namespace_declarations: HashMap<dom::Element<'d>, Vec<(String, String)>>,
    pub(crate) generated_namespaces: HashMap<dom::Element<'d>, HashSet<String>>,
    pub(crate) generated_default_namespace: HashSet<dom::Element<'d>>,
    pub(crate) attribute_orders: HashMap<dom::Element<'d>, Vec<String>>,
    pub(crate) attribute_prefixes: HashMap<dom::Attribute<'d>, String>,
    pub(crate) implicit_xml_override: Option<String>,
    pub(crate) pruned_whitespace: bool,
}

#[derive(Default)]
struct ProtectedText<'d>(HashSet<dom::Text<'d>>);

#[allow(
    clippy::mutable_key_type,
    reason = "sxd DOM text keys use immutable pointer identity"
)]
impl<'d> ProtectedText<'d> {
    fn insert(&mut self, text: dom::Text<'d>) {
        self.0.insert(text);
    }

    fn contains(&self, text: &dom::Text<'d>) -> bool {
        self.0.contains(text)
    }
}

pub(crate) static NEXT_CDATA_TOKEN: AtomicU64 = AtomicU64::new(0);

pub(crate) fn protect_cdata(xml: &str) -> Result<(String, LexicalMarkers), XmlDocumentError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut cdata_ranges = Vec::new();
    let mut expanded_positions = Vec::new();
    let mut decimal_whitespace_positions = Vec::new();
    let mut default_namespace_declarations = Vec::new();
    let mut namespace_declarations = Vec::new();
    let mut attribute_orders = Vec::new();
    let mut elements = 0_usize;
    let mut depth = 0_usize;
    let mut text_marked = false;
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader
            .read_event()
            .map_err(|error| XmlDocumentError::Invalid(error.to_string()))?;
        let end = reader.buffer_position() as usize;
        let is_start = matches!(&event, Event::Start(_));
        match event {
            Event::Start(start) | Event::Empty(start) => {
                text_marked = false;
                if is_start {
                    depth += 1;
                }
                let prefixed_element = start.name().as_ref().contains(&b':');
                let mut attribute_order = Vec::new();
                for attribute in start.attributes().flatten() {
                    let key = attribute.key.as_ref();
                    if key == b"xmlns" {
                        namespace_declarations.push((elements, String::new()));
                        if attribute.value.is_empty() || prefixed_element {
                            let value = attribute
                                .normalized_value(XmlVersion::Implicit1_0)
                                .map_err(|error| XmlDocumentError::Invalid(error.to_string()))?;
                            default_namespace_declarations.push((elements, value.into_owned()));
                        }
                    } else if let Some(prefix) = key.strip_prefix(b"xmlns:") {
                        let prefix = std::str::from_utf8(prefix)
                            .map_err(|error| XmlDocumentError::Invalid(error.to_string()))?;
                        namespace_declarations.push((elements, prefix.to_owned()));
                    } else {
                        attribute_order.push(String::from_utf8_lossy(key).into_owned());
                    }
                }
                if attribute_order.len() > 1 {
                    attribute_orders.push((elements, attribute_order));
                }
                elements += 1;
            }
            Event::End(_) => {
                text_marked = false;
                depth = depth.saturating_sub(1);
                expanded_positions.push(start);
            }
            Event::CData(_) => {
                text_marked = false;
                cdata_ranges.push((start, end));
            }
            Event::Comment(_) | Event::PI(_) => text_marked = false,
            Event::GeneralRef(reference)
                if depth > 0
                    && !text_marked
                    && reference.as_ref().starts_with(b"#")
                    && reference.as_ref().get(1).is_some_and(u8::is_ascii_digit)
                    && reference
                        .resolve_char_ref()
                        .map_err(|error| XmlDocumentError::Invalid(error.to_string()))?
                        .is_some_and(|value| matches!(value, '\t' | '\n' | '\r' | ' ')) =>
            {
                decimal_whitespace_positions.push(start);
                text_marked = true;
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if cdata_ranges.is_empty()
        && expanded_positions.is_empty()
        && decimal_whitespace_positions.is_empty()
        && default_namespace_declarations.is_empty()
        && namespace_declarations.is_empty()
        && attribute_orders.is_empty()
    {
        return Ok((xml.to_owned(), LexicalMarkers::default()));
    }
    let mut protected = String::with_capacity(xml.len());
    let mut markers = LexicalMarkers {
        default_namespace_declarations,
        namespace_declarations,
        attribute_orders,
        ..LexicalMarkers::default()
    };
    let mut offset = 0;
    #[derive(Clone, Copy)]
    enum MarkerKind {
        Cdata(usize),
        Expanded,
        DecimalWhitespace,
    }
    let mut edits = cdata_ranges
        .into_iter()
        .map(|(start, end)| (start, MarkerKind::Cdata(end)))
        .chain(
            expanded_positions
                .into_iter()
                .map(|position| (position, MarkerKind::Expanded)),
        )
        .chain(
            decimal_whitespace_positions
                .into_iter()
                .map(|position| (position, MarkerKind::DecimalWhitespace)),
        )
        .collect::<Vec<_>>();
    edits.sort_by_key(|(position, _)| *position);
    let prefix = loop {
        let serial = NEXT_CDATA_TOKEN.fetch_add(1, Ordering::Relaxed);
        let prefix = format!("breraCdata{serial}x");
        if !xml.contains(&prefix) {
            break prefix;
        }
    };
    for (index, (position, kind)) in edits.into_iter().enumerate() {
        protected.push_str(&xml[offset..position]);
        let marker = format!("{prefix}{index}");
        protected.push_str("<?");
        protected.push_str(&marker);
        protected.push_str("?>");
        match kind {
            MarkerKind::Cdata(end) => {
                markers.cdata.push((marker, xml[position..end].to_owned()));
                offset = end;
            }
            MarkerKind::Expanded => {
                markers.expanded.push(marker);
                offset = position;
            }
            MarkerKind::DecimalWhitespace => {
                markers.decimal_whitespace.push(marker);
                offset = position;
            }
        }
    }
    protected.push_str(&xml[offset..]);
    Ok((protected, markers))
}

pub(crate) fn materialize_cdata<'d>(
    document: dom::Document<'d>,
    markers: LexicalMarkers,
    prune_ignorable_whitespace: bool,
) -> CdataNodes<'d> {
    restore_default_namespaces(document, &markers.default_namespace_declarations);
    let cdata_markers = markers.cdata.into_iter().collect::<HashMap<_, _>>();
    let expanded_markers = markers.expanded.into_iter().collect::<HashSet<_>>();
    let decimal_markers = markers
        .decimal_whitespace
        .into_iter()
        .collect::<HashSet<_>>();
    let mut protected_text = ProtectedText::default();
    let mut cdata = CdataNodes {
        namespace_declarations: namespace_declarations(document, &markers.namespace_declarations),
        attribute_orders: attribute_orders(document, &markers.attribute_orders),
        ..CdataNodes::default()
    };
    let root = document.root();
    let children = root
        .children()
        .into_iter()
        .map(|child| {
            materialize_root_child(
                document,
                child,
                &cdata_markers,
                &expanded_markers,
                &decimal_markers,
                &mut protected_text,
                &mut cdata,
            )
        })
        .collect::<Vec<_>>();
    root.replace_children(children);
    if prune_ignorable_whitespace {
        for child in root.children() {
            if let dom::ChildOfRoot::Element(element) = child {
                cdata.pruned_whitespace |=
                    prune_whitespace(element, false, &cdata, &protected_text);
            }
        }
    }
    cdata
}

#[allow(
    clippy::mutable_key_type,
    reason = "sxd DOM element keys use immutable pointer identity"
)]
fn namespace_declarations<'d>(
    document: dom::Document<'d>,
    declarations: &[(usize, String)],
) -> HashMap<dom::Element<'d>, Vec<(String, String)>> {
    if declarations.is_empty() {
        return HashMap::new();
    }
    let mut by_position: HashMap<usize, Vec<&str>> = HashMap::new();
    for (position, prefix) in declarations {
        by_position.entry(*position).or_default().push(prefix);
    }
    let mut marked = HashMap::new();
    let mut pending = document
        .root()
        .children()
        .into_iter()
        .rev()
        .filter_map(dom::ChildOfRoot::element)
        .collect::<Vec<_>>();
    let mut index = 0;
    while let Some(element) = pending.pop() {
        if let Some(prefixes) = by_position.get(&index) {
            let values = prefixes
                .iter()
                .filter_map(|prefix| {
                    if prefix.is_empty() {
                        Some((String::new(), String::new()))
                    } else {
                        element
                            .namespace_uri_for_prefix(prefix)
                            .map(|uri| ((*prefix).to_owned(), uri.to_owned()))
                    }
                })
                .collect::<Vec<_>>();
            if !values.is_empty() {
                marked.insert(element, values);
            }
        }
        index += 1;
        pending.extend(
            element
                .children()
                .into_iter()
                .rev()
                .filter_map(dom::ChildOfElement::element),
        );
    }
    marked
}

#[allow(
    clippy::mutable_key_type,
    reason = "sxd DOM element keys use immutable pointer identity"
)]
fn attribute_orders<'d>(
    document: dom::Document<'d>,
    orders: &[(usize, Vec<String>)],
) -> HashMap<dom::Element<'d>, Vec<String>> {
    if orders.is_empty() {
        return HashMap::new();
    }
    let positions = orders
        .iter()
        .map(|(index, names)| (*index, names))
        .collect::<HashMap<_, _>>();
    let mut result = HashMap::new();
    let mut pending = document
        .root()
        .children()
        .into_iter()
        .rev()
        .filter_map(dom::ChildOfRoot::element)
        .collect::<Vec<_>>();
    let mut index = 0;
    while let Some(element) = pending.pop() {
        if let Some(names) = positions.get(&index) {
            result.insert(element, (*names).clone());
        }
        index += 1;
        pending.extend(
            element
                .children()
                .into_iter()
                .rev()
                .filter_map(dom::ChildOfElement::element),
        );
    }
    result
}

pub(crate) fn ordered_attributes<'d>(
    element: dom::Element<'d>,
    order: Option<&[String]>,
) -> Vec<dom::Attribute<'d>> {
    let mut attributes = element.attributes();
    if let Some(order) = order {
        let ranks = order
            .iter()
            .enumerate()
            .map(|(index, name)| (name.as_str(), index))
            .collect::<HashMap<_, _>>();
        attributes.sort_by_cached_key(|attribute| {
            let local = attribute.name().local_part();
            let name = attribute
                .preferred_prefix()
                .map_or_else(|| local.to_owned(), |prefix| format!("{prefix}:{local}"));
            ranks.get(name.as_str()).copied().unwrap_or(usize::MAX)
        });
    }
    attributes
}

fn restore_default_namespaces(document: dom::Document<'_>, declarations: &[(usize, String)]) {
    if declarations.is_empty() {
        return;
    }
    let declarations = declarations
        .iter()
        .map(|(position, value)| (*position, value.as_str()))
        .collect::<HashMap<_, _>>();
    let mut index = 0;
    for child in document.root().children() {
        if let dom::ChildOfRoot::Element(element) = child {
            let mut pending = vec![(element, None)];
            while let Some((element, inherited)) = pending.pop() {
                if let Some(namespace) = declarations.get(&index) {
                    element.set_default_namespace_uri(Some(namespace));
                }
                let namespace = element.default_namespace_uri().or(inherited);
                if element.preferred_prefix().is_none() {
                    let name = element.name();
                    element.set_name(sxd_document::QName::with_namespace_uri(
                        namespace.filter(|value| !value.is_empty()),
                        name.local_part(),
                    ));
                }
                index += 1;
                for child in element.children().into_iter().rev() {
                    if let dom::ChildOfElement::Element(child) = child {
                        pending.push((child, namespace));
                    }
                }
            }
        }
    }
}

fn materialize_root_child<'d>(
    document: dom::Document<'d>,
    child: dom::ChildOfRoot<'d>,
    markers: &HashMap<String, String>,
    expanded_markers: &HashSet<String>,
    decimal_markers: &HashSet<String>,
    protected_text: &mut ProtectedText<'d>,
    cdata: &mut CdataNodes<'d>,
) -> dom::ChildOfRoot<'d> {
    match child {
        dom::ChildOfRoot::Element(element) => {
            materialize_element_children(
                document,
                element,
                markers,
                expanded_markers,
                decimal_markers,
                protected_text,
                cdata,
            );
            element.into()
        }
        _ => child,
    }
}

fn materialize_element_children<'d>(
    document: dom::Document<'d>,
    element: dom::Element<'d>,
    markers: &HashMap<String, String>,
    expanded_markers: &HashSet<String>,
    decimal_markers: &HashSet<String>,
    protected_text: &mut ProtectedText<'d>,
    cdata: &mut CdataNodes<'d>,
) {
    let mut elements = Vec::new();
    let mut pending = vec![element];
    while let Some(element) = pending.pop() {
        for child in element.children() {
            if let dom::ChildOfElement::Element(child) = child {
                pending.push(child);
            }
        }
        elements.push(element);
    }
    for element in elements.into_iter().rev() {
        materialize_one_element_children(
            document,
            element,
            markers,
            expanded_markers,
            decimal_markers,
            protected_text,
            cdata,
        );
    }
}

fn materialize_one_element_children<'d>(
    document: dom::Document<'d>,
    element: dom::Element<'d>,
    markers: &HashMap<String, String>,
    expanded_markers: &HashSet<String>,
    decimal_markers: &HashSet<String>,
    protected_text: &mut ProtectedText<'d>,
    cdata: &mut CdataNodes<'d>,
) {
    let children = element
        .children()
        .into_iter()
        .filter_map(|child| match child {
            dom::ChildOfElement::Element(element) => Some(element.into()),
            dom::ChildOfElement::ProcessingInstruction(instruction) => {
                if let Some(value) = instruction.target_marker(markers) {
                    let text = document.create_text(cdata_text(&value));
                    cdata.cdata.insert(text, value);
                    Some(text.into())
                } else if expanded_markers.contains(instruction.target()) {
                    cdata.expanded.insert(element);
                    None
                } else {
                    Some(child)
                }
            }
            _ => Some(child),
        })
        .collect::<Vec<_>>();
    let mut merged = Vec::with_capacity(children.len());
    let mut pending: Option<dom::Text<'d>> = None;
    let mut value = String::new();
    let mut protected = false;
    for child in children {
        if let dom::ChildOfElement::ProcessingInstruction(instruction) = child
            && decimal_markers.contains(instruction.target())
        {
            protected = true;
            continue;
        }
        if let dom::ChildOfElement::Text(text) = child
            && !cdata.cdata.contains_key(&text)
        {
            pending.get_or_insert(text);
            value.push_str(text.text());
        } else {
            if let Some(text) = pending.take() {
                text.set_text(&value);
                if protected {
                    protected_text.insert(text);
                }
                merged.push(text.into());
                value.clear();
            }
            protected = false;
            merged.push(child);
        }
    }
    if let Some(text) = pending {
        text.set_text(&value);
        if protected {
            protected_text.insert(text);
        }
        merged.push(text.into());
    }
    element.replace_children(merged);
}

fn prune_whitespace<'d>(
    element: dom::Element<'d>,
    inherited_preserve: bool,
    cdata: &CdataNodes<'d>,
    protected_text: &ProtectedText<'d>,
) -> bool {
    let mut pruned = false;
    let mut pending = vec![(element, inherited_preserve)];
    while let Some((element, inherited_preserve)) = pending.pop() {
        let preserve = element
            .attributes()
            .into_iter()
            .find(|attribute| {
                attribute.name().local_part() == "space"
                    && attribute.name().namespace_uri()
                        == Some("http://www.w3.org/XML/1998/namespace")
            })
            .map_or(inherited_preserve, |attribute| {
                attribute.value() == "preserve"
            });
        let children = element
            .children()
            .into_iter()
            .filter_map(|child| match child {
                dom::ChildOfElement::Element(child) => {
                    pending.push((child, preserve));
                    Some(child.into())
                }
                dom::ChildOfElement::Text(text)
                    if !preserve
                        && !cdata.cdata.contains_key(&text)
                        && !protected_text.contains(&text)
                        && is_xml_whitespace(text.text()) =>
                {
                    pruned = true;
                    None
                }
                _ => Some(child),
            })
            .collect::<Vec<_>>();
        element.replace_children(children);
    }
    pruned
}

trait CdataMarker {
    fn target_marker(self, markers: &HashMap<String, String>) -> Option<String>;
}

impl<'d> CdataMarker for dom::ProcessingInstruction<'d> {
    fn target_marker(self, markers: &HashMap<String, String>) -> Option<String> {
        markers.get(self.target()).cloned()
    }
}

fn cdata_text(value: &str) -> &str {
    value
        .strip_prefix("<![CDATA[")
        .and_then(|value| value.strip_suffix("]]>"))
        .unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use sxd_document::dom;

    use super::{materialize_cdata, parse_document, protect_cdata};

    #[test]
    fn decimal_whitespace_preserves_its_adjacent_text_run() {
        for (input, expected) in [
            (" ", None),
            ("&#x20;", None),
            ("&#x9;", None),
            ("&#32;", Some(" ")),
            ("&#032;", Some(" ")),
            ("&#9;", Some("\t")),
            ("&#10;", Some("\n")),
            ("&#13;", Some("\r")),
            (" &#x20;&#32; ", Some("    ")),
        ] {
            let xml = format!("<root>{input}</root>");
            let (package, markers) = parse_document(&xml).unwrap();
            materialize_cdata(package.as_document(), markers, true);
            let root = package
                .as_document()
                .root()
                .children()
                .into_iter()
                .find_map(dom::ChildOfRoot::element)
                .unwrap();
            let children = root.children();
            let actual = children
                .first()
                .and_then(|child| child.text())
                .map(|text| text.text());
            assert_eq!(actual, expected, "{input}");
            assert_eq!(children.len(), usize::from(expected.is_some()), "{input}");
        }
    }

    #[test]
    fn decimal_markers_do_not_cross_node_boundaries() {
        let xml = "<root a='&#32;'>&#32;<!--c-->&#x20;<x />&#x20;&#32;</root>";
        let (package, markers) = parse_document(xml).unwrap();
        materialize_cdata(package.as_document(), markers, true);
        let root = package
            .as_document()
            .root()
            .children()
            .into_iter()
            .find_map(dom::ChildOfRoot::element)
            .unwrap();
        assert_eq!(root.attribute_value("a"), Some(" "));
        let children = root.children();
        assert_eq!(children.len(), 4);
        assert_eq!(children[0].text().unwrap().text(), " ");
        assert!(children[1].comment().is_some());
        assert!(children[2].element().is_some());
        assert_eq!(children[3].text().unwrap().text(), "  ");
    }

    #[test]
    fn decimal_markers_are_bounded_by_text_runs() {
        let xml = format!(
            "<root>{}<!--split-->{}</root>",
            "&#32;".repeat(20_000),
            "&#9;".repeat(20_000)
        );
        let (_, markers) = protect_cdata(&xml).unwrap();
        assert_eq!(markers.decimal_whitespace.len(), 2);
    }
}
