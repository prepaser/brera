use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
};

use sxd_document::dom;
use thiserror::Error;

use crate::{
    xml_document::XmlDocumentError,
    xml_tree::{CdataNodes, materialize_cdata, ordered_attributes, parse_document_with_empty},
    xpath::{Node, XPath},
};

pub(crate) const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";
#[derive(Debug, Error, PartialEq, Eq)]
pub enum XmlQueryError {
    #[error("{0}")]
    Document(#[from] XmlDocumentError),
    #[error("invalid XPath: {0}")]
    Path(String),
    #[error("XPath did not evaluate to a node set")]
    NotNodeSet,
}

pub(crate) fn eager_xpath_prefix(path: &str) -> Option<(&str, &str)> {
    let bytes = path.as_bytes();
    let mut i = 0;
    let mut quote = None;
    let mut parentheses = 0_usize;
    let mut capture_end = None;
    let mut previous_bracket = None;
    while i < bytes.len() {
        let byte = bytes[i];
        if let Some(delimiter) = quote {
            if byte == delimiter {
                quote = None;
            }
            i += 1;
            continue;
        }
        match byte {
            b'\'' | b'"' => quote = Some(byte),
            b'(' => parentheses += 1,
            b')' => parentheses = parentheses.saturating_sub(1),
            b'|' if parentheses == 0 => return None,
            b'[' if parentheses == 0 => {
                let start = i;
                let mut depth = 1_usize;
                let mut inner_quote = None;
                i += 1;
                while i < bytes.len() && depth != 0 {
                    let byte = bytes[i];
                    if let Some(delimiter) = inner_quote {
                        if byte == delimiter {
                            inner_quote = None;
                        }
                    } else {
                        match byte {
                            b'\'' | b'"' => inner_quote = Some(byte),
                            b'[' => depth += 1,
                            b']' => depth -= 1,
                            _ => {}
                        }
                    }
                    i += 1;
                }
                if depth != 0 {
                    return None;
                }
                let before = path[..start].trim_end();
                let grouped = before.ends_with(')')
                    && !["text()", "node()", "comment()"]
                        .iter()
                        .any(|suffix| before.ends_with(suffix))
                    && !before.ends_with("processing-instruction()");
                let predicate = &path[start + 1..i - 1];
                let adjacent =
                    previous_bracket.is_some_and(|end| path[end..start].trim().is_empty());
                if (!grouped && positional_xpath_predicate(predicate))
                    || (adjacent && capture_end == previous_bracket)
                    || (grouped
                        && predicate.trim() == "last()"
                        && before
                            .strip_prefix('(')
                            .and_then(|value| value.strip_suffix(')'))
                            .is_some_and(known_live_xpath))
                {
                    capture_end = Some(i);
                }
                previous_bracket = Some(i);
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    let end = capture_end?;
    if path[..end].contains("::") || path[..end].contains('|') {
        return None;
    }
    let mut end = end;
    loop {
        let rest = &path[end..];
        let trimmed = rest.trim_start();
        let spaces = rest.len() - trimmed.len();
        let parent_len = if trimmed.starts_with("/..") {
            3
        } else if trimmed.starts_with("/parent::node()") {
            "/parent::node()".len()
        } else {
            break;
        };
        if trimmed[parent_len..]
            .chars()
            .next()
            .is_some_and(|ch| !matches!(ch, '/' | '[' | ' ' | '\t' | '\r' | '\n'))
        {
            break;
        }
        end += spaces + parent_len;
    }
    let suffix = path[end..].trim_start();
    if !suffix.is_empty() && !known_live_xpath(&suffix.replace("following-sibling::", "")) {
        return None;
    }
    Some((&path[..end], suffix))
}

pub(crate) fn known_live_xpath(path: &str) -> bool {
    let mut path = path.trim();
    let mut groups = 0;
    while path.starts_with('(') {
        groups += 1;
        if groups > 256 {
            return false;
        }
        let mut depth = 0_usize;
        let mut quote = None;
        let mut close = None;
        for (index, ch) in path.char_indices() {
            if let Some(delimiter) = quote {
                if ch == delimiter {
                    quote = None;
                }
                continue;
            }
            match ch {
                '\'' | '"' => quote = Some(ch),
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        close = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(index) = close else {
            return false;
        };
        let rest = path[index + 1..].trim();
        if xpath_calls_function(rest, "last") || rest.contains('|') {
            return false;
        }
        let mut brackets = 0_usize;
        let mut quoted = None;
        for ch in rest.chars() {
            if let Some(delimiter) = quoted {
                if ch == delimiter {
                    quoted = None;
                }
            } else {
                match ch {
                    '\'' | '"' if brackets > 0 => quoted = Some(ch),
                    '[' => brackets += 1,
                    ']' if brackets > 0 => brackets -= 1,
                    ch if brackets == 0 && !ch.is_whitespace() => return false,
                    _ => {}
                }
            }
        }
        if !rest.starts_with('[') || brackets != 0 || quoted.is_some() {
            return false;
        }
        path = path[1..index].trim();
    }
    let Some(rest) = path.strip_prefix('/') else {
        return false;
    };
    if rest.is_empty() || rest.starts_with('/') {
        return false;
    }
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && !matches!(bytes[i], b'/' | b'[') {
            i += 1;
        }
        let step = rest[start..i].trim();
        if step.is_empty()
            || step == ".."
            || step.contains("::")
            || step.contains('|')
            || (step.contains('(')
                && !matches!(
                    step,
                    "text()" | "node()" | "comment()" | "processing-instruction()"
                ))
        {
            return false;
        }
        while i < bytes.len() && bytes[i] == b'[' {
            let start = i + 1;
            let mut depth = 1_usize;
            let mut quote = None;
            i += 1;
            while i < bytes.len() && depth != 0 {
                if let Some(delimiter) = quote {
                    if bytes[i] == delimiter {
                        quote = None;
                    }
                } else {
                    match bytes[i] {
                        b'\'' | b'"' => quote = Some(bytes[i]),
                        b'[' => depth += 1,
                        b']' => depth -= 1,
                        _ => {}
                    }
                }
                i += 1;
            }
            if depth != 0 || positional_xpath_predicate(&rest[start..i - 1]) {
                return false;
            }
        }
        if i == bytes.len() {
            return true;
        }
        if bytes[i] != b'/' {
            return false;
        }
        i += 1;
        if i == bytes.len() || bytes[i] == b'/' {
            return false;
        }
    }
    true
}

fn positional_xpath_predicate(predicate: &str) -> bool {
    let mut plain = String::with_capacity(predicate.len());
    let mut quote = None;
    let mut nested = 0_usize;
    for ch in predicate.chars() {
        if let Some(delimiter) = quote {
            if ch == delimiter {
                quote = None;
            }
            plain.push(' ');
        } else if matches!(ch, '\'' | '"') {
            quote = Some(ch);
            plain.push(' ');
        } else if ch == '[' {
            nested += 1;
            plain.push(' ');
        } else if ch == ']' && nested != 0 {
            nested -= 1;
            plain.push(' ');
        } else if nested != 0 {
            plain.push(' ');
        } else {
            plain.push(ch);
        }
    }
    if xpath_calls_function(&plain, "position") || xpath_calls_function(&plain, "last") {
        return true;
    }
    let mut expression = plain.trim();
    while expression.starts_with('(') && expression.ends_with(')') {
        let mut depth = 0_usize;
        let mut outer_end = 0;
        for (index, ch) in expression.char_indices() {
            if ch == '(' {
                depth += 1;
            } else if ch == ')' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    outer_end = index;
                    break;
                }
            }
        }
        if outer_end + 1 != expression.len() {
            break;
        }
        expression = expression[1..outer_end].trim();
    }
    let mut depth = 0_usize;
    let mut arithmetic =
        xpath_has_operator(expression, "div") || xpath_has_operator(expression, "mod");
    for (index, ch) in expression.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            '=' | '<' | '>' if depth == 0 => return false,
            '+' if depth == 0 => arithmetic = true,
            '-' if depth == 0
                && expression[..index]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_whitespace) =>
            {
                arithmetic = true
            }
            '*' if depth == 0
                && expression[..index]
                    .trim_end()
                    .chars()
                    .next_back()
                    .is_some_and(|previous| !matches!(previous, '/' | ':')) =>
            {
                arithmetic = true
            }
            _ => {}
        }
    }
    if ["and", "or"]
        .iter()
        .any(|operator| xpath_has_operator(expression, operator))
    {
        return false;
    }
    let compact = expression.split_whitespace().collect::<String>();
    arithmetic
        || compact
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'-')
        || [
            "count(",
            "sum(",
            "number(",
            "floor(",
            "ceiling(",
            "round(",
            "string-length(",
        ]
        .iter()
        .any(|function| compact.starts_with(function))
}

fn xpath_has_operator(expression: &str, operator: &str) -> bool {
    let mut depth = 0_usize;
    let mut scanned = 0;
    expression.match_indices(operator).any(|(index, _)| {
        depth = expression[scanned..index]
            .chars()
            .fold(depth, |depth, ch| match ch {
                '(' => depth + 1,
                ')' => depth.saturating_sub(1),
                _ => depth,
            });
        scanned = index;
        let before = expression[..index].chars().next_back();
        let after = expression[index + operator.len()..].chars().next();
        let boundary =
            |ch: char| !ch.is_ascii_alphanumeric() && !matches!(ch, '_' | '-' | '.' | ':');
        depth == 0 && before.is_none_or(boundary) && after.is_none_or(boundary)
    })
}

fn xpath_calls_function(expression: &str, function: &str) -> bool {
    expression.match_indices(function).any(|(index, _)| {
        let before = expression[..index].chars().next_back();
        let after = expression[index + function.len()..].trim_start();
        before.is_none_or(|ch| !ch.is_ascii_alphanumeric() && !matches!(ch, '_' | '-' | '.' | ':'))
            && after.starts_with('(')
    })
}

#[cfg(test)]
pub fn select(xml: &str, path: &str, style: i64) -> Result<Vec<String>, XmlQueryError> {
    Ok(select_limited(xml, path, style, false, usize::MAX)?.1)
}

#[cfg(test)]
pub fn select_stored(xml: &str, path: &str, style: i64) -> Result<Vec<String>, XmlQueryError> {
    Ok(select_limited(xml, path, style, true, usize::MAX)?.1)
}

pub(crate) fn validate_selection(xml: &str, path: &str, stored: bool) -> Result<(), XmlQueryError> {
    let (package, markers) = parse_document_with_empty(xml, stored)?;
    let document = package.as_document();
    let metadata = materialize_cdata(document, markers, true);
    validate_document_xpath(document, &metadata, path)
}

pub(crate) fn validate_document_xpath<'d>(
    document: dom::Document<'d>,
    metadata: &CdataNodes<'d>,
    path: &str,
) -> Result<(), XmlQueryError> {
    select_nodes(document, metadata, path).map(drop)
}

fn select_nodes<'d>(
    document: dom::Document<'d>,
    metadata: &CdataNodes<'d>,
    path: &str,
) -> Result<Vec<Node<'d>>, XmlQueryError> {
    let xpath = XPath::parse(path).map_err(XmlQueryError::Path)?;
    let coalesced = coalesce_xpath_text(document);
    let selected = xpath.select(metadata, document.root().into());
    restore_xpath_text(coalesced);
    selected
}

pub(crate) fn select_limited(
    xml: &str,
    path: &str,
    style: i64,
    allow_empty: bool,
    limit: usize,
) -> Result<(usize, Vec<String>), XmlQueryError> {
    let (package, markers) = parse_document_with_empty(xml, allow_empty)?;
    let mut metadata = materialize_cdata(package.as_document(), markers, true);
    select_document_limited(
        package.as_document(),
        &mut metadata,
        xml,
        path,
        style,
        limit,
    )
}

#[cfg(test)]
pub(crate) fn select_document<'d>(
    document: dom::Document<'d>,
    metadata: &mut CdataNodes<'d>,
    xml: &str,
    path: &str,
    style: i64,
) -> Result<Vec<String>, XmlQueryError> {
    Ok(select_document_limited(document, metadata, xml, path, style, usize::MAX)?.1)
}

pub(crate) fn select_document_limited<'d>(
    document: dom::Document<'d>,
    metadata: &mut CdataNodes<'d>,
    xml: &str,
    path: &str,
    style: i64,
    limit: usize,
) -> Result<(usize, Vec<String>), XmlQueryError> {
    let ordered = select_nodes(document, metadata, path)?;
    let count = ordered.len();
    if limit != 0 && matches!(style, 2 | 3) {
        prepare_serialization_bindings(document, metadata);
    }
    let values = ordered
        .into_iter()
        .take(limit)
        .map(|node| project_xpath_node(node, metadata, xml, style))
        .collect();
    Ok((count, values))
}

pub(crate) fn project_xpath_node<'d>(
    node: Node<'d>,
    metadata: &CdataNodes<'d>,
    xml: &str,
    style: i64,
) -> String {
    if matches!(node, Node::Root(_)) && matches!(style, 2 | 3) {
        return xml.to_owned();
    }
    if style == 2
        && let Node::Element(element) = node
    {
        return inner_xml_with_cdata(element, metadata);
    }
    if style == 3
        && let Node::Element(element) = node
    {
        return serialize_projection(element.into(), metadata, &HashMap::new());
    }
    if let Node::Text(text) = node
        && let Some(value) = metadata.cdata.get(&text)
    {
        if style == 3 {
            return value.clone();
        }
        if style == 4 {
            return "#cdata-section".into();
        }
    }
    output_node(node, style)
}

pub(crate) struct CoalescedText<'d> {
    element: dom::Element<'d>,
    children: Vec<dom::ChildOfElement<'d>>,
    changed: Vec<(dom::Text<'d>, String)>,
}

pub(crate) fn coalesce_xpath_text(document: dom::Document<'_>) -> Vec<CoalescedText<'_>> {
    let pending = document
        .root()
        .children()
        .into_iter()
        .filter_map(dom::ChildOfRoot::element)
        .collect::<Vec<_>>();
    coalesce_xpath_elements(pending)
}

pub(crate) fn coalesce_xpath_elements(
    mut pending: Vec<dom::Element<'_>>,
) -> Vec<CoalescedText<'_>> {
    let mut changed = Vec::new();
    while let Some(element) = pending.pop() {
        let children = element.children();
        pending.extend(children.iter().filter_map(|child| child.element()));
        let mut merged = Vec::with_capacity(children.len());
        let mut originals = Vec::new();
        let mut index = 0;
        while index < children.len() {
            let child = children[index];
            let Some(first) = child.text() else {
                merged.push(child);
                index += 1;
                continue;
            };
            let mut end = index + 1;
            while end < children.len() && children[end].text().is_some() {
                end += 1;
            }
            if end > index + 1 {
                originals.push((first, first.text().to_owned()));
                let value = children[index..end]
                    .iter()
                    .filter_map(|child| child.text())
                    .map(|text| text.text())
                    .collect::<String>();
                first.set_text(&value);
            }
            merged.push(child);
            index = end;
        }
        if !originals.is_empty() {
            element.replace_children(merged);
            changed.push(CoalescedText {
                element,
                children,
                changed: originals,
            });
        }
    }
    changed
}

pub(crate) fn restore_xpath_text(changed: Vec<CoalescedText<'_>>) {
    for entry in changed {
        for (text, value) in entry.changed {
            text.set_text(&value);
        }
        entry.element.replace_children(entry.children);
    }
}

fn output_node(node: Node<'_>, style: i64) -> String {
    match style {
        1 => node.string_value(),
        2 => inner_xml(node),
        3 => outer_xml_projection(node),
        4 => node_name(node),
        _ => node_value(node),
    }
}

fn node_value(node: Node<'_>) -> String {
    match node {
        Node::Root(_) | Node::Element(_) => String::new(),
        Node::Attribute(node) => node.value().into(),
        Node::Text(node) => node.text().into(),
        Node::Comment(node) => node.text().into(),
        Node::ProcessingInstruction(node) => node.value().unwrap_or("").into(),
        Node::Namespace(node) => node.uri.into(),
    }
}

fn node_name(node: Node<'_>) -> String {
    match node {
        Node::Root(_) => "#document".into(),
        Node::Text(_) => "#text".into(),
        Node::Comment(_) => "#comment".into(),
        Node::Namespace(node) => {
            let prefix = node.prefix;
            if prefix.is_empty() {
                "xmlns".into()
            } else {
                format!("xmlns:{prefix}")
            }
        }
        _ => node.lexical_name(),
    }
}

fn inner_xml(node: Node<'_>) -> String {
    match node {
        Node::Root(_) => node.children().into_iter().map(outer_xml).collect(),
        Node::Element(_) => node
            .children()
            .into_iter()
            .map(outer_xml_projection)
            .collect::<String>(),
        Node::Attribute(node) => escape_text(node.value()),
        Node::Namespace(node) => escape_text(node.uri),
        _ => String::new(),
    }
}

pub(crate) fn outer_xml(node: Node<'_>) -> String {
    match node {
        Node::Root(_) => inner_xml(node),
        Node::Element(element) => serialize_element(element, false),
        Node::Attribute(attribute) => format!(
            "{}=\"{}\"",
            node.lexical_name(),
            escape_attribute(attribute.value())
        ),
        Node::Text(text) => escape_text(text.text()),
        Node::Comment(comment) => format!("<!--{}-->", comment.text()),
        Node::ProcessingInstruction(instruction) => match instruction.value() {
            Some(value) => format!("<?{} {}?>", instruction.target(), value),
            None => format!("<?{}?>", instruction.target()),
        },
        Node::Namespace(namespace) => format!(
            "xmlns{}=\"{}\"",
            if namespace.prefix.is_empty() {
                String::new()
            } else {
                format!(":{}", namespace.prefix)
            },
            escape_attribute(namespace.uri)
        ),
    }
}

pub(crate) fn outer_xml_with_cdata<'d>(node: Node<'d>, metadata: &CdataNodes<'d>) -> String {
    serialize_with_cdata(node, metadata, false)
}

pub(crate) fn inner_xml_with_cdata<'d>(
    element: dom::Element<'d>,
    metadata: &CdataNodes<'d>,
) -> String {
    element
        .children()
        .into_iter()
        .map(|child| serialize_projection(child.into(), metadata, &HashMap::new()))
        .collect()
}

fn serialize_projection<'d>(
    node: Node<'d>,
    metadata: &CdataNodes<'d>,
    inherited: &HashMap<String, String>,
) -> String {
    let Node::Element(element) = node else {
        return serialize_with_cdata(node, metadata, false);
    };
    let mut bindings = inherited.clone();
    let mut declarations = metadata
        .namespace_declarations
        .get(&element)
        .cloned()
        .unwrap_or_else(|| {
            let mut namespaces = local_namespaces(element)
                .into_iter()
                .map(|namespace| (namespace.prefix().to_owned(), namespace.uri().to_owned()))
                .collect::<Vec<_>>();
            namespaces.sort();
            namespaces
        });
    if let Some(generated) = metadata.generated_namespaces.get(&element) {
        declarations.retain(|(prefix, _)| !generated.contains(prefix));
    }
    if let Some(default) = element.default_namespace_uri()
        && !metadata.generated_default_namespace.contains(&element)
    {
        if let Some((_, value)) = declarations
            .iter_mut()
            .find(|(prefix, _)| prefix.is_empty())
        {
            *value = default.to_owned();
        } else {
            declarations.insert(0, (String::new(), default.to_owned()));
        }
    }
    for (prefix, value) in &declarations {
        bindings.insert(prefix.clone(), value.clone());
    }
    let mut trailing = Vec::new();
    let mut require = |prefix: &str, uri: &str| {
        if prefix == "xml" || bindings.get(prefix).map(String::as_str).unwrap_or("") == uri {
            return;
        }
        trailing.push((prefix.to_owned(), uri.to_owned()));
        bindings.insert(prefix.to_owned(), uri.to_owned());
    };
    for attribute in ordered_attributes(
        element,
        metadata.attribute_orders.get(&element).map(Vec::as_slice),
    ) {
        if let Some(uri) = attribute.name().namespace_uri() {
            let prefix = metadata
                .attribute_prefixes
                .get(&attribute)
                .map(String::as_str)
                .or_else(|| attribute.preferred_prefix())
                .unwrap_or("");
            if !prefix.is_empty() {
                require(prefix, uri);
            }
        }
    }
    let prefix = element.preferred_prefix().unwrap_or("");
    require(prefix, element.name().namespace_uri().unwrap_or(""));
    let inner = element
        .children()
        .into_iter()
        .map(|child| serialize_projection(child.into(), metadata, &bindings))
        .collect::<String>();
    serialize_element_with_inner_mode(
        element,
        false,
        &inner,
        metadata.expanded.contains(&element),
        Some(&declarations),
        Some(&metadata.attribute_prefixes),
        metadata.attribute_orders.get(&element).map(Vec::as_slice),
        Some(&trailing),
    )
}

fn serialize_with_cdata<'d>(node: Node<'d>, metadata: &CdataNodes<'d>, standalone: bool) -> String {
    match node {
        Node::Root(root) => root
            .children()
            .into_iter()
            .map(|child| serialize_with_cdata(child.into(), metadata, false))
            .collect(),
        Node::Element(element) => {
            let inner = element
                .children()
                .into_iter()
                .map(|child| serialize_with_cdata(child.into(), metadata, false))
                .collect::<String>();
            serialize_element_with_inner_mode(
                element,
                standalone,
                &inner,
                metadata.expanded.contains(&element),
                metadata
                    .namespace_declarations
                    .get(&element)
                    .map(Vec::as_slice),
                Some(&metadata.attribute_prefixes),
                metadata.attribute_orders.get(&element).map(Vec::as_slice),
                None,
            )
        }
        Node::Text(text) => metadata
            .cdata
            .get(&text)
            .cloned()
            .unwrap_or_else(|| escape_text(text.text())),
        _ => outer_xml(node),
    }
}

fn outer_xml_projection(node: Node<'_>) -> String {
    match node {
        Node::Element(element) => serialize_element(element, true),
        _ => outer_xml(node),
    }
}

fn serialize_element(element: dom::Element<'_>, standalone: bool) -> String {
    let children = element.children();
    if children.is_empty() {
        return serialize_element_with_inner(element, standalone, "");
    }
    let inner = children
        .into_iter()
        .map(|child| outer_xml(child.into()))
        .collect::<String>();
    serialize_element_with_inner(element, standalone, &inner)
}

fn serialize_element_with_inner(
    element: dom::Element<'_>,
    standalone: bool,
    inner: &str,
) -> String {
    serialize_element_with_inner_mode(element, standalone, inner, false, None, None, None, None)
}

#[allow(clippy::too_many_arguments)]
fn serialize_element_with_inner_mode<'d>(
    element: dom::Element<'d>,
    standalone: bool,
    inner: &str,
    expanded: bool,
    declarations: Option<&[(String, String)]>,
    attribute_prefixes: Option<&HashMap<dom::Attribute<'d>, String>>,
    attribute_order: Option<&[String]>,
    trailing: Option<&[(String, String)]>,
) -> String {
    let name = Node::Element(element).lexical_name();
    let mut output = format!("<{name}");
    let declared_default = || {
        declarations.and_then(|entries| {
            entries
                .iter()
                .find(|(prefix, _)| prefix.is_empty())
                .map(|(_, uri)| uri.as_str())
        })
    };
    let default_namespace = if trailing.is_some() {
        declared_default()
    } else {
        element.default_namespace_uri().or_else(declared_default)
    }
    .or_else(|| {
        standalone
            .then(|| element.recursive_default_namespace_uri())
            .flatten()
            .filter(|namespace| subtree_uses_default_namespace(element, namespace))
    });
    if let Some(namespace) = default_namespace {
        let _ = write!(output, " xmlns=\"{}\"", escape_attribute(namespace));
    }
    if declarations.is_some_and(|entries| entries.iter().any(|(prefix, _)| prefix == "xml")) {
        let _ = write!(output, " xmlns:xml=\"{XML_NAMESPACE}\"");
    }
    let namespaces = if standalone {
        element
            .namespaces_in_scope()
            .into_iter()
            .filter(|namespace| !matches!(namespace.prefix(), "" | "xml"))
            .map(|namespace| (namespace.prefix().to_owned(), namespace.uri().to_owned()))
            .collect::<Vec<_>>()
    } else if let Some(declarations) = declarations {
        declarations
            .iter()
            .filter(|(prefix, _)| !prefix.is_empty() && prefix != "xml")
            .cloned()
            .collect()
    } else {
        local_namespaces(element)
            .into_iter()
            .map(|namespace| (namespace.prefix().to_owned(), namespace.uri().to_owned()))
            .collect()
    };
    for (prefix, uri) in namespaces {
        let _ = write!(output, " xmlns:{}=\"{}\"", prefix, escape_attribute(&uri));
    }
    for attribute in ordered_attributes(element, attribute_order) {
        let attribute_node = Node::Attribute(attribute);
        let name = attribute_prefixes
            .and_then(|prefixes| prefixes.get(&attribute))
            .map_or_else(
                || attribute_node.lexical_name(),
                |prefix| format!("{prefix}:{}", attribute.name().local_part()),
            );
        let _ = write!(
            output,
            " {}=\"{}\"",
            name,
            escape_attribute(attribute.value())
        );
    }
    if let Some(trailing) = trailing {
        for (prefix, uri) in trailing {
            if prefix.is_empty() {
                let _ = write!(output, " xmlns=\"{}\"", escape_attribute(uri));
            } else {
                let _ = write!(output, " xmlns:{}=\"{}\"", prefix, escape_attribute(uri));
            }
        }
    }
    if inner.is_empty() && !expanded {
        output.push_str(" />");
        return output;
    }
    output.push('>');
    output.push_str(inner);
    let _ = write!(output, "</{name}>");
    output
}

#[allow(
    clippy::mutable_key_type,
    reason = "sxd DOM keys use immutable pointer identity"
)]
pub(crate) fn prepare_serialization_bindings<'d>(
    document: dom::Document<'d>,
    metadata: &mut CdataNodes<'d>,
) {
    enum Visit<'d> {
        Enter(dom::Element<'d>),
        Exit(Vec<(String, Option<String>)>, Option<String>),
    }
    let mut visits = document
        .root()
        .children()
        .into_iter()
        .rev()
        .filter_map(dom::ChildOfRoot::element)
        .map(Visit::Enter)
        .collect::<Vec<_>>();
    let mut bindings = HashMap::from([("xml".to_owned(), XML_NAMESPACE.to_owned())]);
    let mut default_namespace: Option<String> = None;
    let mut next_prefix = 1_usize;
    while let Some(visit) = visits.pop() {
        let element = match visit {
            Visit::Enter(element) => element,
            Visit::Exit(changes, previous_default) => {
                for (prefix, previous) in changes.into_iter().rev() {
                    if let Some(previous) = previous {
                        bindings.insert(prefix, previous);
                    } else {
                        bindings.remove(&prefix);
                    }
                }
                default_namespace = previous_default;
                continue;
            }
        };
        let previous_default = default_namespace.clone();
        let local_default = element.default_namespace_uri().map(str::to_owned);
        if let Some(namespace) = local_default.as_ref() {
            default_namespace = Some(namespace.clone());
        }
        let declarations = metadata
            .namespace_declarations
            .get(&element)
            .cloned()
            .unwrap_or_else(|| {
                local_namespaces(element)
                    .into_iter()
                    .map(|namespace| (namespace.prefix().to_owned(), namespace.uri().to_owned()))
                    .collect()
            });
        let mut changes = Vec::new();
        let mut local_prefixes = HashSet::new();
        for (prefix, uri) in declarations {
            if prefix.is_empty() {
                continue;
            }
            local_prefixes.insert(prefix.clone());
            let previous = bindings.insert(prefix.clone(), uri);
            changes.push((prefix, previous));
        }
        if let Some(namespace) = element.name().namespace_uri() {
            if let Some(prefix) = element
                .preferred_prefix()
                .filter(|prefix| !prefix.is_empty())
            {
                if bindings.get(prefix).map(String::as_str) != Some(namespace)
                    && !local_prefixes.contains(prefix)
                {
                    register_serialization_prefix(
                        element,
                        prefix,
                        namespace,
                        metadata,
                        &mut bindings,
                        &mut local_prefixes,
                        &mut changes,
                    );
                }
            } else if default_namespace.is_none() {
                element.set_default_namespace_uri(Some(namespace));
                metadata.generated_default_namespace.insert(element);
                default_namespace = Some(namespace.to_owned());
            }
        }
        for attribute in element.attributes() {
            let Some(namespace) = attribute.name().namespace_uri() else {
                continue;
            };
            let preferred = attribute
                .preferred_prefix()
                .filter(|prefix| !prefix.is_empty());
            if preferred
                .is_some_and(|prefix| bindings.get(prefix).map(String::as_str) == Some(namespace))
            {
                continue;
            }
            let prefix = serialization_prefix(
                element,
                namespace,
                preferred,
                metadata,
                &mut bindings,
                &mut local_prefixes,
                &mut changes,
                &mut next_prefix,
            );
            if preferred != Some(prefix.as_str()) {
                metadata.attribute_prefixes.insert(attribute, prefix);
            }
        }
        visits.push(Visit::Exit(changes, previous_default));
        visits.extend(
            element
                .children()
                .into_iter()
                .rev()
                .filter_map(dom::ChildOfElement::element)
                .map(Visit::Enter),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn serialization_prefix<'d>(
    element: dom::Element<'d>,
    uri: &str,
    preferred: Option<&str>,
    metadata: &mut CdataNodes<'d>,
    bindings: &mut HashMap<String, String>,
    local_prefixes: &mut HashSet<String>,
    changes: &mut Vec<(String, Option<String>)>,
    next_prefix: &mut usize,
) -> String {
    if let Some(prefix) = preferred
        .filter(|prefix| !matches!(*prefix, "xml" | "xmlns") && !local_prefixes.contains(*prefix))
    {
        register_serialization_prefix(
            element,
            prefix,
            uri,
            metadata,
            bindings,
            local_prefixes,
            changes,
        );
        return prefix.to_owned();
    }
    if let Some(prefix) = bindings
        .iter()
        .filter(|(prefix, value)| {
            !prefix.is_empty()
                && *value == uri
                && (prefix.as_str() != "xml" || uri == XML_NAMESPACE)
        })
        .map(|(prefix, _)| prefix)
        .min()
    {
        return prefix.clone();
    }
    loop {
        let prefix = format!("ns{}", *next_prefix);
        *next_prefix = next_prefix.saturating_add(1);
        if !bindings.contains_key(&prefix) {
            register_serialization_prefix(
                element,
                &prefix,
                uri,
                metadata,
                bindings,
                local_prefixes,
                changes,
            );
            return prefix;
        }
    }
}

fn register_serialization_prefix<'d>(
    element: dom::Element<'d>,
    prefix: &str,
    uri: &str,
    metadata: &mut CdataNodes<'d>,
    bindings: &mut HashMap<String, String>,
    local_prefixes: &mut HashSet<String>,
    changes: &mut Vec<(String, Option<String>)>,
) {
    element.register_prefix(prefix, uri);
    metadata
        .namespace_declarations
        .entry(element)
        .or_default()
        .push((prefix.to_owned(), uri.to_owned()));
    metadata
        .generated_namespaces
        .entry(element)
        .or_default()
        .insert(prefix.to_owned());
    local_prefixes.insert(prefix.to_owned());
    let previous = bindings.insert(prefix.to_owned(), uri.to_owned());
    changes.push((prefix.to_owned(), previous));
}

fn subtree_uses_default_namespace(element: dom::Element<'_>, namespace: &str) -> bool {
    (element.preferred_prefix().is_none() && element.name().namespace_uri() == Some(namespace))
        || element.children().into_iter().any(|child| {
            child
                .element()
                .is_some_and(|child| subtree_uses_default_namespace(child, namespace))
        })
}

pub(crate) fn local_namespaces(element: dom::Element<'_>) -> Vec<dom::Namespace<'_>> {
    let parent = match element.parent() {
        Some(dom::ParentOfChild::Element(parent)) => parent.namespaces_in_scope(),
        _ => Vec::new(),
    };
    let mut namespaces = element
        .namespaces_in_scope()
        .into_iter()
        .filter(|namespace| !matches!(namespace.prefix(), "" | "xml"))
        .filter(|namespace| {
            parent.iter().all(|candidate| {
                candidate.prefix() != namespace.prefix() || candidate.uri() != namespace.uri()
            })
        })
        .collect::<Vec<_>>();
    namespaces.sort_by(|left, right| left.prefix().cmp(right.prefix()));
    namespaces
}

pub(crate) fn local_default_namespace_declaration(element: dom::Element<'_>) -> Option<String> {
    if let Some(namespace) = element.default_namespace_uri() {
        return Some(namespace.into());
    }
    let Some(dom::ParentOfChild::Element(parent)) = element.parent() else {
        return None;
    };
    let inherited = parent.recursive_default_namespace_uri()?;
    let parent_namespace = parent
        .default_namespace_uri()
        .or_else(|| parent.name().namespace_uri());
    (element.name().namespace_uri().is_none()
        && !inherited.is_empty()
        && parent_namespace == Some(inherited))
    .then(String::new)
}

fn escape_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_attribute(value: &str) -> String {
    escape_text(value)
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
        .replace('\t', "&#x9;")
        .replace('\r', "&#xD;")
        .replace('\n', "&#xA;")
}

#[cfg(test)]
mod tests {
    use super::{
        XPath, XmlQueryError, eager_xpath_prefix, known_live_xpath, select, select_limited,
        select_stored,
    };

    #[test]
    fn xpath_comparisons_axes_and_utf16_strings() {
        let xml = "<root><x a='1'><a>1</a><a>9</a><s>😀</s></x><after/></root>";
        for (path, count) in [
            ("/root/x[a='1' and a!='1' and not(b!='1')]", 1),
            ("/root/x[a > 5 and 5 < a and a >= 9 and a < 2]", 1),
            ("/root/x/a[1.5]", 0),
            ("/root/x/@a/following::*[1][self::a]", 1),
            ("/root/x[number('1e2')=100 or number('+1')=1]", 0),
            ("/root/x[number('inFinity') > 1]", 1),
            ("/root/x[number('+Infinity') > 1]", 0),
            ("/root/x[number(' 1 ')=1]", 0),
            ("/root/x[number(' 1 ')=1]", 0),
            ("/root/x[number('-.5')=-0.5 and number('1.')=1]", 1),
            ("/root/x/s[string-length(.)=2]", 1),
            ("/root/x/s[substring(.,1,1)!=substring(.,2,1)]", 1),
            ("/root/x/s[concat(substring(.,1,1),substring(.,2,1))=.]", 1),
            ("/root/x/s[string-length(substring(.,1,1))=1]", 1),
            ("/root/x/s[contains(.,substring(.,2,1))]", 1),
            (
                "/root/x/s[string-length(substring-before(.,substring(.,2,1)))=1]",
                1,
            ),
            (
                "/root/x/s[string-length(substring-after(.,substring(.,1,1)))=1]",
                1,
            ),
        ] {
            assert_eq!(select(xml, path, 0).unwrap().len(), count, "{path}");
        }
    }

    #[test]
    fn xpath_predicate_order_depends_on_grouping() {
        let xml = "<r><a><x>1</x><x>2</x><x>3</x></a><b><x>4</x></b></r>";
        for (path, expected) in [
            ("//x[1]", vec!["1", "4"]),
            ("(//x)[1]", vec!["1"]),
            ("//x[3]/preceding-sibling::*[1]", vec!["2"]),
            ("(//x[3]/preceding-sibling::*)[1]", vec!["1"]),
            ("//x[3] | //x[1] | //a/x[last()]", vec!["1", "3", "4"]),
        ] {
            assert_eq!(select(xml, path, 1).unwrap(), expected, "{path}");
        }
        for path in [
            "//missing[count(1)]",
            "//x[true() or name('a')]",
            "//missing[1 | 2]",
        ] {
            assert!(
                matches!(select(xml, path, 1), Err(XmlQueryError::Path(_))),
                "{path}"
            );
        }
    }

    #[test]
    fn xpath_search_handles_long_repeated_prefixes() {
        let xml = format!("<root>{}</root>", "a".repeat(100_000));
        let needle = format!("{}b", "a".repeat(1_999));
        for function in ["contains", "substring-before", "substring-after"] {
            let predicate = format!("{function}(.,'{needle}')");
            let path = format!("/root[not({predicate})]");
            assert_eq!(select(&xml, &path, 0).unwrap().len(), 1, "{function}");
        }
    }

    #[test]
    fn xpath_large_node_set_comparisons() {
        let xml = format!(
            "<root>{}{}<c>NaN</c></root>",
            "<a>1</a>".repeat(2000),
            "<b>1</b>".repeat(2000)
        );
        for (predicate, count) in [
            ("a=b", 1),
            ("a!=b", 0),
            ("a<b", 0),
            ("a<=b", 1),
            ("a>c", 0),
            ("c>=a", 0),
        ] {
            let path = format!("/root[{predicate}]");
            assert_eq!(select(&xml, &path, 0).unwrap().len(), count, "{predicate}");
        }
    }

    #[test]
    fn xpath_wide_and_nested_expressions_are_bounded() {
        let wide = format!("/root[{}]", vec!["true()"; 1000].join(" and "));
        assert_eq!(select("<root/>", &wide, 0).unwrap().len(), 1);
        let nested = format!("/root[{}true(){}]", "(".repeat(64), ")".repeat(64));
        assert_eq!(select("<root/>", &nested, 0).unwrap().len(), 1);
        let deep = format!("/root[{}true(){}]", "(".repeat(6400), ")".repeat(6400));
        assert!(matches!(
            select("<root/>", &deep, 0),
            Err(XmlQueryError::Path(_))
        ));
        let grouped = format!(
            "{}(/root)[1]{}[last()]",
            "(".repeat(6400),
            ")[1]".repeat(6400)
        );
        let _ = super::eager_xpath_prefix(&grouped);
        assert!(matches!(
            select("<root/>", &grouped, 0),
            Err(XmlQueryError::Path(_))
        ));
    }

    #[test]
    fn limited_projection_retains_full_count() {
        let xml = "<root><item>a</item><item>b</item></root>";
        assert_eq!(
            select_limited(xml, "/root/item", 1, false, 1).unwrap(),
            (2, vec!["a".into()])
        );
        assert_eq!(
            select_limited(xml, "/root/item", 1, false, 0).unwrap(),
            (2, Vec::new())
        );
        assert!(select_limited(xml, "//*[", 1, false, 0).is_err());
    }

    #[test]
    fn positional_step_capture_does_not_freeze_unrelated_filters() {
        for (path, expected) in [
            ("/root/item[1]", Some(("/root/item[1]", ""))),
            (
                "/root/item[position()>0]/text()",
                Some(("/root/item[position()>0]", "/text()")),
            ),
            ("/root/item[1]/../item", Some(("/root/item[1]/..", "/item"))),
            ("/root/item[floor(1)]", Some(("/root/item[floor(1)]", ""))),
            ("/root/item[@n + 1]", Some(("/root/item[@n + 1]", ""))),
            (
                "(/root/item)[last()]/child",
                Some(("(/root/item)[last()]", "/child")),
            ),
            ("/root/item", None),
            ("(/root/item)[1]", None),
            ("/root/item[@id='1']", None),
            ("/root/item[1 and @id]", None),
            ("/root/item[child[position()=1]]", None),
            ("/root/item[count(child[position()=1])>0]", None),
            ("/root/item[1] | /root/item", None),
        ] {
            assert_eq!(eager_xpath_prefix(path), expected, "{path}");
        }
        for path in [
            "/root/item",
            "(/root/item)[1]",
            "/root/item[@id='1']",
            "/root/item[child[position()=1]]",
            "/root/item[count(child[position()=1])>0]",
        ] {
            assert!(known_live_xpath(path), "{path}");
        }
        for path in [
            "/root/item[1] | /root/item",
            "/root/item/ancestor::root",
            "(/root/item)[last() and @id='b']",
        ] {
            assert!(!known_live_xpath(path), "{path}");
        }
    }

    #[test]
    fn validates_xpath_prefixes_without_scanning_literals_or_axes() {
        let validate = |path: &str| XPath::parse(path).map(drop);
        assert_eq!(
            validate("/root[@url='http://example/x']/namespace::x"),
            Ok(())
        );
        assert_eq!(
            validate("/root/@xml:lang"),
            Err("unbound XPath namespace prefix: xml".into())
        );
        assert_eq!(validate("/root[lang('en')]/namespace::xml"), Ok(()));
        assert_eq!(
            validate("/missing:item"),
            Err("unbound XPath namespace prefix: missing".into())
        );
        let unicode_prefix = "é\u{301}\u{203f}";
        assert_eq!(
            validate(&format!("/{unicode_prefix}:item")),
            Err(format!("unbound XPath namespace prefix: {unicode_prefix}"))
        );
        assert_eq!(validate("/root[@value='a:b']/namespace::x"), Ok(()));
    }

    #[test]
    fn projects_namespace_nodes_like_namespace_attributes() {
        let xml = "<root xmlns:x='urn:x'/>";
        let path = "/root/namespace::*[name()='x']";
        assert_eq!(select(xml, path, 0).unwrap(), ["urn:x".to_owned()]);
        assert_eq!(select(xml, path, 1).unwrap(), ["urn:x".to_owned()]);
        assert_eq!(select(xml, path, 2).unwrap(), ["urn:x".to_owned()]);
        assert_eq!(
            select(xml, path, 3).unwrap(),
            ["xmlns:x=\"urn:x\"".to_owned()]
        );
        assert_eq!(select(xml, path, 4).unwrap(), ["xmlns:x".to_owned()]);
    }

    #[test]
    fn default_namespace_axis_respects_inheritance_and_reset() {
        let xml =
            "<root xmlns='urn:d' xmlns:x='urn:d'><child/><plain xmlns=''><leaf/></plain></root>";
        let root = "/*/namespace::*[name()='']";
        let child = "/*/*[name()='child']/namespace::node()[name()='']";
        let reset = "/*/*[name()='plain']/namespace::*[name()='']";
        assert_eq!(select(xml, root, 0).unwrap(), ["urn:d".to_owned()]);
        assert_eq!(select(xml, child, 4).unwrap(), ["xmlns".to_owned()]);
        assert!(select(xml, reset, 0).unwrap().is_empty());
        assert_eq!(
            select(xml, "/*[namespace::*[name()=''] and name()='root']", 3).unwrap(),
            ["<root xmlns=\"urn:d\" xmlns:x=\"urn:d\"><child /><plain xmlns=\"\"><leaf /></plain></root>".to_owned()]
        );
    }

    #[test]
    fn namespace_axis_rewriting_skips_literals_and_preserves_explicit_names() {
        let xml = "<x:root xmlns='urn:d' xmlns:x='urn:d' value='namespace::*'/>";
        let path = "/*[name()='x:root' and @value='namespace::*' and namespace::*[name()='']]";
        assert_eq!(select(xml, path, 4).unwrap(), ["x:root".to_owned()]);
        assert_eq!(
            select(xml, "/*/namespace::x", 0).unwrap(),
            ["urn:d".to_owned()]
        );
    }

    #[test]
    fn explicit_xml_namespace_survives_element_serialization() {
        let xml = "<root xmlns:xml='http://www.w3.org/XML/1998/namespace'><x/></root>";
        assert_eq!(
            select(xml, "/*[namespace::*[name()='xml']]", 3).unwrap(),
            ["<root xmlns:xml=\"http://www.w3.org/XML/1998/namespace\"><x /></root>".to_owned()]
        );
        let implicit = "<root><x/></root>";
        assert_eq!(
            select(implicit, "/*[namespace::*[name()='xml']]", 3).unwrap(),
            ["<root><x /></root>".to_owned()]
        );
    }

    #[test]
    fn redundant_explicit_namespace_declaration_survives_serialization() {
        let xml = "<root xmlns:x='urn:x'><child xmlns:x='urn:x'/></root>";
        assert_eq!(
            select(xml, "/root[namespace::*[name()='x']]", 3).unwrap(),
            ["<root xmlns:x=\"urn:x\"><child xmlns:x=\"urn:x\" /></root>".to_owned()]
        );
    }

    #[test]
    fn implicit_xml_override_obeys_explicit_shadowing_and_predicates() {
        fn query(xml: &str, path: &str, style: i64, value: &str) -> Vec<String> {
            let (package, markers) =
                crate::xml_tree::parse_document_with_empty(xml, false).unwrap();
            let document = package.as_document();
            let mut metadata = crate::xml_tree::materialize_cdata(document, markers, true);
            metadata.implicit_xml_override = Some(value.into());
            super::select_document(document, &mut metadata, xml, path, style).unwrap()
        }
        let xml = "<root><child xmlns:xml='http://www.w3.org/XML/1998/namespace'/><plain/></root>";
        for path in [
            "/root/namespace::xml[1]",
            "/root/namespace::*[name()='xml'][1]",
            "/root/namespace::*[local-name()='xml' and .='urn:new']",
        ] {
            assert_eq!(
                query(xml, path, 0, "urn:new"),
                ["urn:new".to_owned()],
                "{path}"
            );
        }
        assert_eq!(
            query(xml, "/root/namespace::xml", 3, "urn:new"),
            ["xmlns:xml=\"urn:new\"".to_owned()]
        );
        assert_eq!(
            query(xml, "/root/plain/namespace::xml", 4, "urn:new"),
            ["xmlns:xml".to_owned()]
        );
        assert_eq!(
            query(xml, "/root/child/namespace::xml", 0, "urn:new"),
            [super::XML_NAMESPACE.to_owned()]
        );
        assert!(query(xml, "/root/namespace::xml", 0, "").is_empty());
        assert_eq!(
            query(xml, "/root/child/namespace::xml", 0, ""),
            [super::XML_NAMESPACE.to_owned()]
        );
        assert_eq!(
            query(xml, "/root[namespace::xml='urn:new']", 3, "urn:new"),
            ["<root><child xmlns:xml=\"http://www.w3.org/XML/1998/namespace\" /><plain /></root>".to_owned()]
        );
    }

    #[test]
    fn materializes_inherited_namespaces_for_inner_xml() {
        let xml = "<root xmlns:x='urn:x'><x:item><x:child /></x:item></root>";
        assert_eq!(
            select(xml, "/*[local-name()='root']", 2).unwrap(),
            ["<x:item xmlns:x=\"urn:x\"><x:child /></x:item>".to_owned()]
        );
    }

    #[test]
    fn projected_fragments_only_inherit_used_namespaces() {
        let xml =
            "<root xmlns:x='urn:x' xmlns:y='urn:y'><a><x:item><b y:attr='1'/></x:item></a></root>";
        for _ in 0..20 {
            assert_eq!(
                select(xml, "/root/a", 2).unwrap(),
                [
                    "<x:item xmlns:x=\"urn:x\"><b y:attr=\"1\" xmlns:y=\"urn:y\" /></x:item>"
                        .to_owned()
                ]
            );
        }
        let xml = "<root xmlns='urn:a'><child><plain xmlns=''><leaf /></plain></child></root>";
        assert_eq!(
            select(xml, "/*/*", 3).unwrap(),
            ["<child xmlns=\"urn:a\"><plain xmlns=\"\"><leaf /></plain></child>".to_owned()]
        );
    }

    #[test]
    fn projected_namespace_alias_order_matches_attribute_order_after_reparse() {
        let xml = "<root xmlns:x='urn:same' xmlns:y='urn:same'><a><x:item y:attr='v'/></a></root>";
        let fragment = select(xml, "/root/a", 2).unwrap().pop().unwrap();
        assert_eq!(
            fragment,
            "<x:item y:attr=\"v\" xmlns:y=\"urn:same\" xmlns:x=\"urn:same\" />"
        );
        assert_eq!(
            select(&fragment, "/*/namespace::*[1]", 4).unwrap(),
            ["xmlns:x"]
        );
    }

    #[test]
    fn selects_nodes_in_document_order_and_formats_all_styles() {
        let xml = "<root><item id=\"1\">a<b />c</item><!--x--><item>z</item></root>";
        assert_eq!(
            select(xml, "/root/item", 1).unwrap(),
            ["ac".to_owned(), "z".to_owned()]
        );
        assert_eq!(
            select(xml, "/root/item[1]", 2).unwrap(),
            ["a<b />c".to_owned()]
        );
        assert_eq!(
            select(xml, "/root/item[1]", 3).unwrap(),
            ["<item id=\"1\">a<b />c</item>".to_owned()]
        );
        assert_eq!(select(xml, "/root/item/@id", 0).unwrap(), ["1".to_owned()]);
        assert_eq!(select(xml, "/root/item/@id", 4).unwrap(), ["id".to_owned()]);
    }

    #[test]
    fn rejects_non_node_sets_and_unsafe_documents() {
        assert_eq!(
            select("<root />", "count(/root)", 0),
            Err(XmlQueryError::NotNodeSet)
        );
        assert!(matches!(
            select("<!DOCTYPE root><root />", "/root", 0),
            Err(XmlQueryError::Document(_))
        ));
        assert_eq!(
            select("<root><![CDATA[x]]></root>", "/root", 3).unwrap(),
            ["<root><![CDATA[x]]></root>".to_owned()]
        );
        assert_eq!(
            select("<root><![CDATA[x<y]]></root>", "/root/text()", 3).unwrap(),
            ["<![CDATA[x<y]]>".to_owned()]
        );
        assert_eq!(
            select("<root>a&amp;<![CDATA[x<y]]>b</root>", "/root/text()", 3,).unwrap(),
            ["a&amp;".to_owned()]
        );
    }

    #[test]
    fn xpath_coalesces_text_runs_without_changing_their_physical_projection() {
        let xml = "<root>abc<![CDATA[def]]>ghi</root>";
        assert_eq!(select(xml, "/root/text()", 0).unwrap(), ["abc"]);
        assert_eq!(
            select(xml, "/root[text()='abcdefghi']", 0).unwrap().len(),
            1
        );
        assert!(select(xml, "/root[text()='abc']", 0).unwrap().is_empty());
        assert_eq!(select(xml, "/root", 3).unwrap(), [xml]);
        let separated = "<root>abc<!--separator--><![CDATA[def]]>ghi</root>";
        assert_eq!(
            select(separated, "/root/text()", 0).unwrap(),
            ["abc", "def"]
        );
        assert_eq!(
            select(separated, "/root[text()='defghi']", 0)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            select(separated, "/root/text()[2]", 4).unwrap(),
            ["#cdata-section"]
        );
    }

    #[test]
    fn stored_empty_documents_remain_queryable() {
        assert!(matches!(
            select("", "/root", 0),
            Err(XmlQueryError::Document(_))
        ));
        assert_eq!(select_stored("", "/root", 0).unwrap(), Vec::<String>::new());
        assert_eq!(select_stored("", "/", 3).unwrap(), [String::new()]);
        let prolog = "<?xml version='1.0'?><!--before--><?state ready?>";
        assert!(matches!(
            select(prolog, "/root", 0),
            Err(XmlQueryError::Document(_))
        ));
        assert_eq!(
            select_stored(prolog, "/root", 0).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(select_stored(prolog, "/", 3).unwrap(), [prolog.to_owned()]);
    }

    #[test]
    fn preserves_namespace_declarations_in_lexical_output() {
        let xml = "<root xmlns=\"urn:d\" xmlns:x=\"urn:x\"><x:item x:id=\"1\" /></root>";
        assert_eq!(
            select(xml, "/*[local-name()='root']", 3).unwrap(),
            [xml.to_owned()]
        );
        assert_eq!(
            select(xml, "//*[local-name()='item']/@*[local-name()='id']", 3).unwrap(),
            ["x:id=\"1\"".to_owned()]
        );
        let inherited = "<root xmlns=\"urn:d\" xmlns:x=\"urn:x\"><item><x:child /></item></root>";
        assert_eq!(
            select(inherited, "//*[local-name()='item']", 3).unwrap(),
            ["<item xmlns=\"urn:d\"><x:child xmlns:x=\"urn:x\" /></item>".to_owned()]
        );
    }

    #[test]
    fn xpath_axes_preserve_attribute_and_namespace_order() {
        let xml = "<root xmlns:p='urn:p' xmlns:q='urn:q' z='1' a='2' c='3'><p:item/></root>";
        assert_eq!(select(xml, "/root/@*", 4).unwrap(), ["z", "a", "c"]);
        assert_eq!(select(xml, "/root/@*[1]", 4).unwrap(), ["z"]);
        for _ in 0..8 {
            assert_eq!(
                select(xml, "/root/*[1]/namespace::*", 4).unwrap(),
                ["xmlns:q", "xmlns:p", "xmlns:xml"]
            );
        }
        for path in [
            "/root/*[1]/namespace::*[1]",
            "(/root/*[1]/namespace::*)[1]",
            "(/root/*[1]/namespace::p | /root/*[1]/namespace::q)[1]",
        ] {
            assert_eq!(select(xml, path, 4).unwrap(), ["xmlns:q"], "{path}");
        }
        assert_eq!(
            select(xml, "/root/*[string(namespace::*)='urn:q']", 4).unwrap(),
            ["p:item"]
        );

        let first = "<root xmlns:p='urn:p' xmlns:q='urn:q' xmlns='urn:d'/>";
        let last = "<root xmlns='urn:d' xmlns:p='urn:p' xmlns:q='urn:q'/>";
        assert_eq!(
            select(first, "/*/namespace::*", 4).unwrap(),
            ["xmlns", "xmlns:q", "xmlns:p", "xmlns:xml"]
        );
        assert_eq!(
            select(last, "/*/namespace::*", 4).unwrap(),
            ["xmlns:q", "xmlns:p", "xmlns", "xmlns:xml"]
        );
        let shadowed = "<root xmlns:p='urn:p' xmlns:q='urn:q'><child xmlns:p='urn:new' xmlns:z='urn:z'/></root>";
        assert_eq!(
            select(shadowed, "/root/child/namespace::*", 4).unwrap(),
            ["xmlns:z", "xmlns:p", "xmlns:q", "xmlns:xml"]
        );
        assert_eq!(
            select(shadowed, "/root/child/namespace::*[2]", 0).unwrap(),
            ["urn:new"]
        );
        let explicit_xml =
            "<root xmlns:p='urn:p' xmlns:xml='http://www.w3.org/XML/1998/namespace'/>";
        assert_eq!(
            select(explicit_xml, "/root/namespace::*", 4).unwrap(),
            ["xmlns:xml", "xmlns:p"]
        );
    }

    #[test]
    fn projects_elements_from_documents_with_xml_declarations() {
        let xml = "<?xml version=\"1.0\"?><root><item a=\"1\">text</item></root>";
        assert_eq!(select(xml, "/root/item", 2).unwrap(), ["text".to_owned()]);
        assert_eq!(
            select(xml, "/root/item", 3).unwrap(),
            ["<item a=\"1\">text</item>".to_owned()]
        );
        assert_eq!(select(xml, "/", 2).unwrap(), [xml.to_owned()]);
        assert_eq!(select(xml, "/", 3).unwrap(), [xml.to_owned()]);
    }

    #[test]
    fn preserves_cdata_when_projecting_the_document_node() {
        let xml = "<?xml version=\"1.0\"?><root><![CDATA[a<b]]></root>";
        assert_eq!(select(xml, "/", 2).unwrap(), [xml.to_owned()]);
        assert_eq!(select(xml, "/", 3).unwrap(), [xml.to_owned()]);
        assert_eq!(select(xml, "/root", 1).unwrap(), ["a<b".to_owned()]);
        assert_eq!(
            select(xml, "/root", 2).unwrap(),
            ["<![CDATA[a<b]]>".to_owned()]
        );
        assert_eq!(
            select(xml, "/root", 3).unwrap(),
            ["<root><![CDATA[a<b]]></root>".to_owned()]
        );

        let inherited = "<root xmlns='urn:d'><item><![CDATA[x<y]]></item><plain>ok</plain></root>";
        assert_eq!(
            select(inherited, "//*[local-name()='item']", 3).unwrap(),
            ["<item xmlns=\"urn:d\"><![CDATA[x<y]]></item>".to_owned()]
        );
        assert_eq!(
            select(inherited, "//*[local-name()='plain']", 3).unwrap(),
            ["<plain xmlns=\"urn:d\">ok</plain>".to_owned()]
        );
    }
}
