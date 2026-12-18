use std::{
    borrow::Borrow,
    collections::{BTreeMap, HashMap, HashSet},
    mem::size_of,
    sync::{Arc, OnceLock},
};

use quick_xml::{Reader, events::Event};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sxd_document::{Package, QName, XmlChar, dom};

use crate::{
    xml_document::{
        MAX_XML_DEPTH, MAX_XML_NODES, validate_document, validate_document_allow_empty,
    },
    xml_mutation::XmlMutationError,
    xml_query::{
        XML_NAMESPACE, XmlQueryError, coalesce_xpath_elements, coalesce_xpath_text,
        local_default_namespace_declaration, outer_xml_with_cdata, prepare_serialization_bindings,
        project_xpath_node, select_document_limited, validate_document_xpath,
    },
    xml_tree::{CdataNodes, materialize_cdata, ordered_attributes, parse_document_with_empty},
    xpath::{Namespace, Node, XPath},
};

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct XmlNodeId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct XmlName {
    namespace: Option<String>,
    local: String,
    prefix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct XmlAttribute {
    name: XmlName,
    value: String,
    parent: Option<XmlNodeId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct XmlNamespaceTarget {
    owner: Option<XmlNodeId>,
    prefix: String,
    value: String,
    implicit: bool,
}

fn namespace_targets_empty(targets: &Arc<BTreeMap<XmlNodeId, XmlNamespaceTarget>>) -> bool {
    targets.is_empty()
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum XmlNode {
    Root {
        children: Vec<XmlNodeId>,
    },
    Element {
        name: XmlName,
        default_namespace: Option<String>,
        // An empty prefix marks the default declaration's position.
        namespaces: Vec<(String, String)>,
        attributes: Vec<XmlNodeId>,
        children: Vec<XmlNodeId>,
        parent: Option<XmlNodeId>,
        expanded: bool,
    },
    Attribute(XmlAttribute),
    Text {
        value: String,
        cdata: Option<String>,
        parent: Option<XmlNodeId>,
    },
    Comment {
        value: String,
        parent: Option<XmlNodeId>,
    },
    ProcessingInstruction {
        target: String,
        value: Option<String>,
        parent: Option<XmlNodeId>,
    },
}

struct XmlImportFrame<'d> {
    id: XmlNodeId,
    children: Vec<dom::ChildOfElement<'d>>,
    next_child: usize,
    imported_children: Vec<XmlNodeId>,
}

struct XmlCloneTask {
    source_id: XmlNodeId,
    parent: Option<XmlNodeId>,
    attribute: bool,
}

#[derive(Debug, Clone, Default)]
struct XmlNodeChunk {
    nodes: BTreeMap<XmlNodeId, Arc<XmlNode>>,
    bytes: OnceLock<usize>,
}

type XmlNodeChunks = BTreeMap<XmlNodeId, Arc<XmlNodeChunk>>;
const XML_NODE_CHUNK_SIZE: usize = 256;

#[derive(Debug, Clone, Default)]
struct XmlNodes {
    chunks: Arc<XmlNodeChunks>,
    detached_pending: Option<bool>,
    namespace_pending: Option<bool>,
    bytes: OnceLock<usize>,
    len: usize,
    valid: OnceLock<()>,
    live: OnceLock<bool>,
}

impl PartialEq for XmlNodes {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl Eq for XmlNodes {}

impl Serialize for XmlNodes {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.len()))?;
        for (id, node) in self {
            map.serialize_entry(id, node)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for XmlNodes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let nodes = BTreeMap::<XmlNodeId, Arc<XmlNode>>::deserialize(deserializer)?;
        let mut chunks: XmlNodeChunks = BTreeMap::new();
        let len = nodes.len();
        let mut first = None;
        for (index, (id, node)) in nodes.into_iter().enumerate() {
            if index % XML_NODE_CHUNK_SIZE == 0 {
                first = Some(id);
            }
            Arc::make_mut(
                chunks
                    .entry(first.expect("chunk has first node"))
                    .or_default(),
            )
            .nodes
            .insert(id, node);
        }
        Ok(Self {
            chunks: Arc::new(chunks),
            len,
            ..Self::default()
        })
    }
}

fn xml_node_entry<'a>(
    (id, node): (&'a XmlNodeId, &'a Arc<XmlNode>),
) -> (&'a XmlNodeId, &'a XmlNode) {
    (id, node.as_ref())
}

impl XmlNodes {
    fn get(&self, id: &XmlNodeId) -> Option<&XmlNode> {
        self.chunks
            .range(..=id)
            .next_back()?
            .1
            .nodes
            .get(id)
            .map(Arc::as_ref)
    }

    fn get_mut(&mut self, id: &XmlNodeId) -> Option<&mut XmlNode> {
        self.detached_pending = None;
        self.bytes = OnceLock::new();
        self.valid = OnceLock::new();
        self.live = OnceLock::new();
        let chunks = Arc::make_mut(&mut self.chunks);
        let key = *chunks.range(..=id).next_back()?.0;
        let chunk = chunks.get_mut(&key)?;
        let chunk = Arc::make_mut(chunk);
        chunk.bytes = OnceLock::new();
        chunk.nodes.get_mut(id).map(Arc::make_mut)
    }

    fn insert(&mut self, id: XmlNodeId, node: XmlNode) {
        self.detached_pending = None;
        self.bytes = OnceLock::new();
        self.valid = OnceLock::new();
        self.live = OnceLock::new();
        let chunks = Arc::make_mut(&mut self.chunks);
        let mut key = chunks.range(..=id).next_back().map(|(key, _)| *key);
        if key.is_none()
            && let Some((first, _)) = chunks.first_key_value()
        {
            let first = *first;
            let chunk = chunks.remove(&first).expect("first chunk exists");
            chunks.insert(id, chunk);
            key = Some(id);
        }
        let mut key = key.unwrap_or(id);
        let chunk = Arc::make_mut(chunks.entry(key).or_default());
        if chunk.nodes.len() >= XML_NODE_CHUNK_SIZE && !chunk.nodes.contains_key(&id) {
            if chunk
                .nodes
                .last_key_value()
                .is_some_and(|(last, _)| id > *last)
            {
                chunks.insert(id, Arc::default());
                key = id;
            } else {
                let split = *chunk
                    .nodes
                    .keys()
                    .nth(XML_NODE_CHUNK_SIZE / 2)
                    .expect("full chunk has middle node");
                let upper = chunk.nodes.split_off(&split);
                chunk.bytes = OnceLock::new();
                chunks.insert(
                    split,
                    Arc::new(XmlNodeChunk {
                        nodes: upper,
                        bytes: OnceLock::new(),
                    }),
                );
                if id >= split {
                    key = split;
                }
            }
        }
        let chunk = Arc::make_mut(chunks.get_mut(&key).expect("target chunk exists"));
        chunk.bytes = OnceLock::new();
        if chunk.nodes.insert(id, Arc::new(node)).is_none() {
            self.len += 1;
        }
    }

    fn remove(&mut self, id: &XmlNodeId) {
        self.detached_pending = None;
        self.bytes = OnceLock::new();
        self.valid = OnceLock::new();
        self.live = OnceLock::new();
        let chunks = Arc::make_mut(&mut self.chunks);
        let Some(key) = chunks.range(..=id).next_back().map(|(key, _)| *key) else {
            return;
        };
        if let Some(chunk) = chunks.get_mut(&key) {
            let chunk = Arc::make_mut(chunk);
            chunk.bytes = OnceLock::new();
            if chunk.nodes.remove(id).is_some() {
                self.len -= 1;
            }
            if chunk.nodes.is_empty() {
                chunks.remove(&key);
            }
        }
    }

    fn contains_key(&self, id: &XmlNodeId) -> bool {
        self.get(id).is_some()
    }

    fn len(&self) -> usize {
        self.len
    }

    fn keys(&self) -> impl DoubleEndedIterator<Item = &XmlNodeId> {
        self.chunks.values().flat_map(|chunk| chunk.nodes.keys())
    }

    fn values(&self) -> impl Iterator<Item = &XmlNode> {
        self.iter().map(|(_, node)| node)
    }

    fn iter(&self) -> impl Iterator<Item = (&XmlNodeId, &XmlNode)> {
        self.chunks
            .values()
            .flat_map(|chunk| chunk.nodes.iter().map(xml_node_entry))
    }
}

impl<'a> IntoIterator for &'a XmlNodes {
    type Item = (&'a XmlNodeId, &'a XmlNode);
    type IntoIter = Box<dyn Iterator<Item = Self::Item> + 'a>;

    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XmlArena {
    root: XmlNodeId,
    next_id: u64,
    revision: u64,
    nodes: XmlNodes,
    #[serde(default, skip_serializing_if = "namespace_targets_empty")]
    namespace_targets: Arc<BTreeMap<XmlNodeId, XmlNamespaceTarget>>,
    #[serde(default, skip_serializing_if = "is_false")]
    namespace_mutated: bool,
    declaration: Option<String>,
    allow_empty: bool,
}

// Snapshot budgets use the arena layout from before the detached-node cache.
#[allow(dead_code)]
struct XmlArenaBudgetLayout {
    root: XmlNodeId,
    next_id: u64,
    revision: u64,
    nodes: Arc<BTreeMap<XmlNodeId, Arc<XmlNode>>>,
    namespace_targets: Arc<BTreeMap<XmlNodeId, XmlNamespaceTarget>>,
    namespace_mutated: bool,
    declaration: Option<String>,
    allow_empty: bool,
}

const MAX_ARENA_NODES: usize = MAX_XML_NODES;
const MAX_ARENA_DEPTH: usize = MAX_XML_DEPTH;
const XMLNS_NAMESPACE: &str = "http://www.w3.org/2000/xmlns/";

enum SelectedNode {
    Existing(XmlNodeId),
    Namespace {
        context: XmlNodeId,
        prefix: String,
        value: String,
    },
}

#[allow(
    clippy::mutable_key_type,
    reason = "sxd DOM node keys use immutable pointer identity for ID mapping"
)]
impl SelectedNode {
    fn capture<'d>(
        node: Node<'d>,
        ids: &HashMap<Node<'d>, XmlNodeId>,
    ) -> Result<Self, XmlMutationError> {
        let target = match node {
            Node::Namespace(ns) => Node::Element(ns.parent),
            _ => node,
        };
        let id = ids
            .get(&target)
            .copied()
            .ok_or_else(|| XmlMutationError::Path("XPath selected an unsupported node".into()))?;
        Ok(match node {
            Node::Namespace(ns) => Self::Namespace {
                context: id,
                prefix: ns.prefix.into(),
                value: ns.uri.into(),
            },
            _ => Self::Existing(id),
        })
    }
}

#[allow(
    clippy::mutable_key_type,
    reason = "sxd DOM node keys use immutable pointer identity for ID mapping"
)]
impl XmlArena {
    pub fn parse(xml: &str, allow_empty: bool) -> Result<Self, XmlMutationError> {
        Self::parse_with_whitespace(xml, allow_empty, true)
    }

    fn parse_with_whitespace(
        xml: &str,
        allow_empty: bool,
        prune: bool,
    ) -> Result<Self, XmlMutationError> {
        let declaration = canonical_declaration(xml);
        let (package, markers) = parse_document_with_empty(xml, allow_empty)?;
        let document = package.as_document();
        let metadata = materialize_cdata(document, markers, prune);
        let root = XmlNodeId(1);
        let mut arena = Self {
            root,
            next_id: 2,
            revision: 0,
            nodes: XmlNodes::default(),
            namespace_targets: Arc::default(),
            namespace_mutated: false,
            declaration,
            allow_empty,
        };
        arena.nodes.insert(
            root,
            XmlNode::Root {
                children: Vec::new(),
            },
        );
        for child in document.root().children() {
            match child {
                dom::ChildOfRoot::Element(element) => {
                    let id = arena.import_element(element, root, &metadata)?;
                    arena.root_children_mut().push(id);
                }
                dom::ChildOfRoot::Comment(comment) => {
                    let id = arena.alloc(XmlNode::Comment {
                        value: comment.text().into(),
                        parent: Some(root),
                    })?;
                    arena.root_children_mut().push(id);
                }
                dom::ChildOfRoot::ProcessingInstruction(instruction) => {
                    let id = arena.alloc(XmlNode::ProcessingInstruction {
                        target: instruction.target().into(),
                        value: instruction.value().map(str::to_owned),
                        parent: Some(root),
                    })?;
                    arena.root_children_mut().push(id);
                }
            }
        }
        arena.validate_integrity()?;
        arena.nodes.valid = OnceLock::from(());
        Ok(arena)
    }

    pub fn select(&mut self, path: &str) -> Result<Vec<XmlNodeId>, XmlMutationError> {
        if let Some(nodes) = self.select_simple_path(path) {
            return Ok(nodes);
        }
        self.select_xpath(path)
    }

    pub(crate) fn normalize_saved(xml: &str) -> Result<String, XmlMutationError> {
        let (package, markers) = parse_document_with_empty(xml, true)?;
        let pruned = materialize_cdata(package.as_document(), markers, true).pruned_whitespace;
        drop(package);
        if pruned {
            Self::parse(xml, true)?.serialize()
        } else {
            Ok(xml.to_owned())
        }
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn mark_mutated(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub(crate) fn shares_storage_with(&self, other: &Self) -> bool {
        self.root == other.root
            && self.next_id == other.next_id
            && self.revision == other.revision
            && Arc::ptr_eq(&self.nodes.chunks, &other.nodes.chunks)
            && Arc::ptr_eq(&self.namespace_targets, &other.namespace_targets)
            && self.namespace_mutated == other.namespace_mutated
            && self.declaration == other.declaration
            && self.allow_empty == other.allow_empty
    }

    fn select_xpath(&mut self, path: &str) -> Result<Vec<XmlNodeId>, XmlMutationError> {
        let xpath = XPath::parse(path).map_err(XmlMutationError::Path)?;
        let package = Package::new();
        let document = package.as_document();
        let mut ids = HashMap::new();
        let mut metadata = CdataNodes::default();
        self.populate_dom(document, &mut ids, &mut metadata);
        let _coalesced = coalesce_xpath_text(document);
        let nodes = xpath.select(&metadata, document.root().into())?;
        let selected = nodes
            .into_iter()
            .map(|node| SelectedNode::capture(node, &ids))
            .collect::<Result<Vec<_>, _>>()?;
        self.resolve_selection(selected)
    }

    fn resolve_selection(
        &mut self,
        selected: Vec<SelectedNode>,
    ) -> Result<Vec<XmlNodeId>, XmlMutationError> {
        let mut namespace_ids = None;
        selected
            .into_iter()
            .map(|node| match node {
                SelectedNode::Existing(id) => Ok(id),
                SelectedNode::Namespace {
                    context,
                    prefix,
                    value,
                } => {
                    let ids = namespace_ids.get_or_insert_with(|| {
                        self.namespace_targets
                            .iter()
                            .map(|(id, target)| {
                                ((target.owner, target.prefix.clone(), target.implicit), *id)
                            })
                            .collect::<HashMap<_, _>>()
                    });
                    self.namespace_target(context, &prefix, &value, ids)
                }
            })
            .collect()
    }

    pub fn select_simple_path(&self, path: &str) -> Option<Vec<XmlNodeId>> {
        if let Some((owner, name)) = simple_attribute_path(path) {
            let mut selected = Vec::new();
            for owner in self.select_simple_path(owner)? {
                if let Some(XmlNode::Element { attributes, .. }) = self.nodes.get(&owner) {
                    selected.extend(attributes.iter().copied().filter(|id| {
                        matches!(self.nodes.get(id), Some(XmlNode::Attribute(attribute))
                            if attribute.name.namespace.is_none() && attribute.name.local == name)
                    }));
                }
            }
            return Some(selected);
        }
        let steps = simple_path_steps(path)?;

        let mut current = vec![self.root];
        for (name, position) in steps {
            let mut next = Vec::new();
            for parent in current {
                let children = match self.nodes.get(&parent) {
                    Some(XmlNode::Root { children } | XmlNode::Element { children, .. }) => {
                        children
                    }
                    _ => continue,
                };
                let mut matches = 0;
                for child in children {
                    if !matches!(self.nodes.get(child), Some(XmlNode::Element { name: node_name, .. }) if name == "*" || node_name.namespace.is_none() && node_name.local == name)
                    {
                        continue;
                    }
                    matches += 1;
                    if position.is_none_or(|position| position == matches) {
                        next.push(*child);
                    }
                    if position.is_some_and(|position| matches >= position) {
                        break;
                    }
                }
            }
            current = next;
        }
        Some(current)
    }

    pub(crate) fn project_simple_namespace(
        &self,
        path: &str,
        style: i64,
        limit: usize,
    ) -> Option<(usize, Vec<String>)> {
        if self.namespace_mutated {
            return None;
        }
        let (owner_path, prefix) = simple_namespace_path(path)?;
        let owners = self.select_simple_path(owner_path)?;
        if owners.len() > 1 {
            return None;
        }
        let mut current = owners.first().copied();
        let mut binding = None;
        while let Some(id) = current {
            let node = self.nodes.get(&id)?;
            if let Some(uri) = self.local_namespace(id, prefix) {
                binding = Some(uri);
                break;
            }
            current = node_parent(node);
        }
        if binding.is_none() && !owners.is_empty() && prefix == "xml" {
            binding = Some(XML_NAMESPACE);
        }
        let binding = binding.filter(|uri| !uri.is_empty());
        let count = usize::from(binding.is_some());
        let values = if count == 0 || limit == 0 {
            Vec::new()
        } else {
            let uri = binding?;
            vec![match style {
                2 => uri
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;"),
                3 => format!("xmlns:{prefix}=\"{}\"", escape_attribute(uri)),
                4 => format!("xmlns:{prefix}"),
                _ => uri.to_owned(),
            }]
        };
        Some((count, values))
    }

    pub fn project_simple(&self, nodes: &[XmlNodeId], style: i64) -> Option<Vec<String>> {
        if !matches!(style, 0..=4) {
            return None;
        }
        nodes
            .iter()
            .map(|id| {
                let XmlNode::Element { name, .. } = self.nodes.get(id)? else {
                    return None;
                };
                Some(match style {
                    1 => {
                        let mut output = String::new();
                        let mut stack = vec![*id];
                        while let Some(id) = stack.pop() {
                            match self.nodes.get(&id)? {
                                XmlNode::Element { children, .. } => {
                                    stack.extend(children.iter().rev().copied())
                                }
                                XmlNode::Text { value, .. } => output.push_str(value),
                                _ => {}
                            }
                        }
                        output
                    }
                    4 => prefixed_name(name),
                    2 | 3 => {
                        let mut output = String::new();
                        if style == 2 {
                            let XmlNode::Element { children, .. } = self.nodes.get(id)? else {
                                return None;
                            };
                            if children.iter().any(|child| {
                                self.serialize_simple_node(*child, &mut output).is_none()
                            }) {
                                return Some(self.project_element_fragment(*id, style));
                            }
                        } else if self.serialize_simple_node(*id, &mut output).is_none() {
                            return Some(self.project_element_fragment(*id, style));
                        }
                        output
                    }
                    _ => String::new(),
                })
            })
            .collect()
    }

    fn project_element_fragment(&self, id: XmlNodeId, style: i64) -> String {
        let package = Package::new();
        let document = package.as_document();
        let mut ids = HashMap::new();
        let mut metadata = CdataNodes::default();
        let element = self.dom_element(id, document, &mut ids, &mut metadata);
        document.root().append_child(element);
        prepare_serialization_bindings(document, &mut metadata);
        project_xpath_node(Node::Element(element), &metadata, "", style)
    }

    fn serialize_simple_node(&self, id: XmlNodeId, output: &mut String) -> Option<()> {
        self.serialize_simple_node_at_depth(id, output, 0)
    }

    fn serialize_simple_node_at_depth(
        &self,
        id: XmlNodeId,
        output: &mut String,
        depth: usize,
    ) -> Option<()> {
        if depth >= 128 {
            return None;
        }
        match self.nodes.get(&id)? {
            XmlNode::Element {
                name,
                default_namespace,
                namespaces,
                attributes,
                children,
                expanded,
                ..
            } if name.namespace.is_none()
                && name.prefix.is_none()
                && default_namespace.is_none()
                && namespaces.is_empty() =>
            {
                output.push('<');
                output.push_str(&name.local);
                for id in attributes {
                    let XmlNode::Attribute(attribute) = self.nodes.get(id)? else {
                        return None;
                    };
                    if attribute.name.namespace.is_some() || attribute.name.prefix.is_some() {
                        return None;
                    }
                    output.push(' ');
                    output.push_str(&attribute.name.local);
                    output.push_str("=\"");
                    output.push_str(&escape_attribute(&attribute.value));
                    output.push('"');
                }
                if children.is_empty() && !expanded {
                    output.push_str(" />");
                } else {
                    output.push('>');
                    for child in children {
                        self.serialize_simple_node_at_depth(*child, output, depth + 1)?;
                    }
                    output.push_str("</");
                    output.push_str(&name.local);
                    output.push('>');
                }
            }
            XmlNode::Text { value, cdata, .. } => {
                if let Some(cdata) = cdata {
                    output.push_str(cdata);
                } else {
                    output.push_str(
                        &value
                            .replace('&', "&amp;")
                            .replace('<', "&lt;")
                            .replace('>', "&gt;"),
                    );
                }
            }
            XmlNode::Comment { value, .. } => {
                output.push_str("<!--");
                output.push_str(value);
                output.push_str("-->");
            }
            XmlNode::ProcessingInstruction { target, value, .. } => {
                output.push_str("<?");
                output.push_str(target);
                if let Some(value) = value {
                    output.push(' ');
                    output.push_str(value);
                }
                output.push_str("?>");
            }
            _ => return None,
        }
        Some(())
    }

    #[cfg(test)]
    pub fn query(&self, xml: &str, path: &str, style: i64) -> Result<Vec<String>, XmlQueryError> {
        Ok(self.query_limited(xml, path, style, usize::MAX)?.1)
    }

    pub(crate) fn query_limited(
        &self,
        xml: &str,
        path: &str,
        style: i64,
        limit: usize,
    ) -> Result<(usize, Vec<String>), XmlQueryError> {
        let package = Package::new();
        let document = package.as_document();
        let mut ids = HashMap::new();
        let mut metadata = CdataNodes::default();
        self.populate_dom(document, &mut ids, &mut metadata);
        select_document_limited(document, &mut metadata, xml, path, style, limit)
    }

    pub(crate) fn project_selected(
        &self,
        selected: &[XmlNodeId],
        xml: &str,
        style: i64,
        limit: usize,
    ) -> Result<Vec<String>, XmlQueryError> {
        let selected = &selected[..selected.len().min(limit)];
        if selected.is_empty() {
            return Ok(Vec::new());
        }
        if let Some(values) = self.project_simple(selected, style) {
            return Ok(values);
        }
        let package = Package::new();
        let document = package.as_document();
        let mut ids = HashMap::new();
        let mut metadata = CdataNodes::default();
        let mapped = self.selection_dom(document, &mut ids, &mut metadata, selected);
        if matches!(style, 2 | 3) {
            prepare_serialization_bindings(document, &mut metadata);
        }
        selected
            .iter()
            .map(|id| {
                mapped
                    .get(id)
                    .copied()
                    .map(|node| project_xpath_node(node, &metadata, xml, style))
                    .ok_or_else(|| XmlQueryError::Path("captured XML node is unavailable".into()))
            })
            .collect()
    }

    pub(crate) fn select_relative(
        &mut self,
        selected: &[XmlNodeId],
        suffix: &str,
    ) -> Result<Vec<XmlNodeId>, XmlMutationError> {
        if suffix.is_empty() {
            return Ok(selected.to_vec());
        }
        let path = format!(".{suffix}");
        let xpath = XPath::parse(&path).map_err(XmlMutationError::Path)?;
        let candidates = {
            let package = Package::new();
            let document = package.as_document();
            let mut ids = HashMap::new();
            let mut metadata = CdataNodes::default();
            let mapped = self.selection_dom(document, &mut ids, &mut metadata, selected);
            let mut coalesced = coalesce_xpath_text(document);
            coalesced.extend(coalesce_xpath_elements(
                selected
                    .iter()
                    .filter_map(|id| mapped.get(id).and_then(|node| node.element()))
                    .collect(),
            ));
            let order = self.selection_order(selected);
            let mut candidates = Vec::new();
            for id in selected {
                let context = mapped.get(id).copied().ok_or_else(|| {
                    XmlMutationError::Path("captured XML node is unavailable".into())
                })?;
                let mut ordered = xpath.select(&metadata, context)?;
                ordered.sort_by_key(|node| {
                    let owner = match node {
                        Node::Namespace(namespace) => ids.get(&Node::Element(namespace.parent)),
                        _ => ids.get(node),
                    };
                    owner
                        .and_then(|id| order.get(id))
                        .copied()
                        .unwrap_or(usize::MAX)
                });
                for node in ordered {
                    candidates.push(SelectedNode::capture(node, &ids)?);
                }
            }
            crate::xml_query::restore_xpath_text(coalesced);
            candidates
        };
        let mut result = self.resolve_selection(candidates)?;
        let mut seen = HashSet::new();
        result.retain(|id| seen.insert(*id));
        Ok(result)
    }

    pub(crate) fn validate_query(&self, path: &str) -> Result<(), XmlQueryError> {
        let package = Package::new();
        let document = package.as_document();
        let mut ids = HashMap::new();
        let mut metadata = CdataNodes::default();
        self.populate_dom(document, &mut ids, &mut metadata);
        validate_document_xpath(document, &metadata, path)
    }

    pub(crate) fn requires_live_state(&self) -> bool {
        self.namespace_mutated
            || !self.namespace_targets.is_empty()
            || *self.nodes.live.get_or_init(|| {
                self.nodes.values().any(|node| match node {
                    XmlNode::Text {
                        value,
                        cdata: None,
                        parent: Some(_),
                    } => crate::xml_document::is_xml_whitespace(value),
                    XmlNode::Element { children, .. } => children.windows(2).any(|pair| {
                        pair.iter().all(|id| {
                            matches!(self.nodes.get(id), Some(XmlNode::Text { cdata: None, .. }))
                        })
                    }),
                    _ => false,
                })
            })
    }

    pub fn serialize(&self) -> Result<String, XmlMutationError> {
        if self.nodes.valid.get().is_none() {
            self.validate_integrity()?;
        }
        if self.namespace_targets.is_empty()
            && !self.namespace_mutated
            && let Some(XmlNode::Root { children }) = self.nodes.get(&self.root)
        {
            let mut output = self.declaration.clone().unwrap_or_default();
            if children
                .iter()
                .all(|child| self.serialize_simple_node(*child, &mut output).is_some())
            {
                if self.nodes.valid.get().is_none() {
                    validate_document_allow_empty(&output)?;
                    self.nodes.valid.get_or_init(|| ());
                }
                return Ok(output);
            }
        }
        self.serialize_dom()
    }

    fn serialize_dom(&self) -> Result<String, XmlMutationError> {
        let package = Package::new();
        let document = package.as_document();
        let mut ids = HashMap::new();
        let mut metadata = CdataNodes::default();
        self.populate_dom(document, &mut ids, &mut metadata);
        prepare_serialization_bindings(document, &mut metadata);
        let body = outer_xml_with_cdata(Node::Root(document.root()), &metadata);
        let output = match self.declaration.as_ref() {
            Some(declaration) => {
                let mut output = String::with_capacity(declaration.len() + body.len());
                output.push_str(declaration);
                output.push_str(&body);
                output
            }
            None => body,
        };
        validate_document_allow_empty(&output)?;
        Ok(output)
    }

    pub fn set(
        &mut self,
        path: &str,
        value: &str,
        style: i64,
        set_all: bool,
    ) -> Result<i64, XmlMutationError> {
        let selected = self.select(path)?;
        self.set_selected(&selected, value, style, set_all)
    }

    pub(crate) fn set_selected(
        &mut self,
        selected: &[XmlNodeId],
        value: &str,
        style: i64,
        set_all: bool,
    ) -> Result<i64, XmlMutationError> {
        let count = selected.len() as i64;
        if count == 0 || (count != 1 && !set_all) {
            return Ok(count);
        }
        let scalar_attributes = style != 2
            && selected
                .iter()
                .all(|id| matches!(self.nodes.get(id), Some(XmlNode::Attribute(_))));
        let retains_validity = self.nodes.valid.get().is_some()
            && scalar_attributes
            && validate_document(&format!("<x a=\"{}\" />", escape_attribute(value))).is_ok();
        let live_state = scalar_attributes
            .then(|| self.nodes.live.get().copied())
            .flatten();
        if style != 2
            && selected.iter().all(|id| {
                if self.namespace_targets.contains_key(id) {
                    return false;
                }
                match self.nodes.get(id) {
                    Some(XmlNode::Attribute(attribute)) => attribute.value == value,
                    Some(XmlNode::Text {
                        value: current,
                        cdata,
                        ..
                    }) => {
                        current == value
                            && cdata
                                .as_ref()
                                .is_none_or(|cdata| cdata == &format!("<![CDATA[{value}]]>"))
                    }
                    Some(XmlNode::Comment { value: current, .. }) => current == value,
                    Some(XmlNode::ProcessingInstruction { value: current, .. }) => {
                        current.as_deref() == Some(value)
                    }
                    _ => false,
                }
            })
        {
            return Ok(count);
        }
        self.nodes.bytes = OnceLock::new();
        for id in selected {
            self.set_node(*id, value, style)?;
        }
        if retains_validity {
            self.nodes.valid = OnceLock::from(());
        }
        if let Some(live_state) = live_state {
            self.nodes.live = OnceLock::from(live_state);
        }
        if !scalar_attributes {
            self.validate_integrity()?;
        }
        Ok(count)
    }

    pub fn remove(
        &mut self,
        selected: &[XmlNodeId],
        attribute: bool,
        set_all: bool,
    ) -> Result<i64, XmlMutationError> {
        let count = selected.len() as i64;
        if count == 0 {
            return Ok(0);
        }
        self.nodes.bytes = OnceLock::new();
        if count == 1 {
            if !self.remove_node(selected[0], attribute) {
                if attribute
                    && (matches!(
                        self.nodes.get(&selected[0]),
                        Some(XmlNode::Attribute(XmlAttribute { parent: None, .. }))
                    ) || self
                        .namespace_targets
                        .get(&selected[0])
                        .is_some_and(|target| target.owner.is_none()))
                {
                    return Err(XmlMutationError::InvalidRemoveTarget);
                }
                return Ok(0);
            }
        } else if set_all {
            for id in selected {
                if !self.remove_node(*id, attribute)
                    && attribute
                    && (matches!(
                        self.nodes.get(id),
                        Some(XmlNode::Attribute(XmlAttribute { parent: None, .. }))
                    ) || self
                        .namespace_targets
                        .get(id)
                        .is_some_and(|target| target.owner.is_none()))
                {
                    return Err(XmlMutationError::InvalidRemoveTarget);
                }
            }
        }
        self.validate_integrity()?;
        Ok(count)
    }

    pub fn add_node(
        &mut self,
        selected: &[XmlNodeId],
        fragment: &str,
        method: i64,
        set_all: bool,
    ) -> Result<i64, XmlMutationError> {
        validate_document(fragment)?;
        let source = XmlArena::parse(fragment, false)?;
        let source_id = source
            .first_element()
            .ok_or_else(|| XmlMutationError::Parse("missing XML node root".into()))?;
        let count = selected.len() as i64;
        if count == 0 || (count != 1 && !set_all) {
            return Ok(count);
        }
        let method = normalize_method(method);
        let allow_root = self.allow_empty && !self.has_root_element();
        self.ensure_clone_admission(&source, source_id, selected, method, allow_root)?;
        let child = self.clone_from(&source, source_id)?;
        for id in selected {
            if !self.insert_node(*id, child, method, allow_root) && count == 1 {
                return if method == 0 {
                    Err(XmlMutationError::InvalidInsertTarget)
                } else {
                    Ok(0)
                };
            }
        }
        self.validate_integrity()?;
        Ok(count)
    }

    pub fn add_attribute(
        &mut self,
        selected: &[XmlNodeId],
        name: &str,
        value: &str,
        method: i64,
        set_all: bool,
    ) -> Result<i64, XmlMutationError> {
        let name = normalize_attribute_name(name)?;
        let count = selected.len() as i64;
        if count == 0 || (count != 1 && !set_all) {
            return Ok(count);
        }
        let method = normalize_method(method);
        let attribute = self.alloc(XmlNode::Attribute(XmlAttribute {
            name: XmlName {
                namespace: None,
                local: name.clone(),
                prefix: None,
            },
            value: value.into(),
            parent: None,
        }))?;
        for id in selected {
            if self
                .insert_attribute(*id, attribute, &name, method)?
                .is_none()
                && count == 1
            {
                return if method == 0 {
                    Err(XmlMutationError::InvalidInsertTarget)
                } else {
                    Ok(0)
                };
            }
        }
        self.validate_integrity()?;
        Ok(count)
    }

    pub fn replace(
        &mut self,
        selected: &[XmlNodeId],
        xml: &str,
        set_all: bool,
    ) -> Result<i64, XmlMutationError> {
        validate_document(xml)?;
        let source_arena = XmlArena::parse(xml, false)?;
        let source_id = source_arena
            .first_element()
            .ok_or_else(|| XmlMutationError::Parse("missing replacement XML root".into()))?;
        let count = selected.len() as i64;
        if count == 0 || (count != 1 && !set_all) {
            return Ok(count);
        }
        self.ensure_clone_admission(&source_arena, source_id, selected, 1, false)?;
        let replacement = self.clone_from(&source_arena, source_id)?;
        for id in selected {
            if !self.replace_node(*id, replacement) && count == 1 {
                return Ok(0);
            }
        }
        self.validate_integrity()?;
        Ok(count)
    }

    pub fn validate_integrity(&self) -> Result<(), XmlMutationError> {
        let Some(XmlNode::Root { children }) = self.nodes.get(&self.root) else {
            return Err(XmlMutationError::Parse("XML arena has no root".into()));
        };
        if self.root.0 == 0
            || self.next_id == 0
            || self
                .nodes
                .keys()
                .any(|id| id.0 == 0 || id.0 >= self.next_id)
            || self
                .nodes
                .len()
                .saturating_add(self.namespace_targets.len())
                > MAX_ARENA_NODES
            || self
                .nodes
                .values()
                .filter(|node| matches!(node, XmlNode::Root { .. }))
                .count()
                != 1
        {
            return Err(XmlMutationError::Parse(
                "XML arena node identity or budget is invalid".into(),
            ));
        }
        if children.iter().any(|id| {
            !matches!(self.nodes.get(id), Some(XmlNode::Element { parent: Some(parent), .. } | XmlNode::Comment { parent: Some(parent), .. } | XmlNode::ProcessingInstruction { parent: Some(parent), .. }) if *parent == self.root)
        }) {
            return Err(XmlMutationError::Parse(
                "XML arena root edge is invalid".into(),
            ));
        }
        let mut seen = HashSet::new();
        seen.insert(self.root);
        for id in children {
            self.validate_subtree(*id, Some(self.root), &mut seen, 1)?;
        }
        for (id, node) in &self.nodes {
            if *id != self.root && node_parent(node).is_none() {
                self.validate_subtree(*id, None, &mut seen, 1)?;
            }
        }
        if seen.len() != self.nodes.len() {
            return Err(XmlMutationError::Parse(
                "XML arena contains an unreachable node".into(),
            ));
        }
        let mut declarations = HashSet::new();
        let mut implicit_xml = false;
        for (id, target) in self.namespace_targets.iter() {
            if id.0 == 0
                || id.0 >= self.next_id
                || self.nodes.contains_key(id)
                || !valid_namespace_prefix(&target.prefix)
                || (target.implicit && (target.owner.is_some() || target.prefix != "xml"))
            {
                return Err(XmlMutationError::Parse(
                    "XML namespace identity is invalid".into(),
                ));
            }
            if target.implicit && std::mem::replace(&mut implicit_xml, true) {
                return Err(XmlMutationError::Parse(
                    "duplicate implicit XML namespace".into(),
                ));
            }
            if let Some(owner) = target.owner
                && (target.implicit
                    || self.local_namespace(owner, &target.prefix) != Some(target.value.as_str())
                    || !declarations.insert((owner, target.prefix.as_str())))
            {
                return Err(XmlMutationError::Parse(
                    "XML namespace owner is invalid".into(),
                ));
            }
        }
        Ok(())
    }

    pub fn estimated_serialized_bytes(&self) -> usize {
        *self.nodes.bytes.get_or_init(|| self.estimate_graph_bytes())
    }

    pub fn contains_node(&self, id: XmlNodeId) -> bool {
        self.nodes.contains_key(&id) || self.namespace_targets.contains_key(&id)
    }

    pub(crate) fn is_namespace_target(&self, id: XmlNodeId) -> bool {
        self.namespace_targets.contains_key(&id)
    }

    pub(crate) fn namespace_target_count(&self) -> usize {
        self.namespace_targets.len()
    }

    fn namespace_target(
        &mut self,
        context: XmlNodeId,
        prefix: &str,
        value: &str,
        ids: &mut HashMap<(Option<XmlNodeId>, String, bool), XmlNodeId>,
    ) -> Result<XmlNodeId, XmlMutationError> {
        let mut current = Some(context);
        let mut owner = None;
        while let Some(id) = current {
            let Some(node) = self.nodes.get(&id) else {
                return Err(XmlMutationError::Path(
                    "XPath namespace owner is unavailable".into(),
                ));
            };
            if let XmlNode::Element {
                default_namespace,
                namespaces,
                ..
            } = node
            {
                let declaration = if prefix.is_empty() {
                    default_namespace.as_deref()
                } else {
                    namespaces
                        .iter()
                        .find(|(name, _)| name == prefix)
                        .map(|(_, uri)| uri.as_str())
                };
                if let Some(declaration) = declaration {
                    if declaration == value {
                        owner = Some(id);
                    }
                    break;
                }
            }
            current = node_parent(node);
        }
        let implicit = owner.is_none() && prefix == "xml";
        if owner.is_none() && !implicit {
            return Err(XmlMutationError::Path(
                "XPath namespace declaration is unavailable".into(),
            ));
        }
        let key = (owner, prefix.to_owned(), implicit);
        if let Some(id) = ids.get(&key) {
            return Ok(*id);
        }
        let id = self.alloc_id()?;
        self.nodes.namespace_pending = None;
        self.nodes.bytes = OnceLock::new();
        Arc::make_mut(&mut self.namespace_targets).insert(
            id,
            XmlNamespaceTarget {
                owner,
                prefix: prefix.into(),
                value: value.into(),
                implicit,
            },
        );
        ids.insert(key, id);
        Ok(id)
    }

    fn local_namespace(&self, owner: XmlNodeId, prefix: &str) -> Option<&str> {
        let XmlNode::Element {
            default_namespace,
            namespaces,
            ..
        } = self.nodes.get(&owner)?
        else {
            return None;
        };
        if prefix.is_empty() {
            default_namespace.as_deref()
        } else {
            namespaces
                .iter()
                .find(|(name, _)| name == prefix)
                .map(|(_, uri)| uri.as_str())
        }
    }

    pub fn needs_pruning(&self) -> bool {
        self.nodes.detached_pending != Some(false) || self.nodes.namespace_pending != Some(false)
    }

    pub fn prune_unreferenced_detached<I>(&mut self, pinned: I)
    where
        I: IntoIterator,
        I::Item: Borrow<XmlNodeId>,
    {
        if !self.needs_pruning() {
            return;
        }
        let pinned = pinned
            .into_iter()
            .map(|id| *id.borrow())
            .collect::<HashSet<_>>();
        let detached = if self.nodes.detached_pending == Some(false) {
            Vec::new()
        } else {
            self.nodes
                .iter()
                .filter(|(id, node)| **id != self.root && node_parent(node).is_none())
                .map(|(id, _)| *id)
                .collect::<Vec<_>>()
        };
        let pinned_owners = if detached.is_empty() {
            HashSet::new()
        } else {
            self.namespace_targets
                .iter()
                .filter(|(id, _)| pinned.contains(id))
                .filter_map(|(_, target)| target.owner)
                .collect()
        };
        let mut remove = HashSet::new();
        let mut retained_detached = false;
        for id in detached {
            let mut subtree = Vec::new();
            self.collect_subtree(id, &mut subtree);
            if subtree
                .iter()
                .all(|candidate| !pinned.contains(candidate) && !pinned_owners.contains(candidate))
            {
                remove.extend(subtree);
            } else {
                retained_detached = true;
            }
        }
        let mut retained_pinned_namespace = false;
        if self.nodes.namespace_pending != Some(false) || !remove.is_empty() {
            self.nodes.bytes = OnceLock::new();
            Arc::make_mut(&mut self.namespace_targets).retain(|id, target| {
                let persistent = target.owner.is_some_and(|owner| !remove.contains(&owner))
                    || (target.implicit && target.value != XML_NAMESPACE);
                if !persistent && pinned.contains(id) {
                    retained_pinned_namespace = true;
                    true
                } else {
                    persistent
                }
            });
        }
        for id in remove {
            self.nodes.remove(&id);
        }
        self.nodes.detached_pending = Some(retained_detached);
        self.nodes.namespace_pending = Some(retained_pinned_namespace);
    }

    fn alloc_id(&mut self) -> Result<XmlNodeId, XmlMutationError> {
        if self
            .nodes
            .len()
            .saturating_add(self.namespace_targets.len())
            >= MAX_ARENA_NODES
        {
            return Err(XmlMutationError::Parse(
                "XML arena node count exceeds its budget".into(),
            ));
        }
        let last = self.nodes.keys().next_back().map_or(0, |id| id.0).max(
            self.namespace_targets
                .keys()
                .next_back()
                .map_or(0, |id| id.0),
        );
        let Some(floor) = last.checked_add(1) else {
            return Err(XmlMutationError::Parse(
                "XML arena node ID space exhausted".into(),
            ));
        };
        self.next_id = self.next_id.max(floor);
        if self.next_id == 0 {
            return Err(XmlMutationError::Parse(
                "XML arena node ID space exhausted".into(),
            ));
        }
        let id = XmlNodeId(self.next_id);
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| XmlMutationError::Parse("XML arena node ID space exhausted".into()))?;
        Ok(id)
    }

    fn alloc(&mut self, node: XmlNode) -> Result<XmlNodeId, XmlMutationError> {
        let id = self.alloc_id()?;
        self.nodes.insert(id, node);
        Ok(id)
    }

    fn estimate_graph_bytes(&self) -> usize {
        let mut total: usize = 0;
        let mut add = |bytes: usize| {
            total = total.saturating_add(bytes);
        };
        add(self.declaration.as_deref().map_or(0, str::len));
        // Preserve the owned-map accounting used by existing snapshots.
        add(
            size_of::<XmlArenaBudgetLayout>() + size_of::<BTreeMap<XmlNodeId, XmlNode>>()
                - size_of::<Arc<BTreeMap<XmlNodeId, Arc<XmlNode>>>>()
                - size_of::<Arc<BTreeMap<XmlNodeId, XmlNamespaceTarget>>>(),
        );
        if !self.namespace_targets.is_empty() {
            add(size_of::<BTreeMap<XmlNodeId, XmlNamespaceTarget>>());
            for (id, target) in self.namespace_targets.iter() {
                add(size_of::<XmlNodeId>() * 2 + size_of::<XmlNamespaceTarget>());
                add(id
                    .0
                    .checked_ilog10()
                    .map_or(1, |digits| digits as usize + 1));
                add(target.prefix.len().saturating_add(target.value.len()));
            }
        }
        for chunk in self.nodes.chunks.values() {
            let bytes = chunk.bytes.get_or_init(|| {
                let mut total: usize = 0;
                let mut add = |bytes: usize| {
                    total = total.saturating_add(bytes);
                };
                for (id, node) in chunk.nodes.iter().map(xml_node_entry) {
                    add(size_of::<XmlNodeId>() * 2);
                    add(id
                        .0
                        .checked_ilog10()
                        .map_or(1, |digits| digits as usize + 1));
                    add(size_of::<XmlNode>());
                    match node {
                        XmlNode::Root { children } => {
                            add(children.len().saturating_mul(size_of::<XmlNodeId>()))
                        }
                        XmlNode::Element {
                            name,
                            default_namespace,
                            namespaces,
                            attributes,
                            children,
                            ..
                        } => {
                            add_name_bytes(&mut add, name);
                            add(default_namespace.as_deref().map_or(0, str::len));
                            add(namespaces.iter().fold(0, |total, (prefix, uri)| {
                                total.saturating_add(prefix.len()).saturating_add(uri.len())
                            }));
                            add(attributes
                                .len()
                                .saturating_add(children.len())
                                .saturating_mul(size_of::<XmlNodeId>()));
                        }
                        XmlNode::Attribute(attribute) => {
                            add_name_bytes(&mut add, &attribute.name);
                            add(attribute.value.len());
                            add(size_of::<XmlNodeId>());
                        }
                        XmlNode::Text { value, cdata, .. } => {
                            add(value.len());
                            add(cdata.as_deref().map_or(0, str::len));
                            add(size_of::<XmlNodeId>());
                        }
                        XmlNode::Comment { value, .. } => {
                            add(value.len());
                            add(size_of::<XmlNodeId>());
                        }
                        XmlNode::ProcessingInstruction { target, value, .. } => {
                            add(target.len());
                            add(value.as_deref().map_or(0, str::len));
                            add(size_of::<XmlNodeId>());
                        }
                    }
                }
                total
            });
            add(*bytes);
        }
        total
    }

    fn root_children_mut(&mut self) -> &mut Vec<XmlNodeId> {
        match self.nodes.get_mut(&self.root) {
            Some(XmlNode::Root { children }) => children,
            _ => unreachable!(),
        }
    }

    fn import_element<'d>(
        &mut self,
        source: dom::Element<'d>,
        parent: XmlNodeId,
        metadata: &CdataNodes<'d>,
    ) -> Result<XmlNodeId, XmlMutationError> {
        let id = self.alloc_import_element(source, parent, metadata)?;
        let mut stack = vec![XmlImportFrame {
            id,
            children: source.children(),
            next_child: 0,
            imported_children: Vec::new(),
        }];
        loop {
            let Some((parent_id, child)) = stack.last_mut().and_then(|frame| {
                let child = frame.children.get(frame.next_child).copied()?;
                frame.next_child += 1;
                Some((frame.id, child))
            }) else {
                let frame = stack.pop().expect("import frame");
                if let Some(XmlNode::Element { children, .. }) = self.nodes.get_mut(&frame.id) {
                    *children = frame.imported_children;
                }
                if let Some(parent) = stack.last_mut() {
                    parent.imported_children.push(frame.id);
                    continue;
                }
                return Ok(frame.id);
            };
            match child {
                dom::ChildOfElement::Element(element) => {
                    let id = self.alloc_import_element(element, parent_id, metadata)?;
                    stack.push(XmlImportFrame {
                        id,
                        children: element.children(),
                        next_child: 0,
                        imported_children: Vec::new(),
                    });
                }
                dom::ChildOfElement::Text(text) => {
                    let id = self.alloc(XmlNode::Text {
                        value: text.text().into(),
                        cdata: metadata.cdata.get(&text).cloned(),
                        parent: Some(parent_id),
                    })?;
                    stack
                        .last_mut()
                        .expect("import frame")
                        .imported_children
                        .push(id);
                }
                dom::ChildOfElement::Comment(comment) => {
                    let id = self.alloc(XmlNode::Comment {
                        value: comment.text().into(),
                        parent: Some(parent_id),
                    })?;
                    stack
                        .last_mut()
                        .expect("import frame")
                        .imported_children
                        .push(id);
                }
                dom::ChildOfElement::ProcessingInstruction(instruction) => {
                    let id = self.alloc(XmlNode::ProcessingInstruction {
                        target: instruction.target().into(),
                        value: instruction.value().map(str::to_owned),
                        parent: Some(parent_id),
                    })?;
                    stack
                        .last_mut()
                        .expect("import frame")
                        .imported_children
                        .push(id);
                }
            }
        }
    }

    fn alloc_import_element<'d>(
        &mut self,
        source: dom::Element<'d>,
        parent: XmlNodeId,
        metadata: &CdataNodes<'d>,
    ) -> Result<XmlNodeId, XmlMutationError> {
        let name = name_from_qname(source.name(), source.preferred_prefix());
        let namespaces = metadata
            .namespace_declarations
            .get(&source)
            .cloned()
            .unwrap_or_default();
        let id = self.alloc(XmlNode::Element {
            name,
            default_namespace: local_default_namespace_declaration(source)
                .or_else(|| source.default_namespace_uri().map(str::to_owned)),
            namespaces,
            attributes: Vec::new(),
            children: Vec::new(),
            parent: Some(parent),
            expanded: metadata.expanded.contains(&source),
        })?;
        let attributes = ordered_attributes(
            source,
            metadata.attribute_orders.get(&source).map(Vec::as_slice),
        )
        .into_iter()
        .map(|attribute| {
            self.alloc(XmlNode::Attribute(XmlAttribute {
                name: name_from_qname(attribute.name(), attribute.preferred_prefix()),
                value: attribute.value().into(),
                parent: Some(id),
            }))
        })
        .collect::<Result<Vec<_>, _>>()?;
        if let Some(XmlNode::Element {
            attributes: target_attributes,
            ..
        }) = self.nodes.get_mut(&id)
        {
            *target_attributes = attributes;
        }
        Ok(id)
    }

    fn populate_dom<'d>(
        &self,
        document: dom::Document<'d>,
        ids: &mut HashMap<Node<'d>, XmlNodeId>,
        metadata: &mut CdataNodes<'d>,
    ) {
        metadata.implicit_xml_override = self
            .namespace_targets
            .values()
            .find(|target| target.implicit && target.value != XML_NAMESPACE)
            .map(|target| target.value.clone());
        let root = document.root();
        ids.insert(Node::Root(root), self.root);
        if let Some(XmlNode::Root { children }) = self.nodes.get(&self.root) {
            let mut dom_children = Vec::new();
            for id in children {
                if let Some(child) = self.dom_root_child(*id, document, ids, metadata) {
                    dom_children.push(child);
                }
            }
            root.replace_children(dom_children);
        }
    }

    fn selection_dom<'d>(
        &'d self,
        document: dom::Document<'d>,
        ids: &mut HashMap<Node<'d>, XmlNodeId>,
        metadata: &mut CdataNodes<'d>,
        selected: &[XmlNodeId],
    ) -> HashMap<XmlNodeId, Node<'d>> {
        self.populate_dom(document, ids, metadata);
        let mut present = ids.values().copied().collect::<HashSet<_>>();
        for id in selected {
            if present.contains(id) || self.namespace_targets.contains_key(id) {
                continue;
            }
            let mut root = *id;
            while let Some(parent) = self.nodes.get(&root).and_then(node_parent) {
                if present.contains(&parent) {
                    break;
                }
                root = parent;
            }
            match self.nodes.get(&root) {
                Some(XmlNode::Attribute(attribute)) => {
                    let owner = document.create_element("brera-detached");
                    if let (Some(prefix), Some(uri)) =
                        (&attribute.name.prefix, &attribute.name.namespace)
                    {
                        owner.register_prefix(prefix, uri);
                    }
                    let node = owner.set_attribute_value(
                        QName::with_namespace_uri(
                            attribute.name.namespace.as_deref(),
                            &attribute.name.local,
                        ),
                        &attribute.value,
                    );
                    node.set_preferred_prefix(attribute.name.prefix.as_deref());
                    ids.insert(Node::Attribute(node), root);
                }
                Some(
                    XmlNode::Element { .. }
                    | XmlNode::Text { .. }
                    | XmlNode::Comment { .. }
                    | XmlNode::ProcessingInstruction { .. },
                ) => {
                    self.dom_element_child(root, document, ids, metadata);
                }
                _ => {}
            }
            let mut pending = vec![root];
            while let Some(id) = pending.pop() {
                if !present.insert(id) {
                    continue;
                }
                if let Some(XmlNode::Element {
                    attributes,
                    children,
                    ..
                }) = self.nodes.get(&id)
                {
                    pending.extend(attributes.iter().chain(children).copied());
                }
            }
        }
        let mut mapped = ids
            .iter()
            .map(|(node, id)| (*id, *node))
            .collect::<HashMap<_, _>>();
        for id in selected {
            if let Some(target) = self.namespace_targets.get(id) {
                let owner = target
                    .owner
                    .and_then(|owner| mapped.get(&owner).copied())
                    .and_then(Node::element)
                    .unwrap_or_else(|| document.create_element("brera-detached"));
                mapped.insert(
                    *id,
                    Node::Namespace(Namespace {
                        parent: owner,
                        prefix: &target.prefix,
                        uri: &target.value,
                    }),
                );
            }
        }
        mapped
    }

    fn selection_order(&self, selected: &[XmlNodeId]) -> HashMap<XmlNodeId, usize> {
        let mut order = HashMap::new();
        let mut roots = vec![self.root];
        roots.extend_from_slice(selected);
        for root in roots {
            let mut stack = vec![root];
            while let Some(id) = stack.pop() {
                if order.contains_key(&id) {
                    continue;
                }
                order.insert(id, order.len());
                match self.nodes.get(&id) {
                    Some(XmlNode::Root { children }) => {
                        stack.extend(children.iter().rev().copied())
                    }
                    Some(XmlNode::Element {
                        attributes,
                        children,
                        ..
                    }) => {
                        stack.extend(children.iter().rev().copied());
                        stack.extend(attributes.iter().rev().copied());
                    }
                    _ => {}
                }
            }
        }
        order
    }

    fn dom_root_child<'d>(
        &self,
        id: XmlNodeId,
        document: dom::Document<'d>,
        ids: &mut HashMap<Node<'d>, XmlNodeId>,
        metadata: &mut CdataNodes<'d>,
    ) -> Option<dom::ChildOfRoot<'d>> {
        match self.nodes.get(&id)? {
            XmlNode::Element { .. } => Some(self.dom_element(id, document, ids, metadata).into()),
            XmlNode::Comment { value, .. } => {
                let node = document.create_comment(value);
                ids.insert(Node::Comment(node), id);
                Some(node.into())
            }
            XmlNode::ProcessingInstruction { target, value, .. } => {
                let node = document.create_processing_instruction(target, value.as_deref());
                ids.insert(Node::ProcessingInstruction(node), id);
                Some(node.into())
            }
            _ => None,
        }
    }

    fn dom_element<'d>(
        &self,
        id: XmlNodeId,
        document: dom::Document<'d>,
        ids: &mut HashMap<Node<'d>, XmlNodeId>,
        metadata: &mut CdataNodes<'d>,
    ) -> dom::Element<'d> {
        let XmlNode::Element {
            name,
            default_namespace,
            namespaces,
            attributes,
            children,
            expanded,
            ..
        } = self.nodes.get(&id).expect("valid XML element")
        else {
            unreachable!();
        };
        let element = document.create_element(QName::with_namespace_uri(
            name.namespace.as_deref(),
            &name.local,
        ));
        element.set_preferred_prefix(name.prefix.as_deref());
        element.set_default_namespace_uri(default_namespace.as_deref());
        for (prefix, uri) in namespaces {
            if !prefix.is_empty() {
                element.register_prefix(prefix, uri);
            }
        }
        if !namespaces.is_empty() {
            metadata
                .namespace_declarations
                .insert(element, namespaces.clone());
        }
        ids.insert(Node::Element(element), id);
        for attribute_id in attributes {
            let XmlNode::Attribute(attribute) =
                self.nodes.get(attribute_id).expect("valid XML attribute")
            else {
                continue;
            };
            let node = element.set_attribute_value(
                QName::with_namespace_uri(
                    attribute.name.namespace.as_deref(),
                    &attribute.name.local,
                ),
                &attribute.value,
            );
            node.set_preferred_prefix(attribute.name.prefix.as_deref());
            ids.insert(Node::Attribute(node), *attribute_id);
        }
        if !attributes.is_empty() {
            metadata.attribute_orders.insert(
                element,
                attributes
                    .iter()
                    .filter_map(|id| match self.nodes.get(id) {
                        Some(XmlNode::Attribute(attribute)) => Some(prefixed_name(&attribute.name)),
                        _ => None,
                    })
                    .collect(),
            );
        }
        let mut dom_children = Vec::new();
        for child_id in children {
            if let Some(child) = self.dom_element_child(*child_id, document, ids, metadata) {
                dom_children.push(child);
            }
        }
        element.replace_children(dom_children);
        if *expanded {
            metadata.expanded.insert(element);
        }
        element
    }

    fn dom_element_child<'d>(
        &self,
        id: XmlNodeId,
        document: dom::Document<'d>,
        ids: &mut HashMap<Node<'d>, XmlNodeId>,
        metadata: &mut CdataNodes<'d>,
    ) -> Option<dom::ChildOfElement<'d>> {
        match self.nodes.get(&id)? {
            XmlNode::Element { .. } => Some(self.dom_element(id, document, ids, metadata).into()),
            XmlNode::Text { value, cdata, .. } => {
                let node = document.create_text(value);
                if let Some(cdata) = cdata {
                    metadata.cdata.insert(node, cdata.clone());
                }
                ids.insert(Node::Text(node), id);
                Some(node.into())
            }
            XmlNode::Comment { value, .. } => {
                let node = document.create_comment(value);
                ids.insert(Node::Comment(node), id);
                Some(node.into())
            }
            XmlNode::ProcessingInstruction { target, value, .. } => {
                let node = document.create_processing_instruction(target, value.as_deref());
                ids.insert(Node::ProcessingInstruction(node), id);
                Some(node.into())
            }
            _ => None,
        }
    }

    fn first_element(&self) -> Option<XmlNodeId> {
        let children = match self.nodes.get(&self.root) {
            Some(XmlNode::Root { children }) => children,
            _ => return None,
        };
        children.iter().find_map(|id| match self.nodes.get(id) {
            Some(XmlNode::Element { .. }) => Some(*id),
            _ => None,
        })
    }

    fn has_root_element(&self) -> bool {
        self.first_element().is_some()
    }

    fn ensure_clone_admission(
        &self,
        source: &XmlArena,
        source_id: XmlNodeId,
        selected: &[XmlNodeId],
        method: i64,
        allow_root: bool,
    ) -> Result<(), XmlMutationError> {
        let (source_nodes, source_depth) = source.subtree_stats(source_id)?;
        if self
            .nodes
            .len()
            .saturating_add(self.namespace_targets.len())
            .saturating_add(source_nodes)
            > MAX_ARENA_NODES
        {
            return Err(XmlMutationError::Parse(
                "XML arena node count exceeds its budget".into(),
            ));
        }
        for target in selected {
            let parent = if method == 0 {
                if matches!(self.nodes.get(target), Some(XmlNode::Element { .. }))
                    || (allow_root && *target == self.root)
                {
                    Some(*target)
                } else {
                    None
                }
            } else {
                self.nodes
                    .get(target)
                    .and_then(node_parent)
                    .filter(|parent| self.child_index(*parent, *target).is_some())
            };
            let Some(parent) = parent else {
                continue;
            };
            if self.node_depth(parent)?.saturating_add(source_depth) > MAX_ARENA_DEPTH {
                return Err(XmlMutationError::Parse(
                    "XML arena nesting exceeds its budget".into(),
                ));
            }
        }
        Ok(())
    }

    fn clone_from(
        &mut self,
        source: &XmlArena,
        source_id: XmlNodeId,
    ) -> Result<XmlNodeId, XmlMutationError> {
        if !matches!(source.nodes.get(&source_id), Some(XmlNode::Element { .. })) {
            return Err(XmlMutationError::Parse(
                "XML source root must be an element".into(),
            ));
        }
        self.clone_subtree_iterative(source, source_id, None, false)
    }

    fn clone_any_from(
        &mut self,
        source: &XmlArena,
        source_id: XmlNodeId,
        parent: Option<XmlNodeId>,
    ) -> Result<XmlNodeId, XmlMutationError> {
        self.clone_subtree_iterative(source, source_id, parent, false)
    }

    fn clone_subtree_iterative(
        &mut self,
        source: &XmlArena,
        source_id: XmlNodeId,
        parent: Option<XmlNodeId>,
        attribute: bool,
    ) -> Result<XmlNodeId, XmlMutationError> {
        let (subtree_nodes, subtree_depth) = source.subtree_stats(source_id)?;
        if self
            .nodes
            .len()
            .saturating_add(self.namespace_targets.len())
            .saturating_add(subtree_nodes)
            > MAX_ARENA_NODES
        {
            return Err(XmlMutationError::Parse(
                "XML arena node count exceeds its budget".into(),
            ));
        }
        if let Some(parent) = parent {
            let parent_depth = self.node_depth(parent)?;
            if parent_depth.saturating_add(subtree_depth) > MAX_ARENA_DEPTH {
                return Err(XmlMutationError::Parse(
                    "XML arena nesting exceeds its budget".into(),
                ));
            }
        }
        let mut tasks = vec![XmlCloneTask {
            source_id,
            parent,
            attribute,
        }];
        let mut first = None;
        while let Some(task) = tasks.pop() {
            let node = source
                .nodes
                .get(&task.source_id)
                .ok_or_else(|| XmlMutationError::Parse("missing XML source node".into()))?;
            let id = match node {
                XmlNode::Element {
                    name,
                    default_namespace,
                    namespaces,
                    expanded,
                    ..
                } => self.alloc(XmlNode::Element {
                    name: name.clone(),
                    default_namespace: default_namespace.clone(),
                    namespaces: namespaces.clone(),
                    attributes: Vec::new(),
                    children: Vec::new(),
                    parent: task.parent,
                    expanded: *expanded,
                })?,
                XmlNode::Text { value, cdata, .. } => self.alloc(XmlNode::Text {
                    value: value.clone(),
                    cdata: cdata.clone(),
                    parent: task.parent,
                })?,
                XmlNode::Comment { value, .. } => self.alloc(XmlNode::Comment {
                    value: value.clone(),
                    parent: task.parent,
                })?,
                XmlNode::ProcessingInstruction { target, value, .. } => {
                    self.alloc(XmlNode::ProcessingInstruction {
                        target: target.clone(),
                        value: value.clone(),
                        parent: task.parent,
                    })?
                }
                XmlNode::Attribute(attribute) => self.alloc(XmlNode::Attribute(XmlAttribute {
                    name: attribute.name.clone(),
                    value: attribute.value.clone(),
                    parent: task.parent,
                }))?,
                XmlNode::Root { .. } => {
                    return Err(XmlMutationError::Parse(
                        "cannot clone XML document root".into(),
                    ));
                }
            };
            first.get_or_insert(id);
            if let Some(parent) = task.parent {
                self.attach_cloned_node(parent, id, task.attribute)?;
            }
            if let XmlNode::Element {
                attributes,
                children,
                ..
            } = node
            {
                for child in children.iter().rev() {
                    tasks.push(XmlCloneTask {
                        source_id: *child,
                        parent: Some(id),
                        attribute: false,
                    });
                }
                for attribute in attributes.iter().rev() {
                    tasks.push(XmlCloneTask {
                        source_id: *attribute,
                        parent: Some(id),
                        attribute: true,
                    });
                }
            }
        }
        first.ok_or_else(|| XmlMutationError::Parse("missing XML source node".into()))
    }

    fn attach_cloned_node(
        &mut self,
        parent: XmlNodeId,
        child: XmlNodeId,
        attribute: bool,
    ) -> Result<(), XmlMutationError> {
        match self.nodes.get_mut(&parent) {
            Some(XmlNode::Element { attributes, .. }) if attribute => attributes.push(child),
            Some(XmlNode::Root { children } | XmlNode::Element { children, .. }) if !attribute => {
                children.push(child)
            }
            _ => {
                return Err(XmlMutationError::Parse(
                    "XML source parent node is invalid".into(),
                ));
            }
        }
        Ok(())
    }

    fn subtree_stats(&self, source_id: XmlNodeId) -> Result<(usize, usize), XmlMutationError> {
        let mut stack = vec![(source_id, 1_usize)];
        let mut nodes = 0_usize;
        let mut max_depth = 0_usize;
        while let Some((id, depth)) = stack.pop() {
            let node = self
                .nodes
                .get(&id)
                .ok_or_else(|| XmlMutationError::Parse("missing XML source node".into()))?;
            nodes = nodes.saturating_add(1);
            max_depth = max_depth.max(depth);
            if depth > MAX_ARENA_DEPTH || nodes > MAX_ARENA_NODES {
                return Err(XmlMutationError::Parse(
                    "XML arena subtree exceeds its budget".into(),
                ));
            }
            if let XmlNode::Element {
                attributes,
                children,
                ..
            } = node
            {
                for child in attributes.iter().chain(children).rev() {
                    stack.push((*child, depth.saturating_add(1)));
                }
            }
        }
        Ok((nodes, max_depth))
    }

    fn node_depth(&self, id: XmlNodeId) -> Result<usize, XmlMutationError> {
        let mut current = Some(id);
        let mut depth = 0_usize;
        while let Some(id) = current {
            if id == self.root {
                return Ok(depth);
            }
            let node = self.nodes.get(&id).ok_or_else(|| {
                XmlMutationError::Parse("XML arena contains a missing node".into())
            })?;
            depth = depth.saturating_add(1);
            if depth > MAX_ARENA_DEPTH {
                return Err(XmlMutationError::Parse(
                    "XML arena nesting exceeds its budget".into(),
                ));
            }
            current = node_parent(node);
            if current.is_none() {
                return Ok(depth);
            }
        }
        Err(XmlMutationError::Parse(
            "XML arena parent link is inconsistent".into(),
        ))
    }
    fn set_node(&mut self, id: XmlNodeId, value: &str, style: i64) -> Result<(), XmlMutationError> {
        match style {
            1 => self.set_inner_text(id, value),
            2 => self.set_inner_xml(id, value),
            _ => self.set_value(id, value),
        }
    }

    fn set_value(&mut self, id: XmlNodeId, value: &str) -> Result<(), XmlMutationError> {
        if let Some(target) = self.namespace_targets.get(&id).cloned() {
            self.nodes.bytes = OnceLock::new();
            if target.implicit {
                self.namespace_mutated |= target.value != value;
                self.nodes.namespace_pending = None;
                if let Some(target) = Arc::make_mut(&mut self.namespace_targets).get_mut(&id) {
                    target.value = value.into();
                }
                return Ok(());
            }
            if (target.prefix == "xml" && value != XML_NAMESPACE)
                || (!target.prefix.is_empty() && value.is_empty())
                || (target.prefix != "xml" && value == XML_NAMESPACE)
                || value == XMLNS_NAMESPACE
            {
                return Err(XmlMutationError::UnsupportedSerialization(
                    "invalid namespace binding",
                ));
            }
            if let Some(owner) = target.owner {
                let Some(XmlNode::Element {
                    default_namespace,
                    namespaces,
                    ..
                }) = self.nodes.get_mut(&owner)
                else {
                    return Err(XmlMutationError::InvalidValueTarget);
                };
                if target.prefix.is_empty() {
                    *default_namespace = Some(value.into());
                    if !namespaces.iter().any(|(prefix, _)| prefix.is_empty()) {
                        namespaces.push((String::new(), String::new()));
                    }
                } else {
                    let Some((_, uri)) = namespaces
                        .iter_mut()
                        .find(|(prefix, _)| prefix == &target.prefix)
                    else {
                        return Err(XmlMutationError::InvalidValueTarget);
                    };
                    *uri = value.into();
                }
                self.namespace_mutated |= target.value != value;
            }
            if let Some(target) = Arc::make_mut(&mut self.namespace_targets).get_mut(&id) {
                target.value = value.into();
            }
            return Ok(());
        }
        match self.nodes.get_mut(&id) {
            Some(XmlNode::Attribute(XmlAttribute { value: target, .. })) => {
                *target = value.into();
                Ok(())
            }
            Some(XmlNode::Text {
                value: target,
                cdata,
                ..
            }) => {
                if cdata.is_some() {
                    if value.contains("]]>") {
                        return Err(XmlMutationError::UnsupportedSerialization(
                            "CDATA values cannot contain ]]>",
                        ));
                    }
                    *cdata = Some(format!("<![CDATA[{value}]]>"));
                }
                *target = value.into();
                Ok(())
            }
            Some(XmlNode::Comment { value: target, .. }) => {
                *target = value.into();
                Ok(())
            }
            Some(XmlNode::ProcessingInstruction { value: target, .. }) => {
                if value.contains("?>") {
                    return Err(XmlMutationError::UnsupportedSerialization(
                        "processing instruction values cannot contain ?>",
                    ));
                }
                *target = Some(value.into());
                Ok(())
            }
            _ => Err(XmlMutationError::InvalidValueTarget),
        }
    }

    fn set_inner_text(&mut self, id: XmlNodeId, value: &str) -> Result<(), XmlMutationError> {
        if !matches!(self.nodes.get(&id), Some(XmlNode::Element { .. })) {
            return self.set_value(id, value);
        }
        self.clear_children(id);
        let text = self.alloc(XmlNode::Text {
            value: value.into(),
            cdata: None,
            parent: Some(id),
        })?;
        if let Some(XmlNode::Element {
            children, expanded, ..
        }) = self.nodes.get_mut(&id)
        {
            children.push(text);
            *expanded = true;
        }
        Ok(())
    }

    fn set_inner_xml(&mut self, id: XmlNodeId, value: &str) -> Result<(), XmlMutationError> {
        if matches!(self.nodes.get(&id), Some(XmlNode::Attribute(_)))
            || self.namespace_targets.contains_key(&id)
        {
            let escaped = value
                .replace('"', "&quot;")
                .replace('\t', "&#x9;")
                .replace('\r', "&#xD;")
                .replace('\n', "&#xA;");
            let source = XmlArena::parse(&format!("<brera-fragment a=\"{escaped}\" />"), false)?;
            let root = source
                .first_element()
                .ok_or_else(|| XmlMutationError::Parse("missing XML fragment root".into()))?;
            let Some(XmlNode::Element { attributes, .. }) = source.nodes.get(&root) else {
                unreachable!()
            };
            let Some(XmlNode::Attribute(attribute)) =
                attributes.first().and_then(|id| source.nodes.get(id))
            else {
                unreachable!()
            };
            return self.set_value(id, &attribute.value);
        }
        if matches!(self.nodes.get(&id), Some(XmlNode::Root { .. })) {
            let source = XmlArena::parse(value, false)?;
            let Some(XmlNode::Root { children }) = source.nodes.get(&source.root) else {
                unreachable!()
            };
            self.clear_children(id);
            for child in children {
                self.clone_any_from(&source, *child, Some(id))?;
            }
            self.declaration = source.declaration;
            return Ok(());
        }
        let source = {
            let XmlNode::Element { .. } = self
                .nodes
                .get(&id)
                .ok_or(XmlMutationError::InvalidInnerXmlTarget)?
            else {
                return Err(XmlMutationError::InvalidInnerXmlTarget);
            };
            let wrapper = self.wrap_fragment(id, value);
            XmlArena::parse_with_whitespace(&wrapper, false, false)?
        };
        let source_root = source
            .first_element()
            .ok_or_else(|| XmlMutationError::Parse("missing XML fragment root".into()))?;
        let children = match source.nodes.get(&source_root) {
            Some(XmlNode::Element { children, .. }) => children.clone(),
            _ => Vec::new(),
        };
        self.clear_children(id);
        let mut cloned = Vec::new();
        for child in children {
            cloned.push(self.clone_any_from(&source, child, Some(id))?);
        }
        if let Some(XmlNode::Element {
            children: target, ..
        }) = self.nodes.get_mut(&id)
        {
            *target = cloned;
        }
        Ok(())
    }

    fn wrap_fragment(&self, id: XmlNodeId, value: &str) -> String {
        let mut output = String::from("<brera-fragment");
        let Some(XmlNode::Element {
            default_namespace, ..
        }) = self.nodes.get(&id)
        else {
            return format!("<brera-fragment>{value}</brera-fragment>");
        };
        let effective_default = if default_namespace.is_some() {
            default_namespace.clone()
        } else {
            let mut current = node_parent(self.nodes.get(&id).expect("valid XML node"));
            let mut inherited = None;
            while let Some(node_id) = current {
                if let Some(XmlNode::Element {
                    default_namespace: Some(default_namespace),
                    ..
                }) = self.nodes.get(&node_id)
                {
                    inherited = Some(default_namespace.clone());
                    break;
                }
                current = node_parent(self.nodes.get(&node_id).expect("valid XML node"));
            }
            inherited
        };
        if let Some(namespace) = effective_default.as_deref() {
            output.push_str(" xmlns=\"");
            output.push_str(&escape_attribute(namespace));
            output.push('"');
        }
        let mut namespaces = Vec::new();
        let mut current = Some(id);
        while let Some(node_id) = current {
            if let Some(XmlNode::Element {
                namespaces: local, ..
            }) = self.nodes.get(&node_id)
            {
                for (prefix, uri) in local {
                    if prefix.is_empty() {
                        continue;
                    }
                    if !namespaces
                        .iter()
                        .any(|(candidate, _): &(String, String)| candidate == prefix)
                    {
                        namespaces.push((prefix.clone(), uri.clone()));
                    }
                }
            }
            current = node_parent(self.nodes.get(&node_id).expect("valid XML node"));
        }
        for (prefix, uri) in namespaces.into_iter().rev() {
            output.push_str(" xmlns:");
            output.push_str(&prefix);
            output.push_str("=\"");
            output.push_str(&escape_attribute(&uri));
            output.push('"');
        }
        output.push('>');
        output.push_str(value);
        output.push_str("</brera-fragment>");
        output
    }

    fn clear_children(&mut self, id: XmlNodeId) {
        let children = match self.nodes.get(&id) {
            Some(XmlNode::Root { children } | XmlNode::Element { children, .. }) => {
                children.clone()
            }
            _ => Vec::new(),
        };
        for child in children {
            self.detach(child);
        }
        if let Some(XmlNode::Root { children } | XmlNode::Element { children, .. }) =
            self.nodes.get_mut(&id)
        {
            children.clear();
        }
    }

    fn remove_node(&mut self, id: XmlNodeId, attribute: bool) -> bool {
        if !self.can_remove(id, attribute) {
            return false;
        }
        self.detach(id)
    }

    fn can_remove(&self, id: XmlNodeId, attribute: bool) -> bool {
        if let Some(target) = self.namespace_targets.get(&id) {
            return attribute && target.owner.is_some();
        }
        let Some(node) = self.nodes.get(&id) else {
            return false;
        };
        let valid = if attribute {
            matches!(
                node,
                XmlNode::Attribute(XmlAttribute {
                    parent: Some(_),
                    ..
                })
            )
        } else {
            matches!(
                node,
                XmlNode::Element {
                    parent: Some(_),
                    ..
                } | XmlNode::Text {
                    parent: Some(_),
                    ..
                } | XmlNode::Comment {
                    parent: Some(_),
                    ..
                } | XmlNode::ProcessingInstruction {
                    parent: Some(_),
                    ..
                }
            )
        };
        if !valid {
            return false;
        }
        true
    }

    fn detach(&mut self, id: XmlNodeId) -> bool {
        if let Some(target) = self.namespace_targets.get(&id).cloned() {
            let Some(owner) = target.owner else {
                return false;
            };
            let Some(XmlNode::Element {
                default_namespace,
                namespaces,
                ..
            }) = self.nodes.get_mut(&owner)
            else {
                return false;
            };
            if target.prefix.is_empty() {
                *default_namespace = None;
                namespaces.retain(|(prefix, _)| !prefix.is_empty());
            } else {
                namespaces.retain(|(prefix, _)| prefix != &target.prefix);
            }
            self.namespace_mutated = true;
            self.nodes.namespace_pending = None;
            if let Some(target) = Arc::make_mut(&mut self.namespace_targets).get_mut(&id) {
                target.owner = None;
            }
            return true;
        }
        let Some(parent) = self.nodes.get(&id).and_then(node_parent) else {
            return false;
        };
        if matches!(self.nodes.get(&id), Some(XmlNode::Attribute(_))) {
            let Some(XmlNode::Element { attributes, .. }) = self.nodes.get_mut(&parent) else {
                return false;
            };
            attributes.retain(|attribute| *attribute != id);
        } else {
            let Some(parent_node) = self.nodes.get_mut(&parent) else {
                return false;
            };
            match parent_node {
                XmlNode::Root { children } | XmlNode::Element { children, .. } => {
                    children.retain(|child| *child != id);
                }
                _ => return false,
            }
        }
        if let Some(node) = self.nodes.get_mut(&id) {
            set_node_parent(node, None);
        }
        true
    }

    fn insert_node(
        &mut self,
        target: XmlNodeId,
        child: XmlNodeId,
        method: i64,
        allow_root: bool,
    ) -> bool {
        if method == 0 {
            if matches!(self.nodes.get(&target), Some(XmlNode::Element { .. })) {
                self.detach(child);
                self.preserve_fragment_namespace(child, target);
                self.set_parent(child, Some(target));
                if let Some(XmlNode::Element { children, .. }) = self.nodes.get_mut(&target) {
                    children.push(child);
                    return true;
                }
            }
            if allow_root && target == self.root {
                self.detach(child);
                self.set_parent(child, Some(self.root));
                self.root_children_mut().push(child);
                return true;
            }
            return false;
        }
        self.detach(child);
        let Some(parent) = self.nodes.get(&target).and_then(node_parent) else {
            return false;
        };
        let index = self.child_index(parent, target);
        let Some(index) = index else {
            return false;
        };
        self.preserve_fragment_namespace(child, parent);
        self.set_parent(child, Some(parent));
        match self.nodes.get_mut(&parent) {
            Some(XmlNode::Root { children }) | Some(XmlNode::Element { children, .. }) => {
                children.insert(index + usize::from(method == 2), child);
                true
            }
            _ => false,
        }
    }

    fn replace_node(&mut self, target: XmlNodeId, replacement: XmlNodeId) -> bool {
        let Some(_) = self.nodes.get(&target).and_then(node_parent) else {
            return false;
        };
        self.detach(replacement);
        let Some(parent) = self.nodes.get(&target).and_then(node_parent) else {
            return false;
        };
        let Some(index) = self.child_index(parent, target) else {
            return false;
        };
        self.detach(target);
        self.preserve_fragment_namespace(replacement, parent);
        self.set_parent(replacement, Some(parent));
        match self.nodes.get_mut(&parent) {
            Some(XmlNode::Root { children }) | Some(XmlNode::Element { children, .. }) => {
                children.insert(index, replacement);
                true
            }
            _ => false,
        }
    }

    fn child_index(&self, parent: XmlNodeId, child: XmlNodeId) -> Option<usize> {
        match self.nodes.get(&parent) {
            Some(XmlNode::Root { children }) | Some(XmlNode::Element { children, .. }) => {
                children.iter().position(|candidate| *candidate == child)
            }
            _ => None,
        }
    }

    fn preserve_fragment_namespace(&mut self, child: XmlNodeId, parent: XmlNodeId) {
        let needs_reset = matches!(
            self.nodes.get(&child),
            Some(XmlNode::Element {
                name: XmlName {
                    namespace: None,
                    ..
                },
                default_namespace: None,
                ..
            })
        ) && self
            .effective_default_namespace(parent)
            .is_some_and(|namespace| !namespace.is_empty());
        if needs_reset
            && let Some(XmlNode::Element {
                default_namespace,
                namespaces,
                ..
            }) = self.nodes.get_mut(&child)
        {
            *default_namespace = Some(String::new());
            if !namespaces.iter().any(|(prefix, _)| prefix.is_empty()) {
                namespaces.push((String::new(), String::new()));
            }
        }
    }

    fn effective_default_namespace(&self, mut id: XmlNodeId) -> Option<String> {
        loop {
            let node = self.nodes.get(&id)?;
            if let XmlNode::Element {
                default_namespace,
                parent,
                ..
            } = node
            {
                if let Some(namespace) = default_namespace {
                    return Some(namespace.clone());
                }
                id = (*parent)?;
            } else {
                return None;
            }
        }
    }

    fn set_parent(&mut self, id: XmlNodeId, parent: Option<XmlNodeId>) {
        if let Some(node) = self.nodes.get_mut(&id) {
            set_node_parent(node, parent);
        }
    }

    fn insert_attribute(
        &mut self,
        target: XmlNodeId,
        attribute: XmlNodeId,
        name: &str,
        method: i64,
    ) -> Result<Option<XmlNodeId>, XmlMutationError> {
        if method == 0 {
            let Some(XmlNode::Element {
                attributes: target_attributes,
                ..
            }) = self.nodes.get(&target)
            else {
                return Ok(None);
            };
            let attributes = target_attributes.clone();
            let existing = attributes.iter().copied().find(|id| {
                matches!(self.nodes.get(id), Some(XmlNode::Attribute(attribute)) if prefixed_name(&attribute.name) == name)
            });
            if let Some(existing) = existing {
                self.detach(existing);
            }
            self.detach(attribute);
            self.set_parent(attribute, Some(target));
            if let Some(XmlNode::Element { attributes, .. }) = self.nodes.get_mut(&target) {
                attributes.push(attribute);
            }
            return Ok(Some(attribute));
        }
        let Some(XmlNode::Attribute(target_attribute)) = self.nodes.get(&target) else {
            return Ok(None);
        };
        let Some(parent) = target_attribute.parent else {
            return Ok(None);
        };
        let Some(XmlNode::Element {
            attributes: target_attributes,
            ..
        }) = self.nodes.get(&parent)
        else {
            return Ok(None);
        };
        let attributes = target_attributes.clone();
        if attributes.iter().any(|id| {
            *id != attribute && matches!(self.nodes.get(id), Some(XmlNode::Attribute(attribute)) if prefixed_name(&attribute.name) == name)
        }) {
            return Ok(None);
        }
        self.detach(attribute);
        let Some(XmlNode::Element { attributes, .. }) = self.nodes.get(&parent) else {
            return Ok(None);
        };
        let attributes = attributes.clone();
        let Some(index) = attributes.iter().position(|id| *id == target) else {
            return Ok(None);
        };
        self.set_parent(attribute, Some(parent));
        if let Some(XmlNode::Element { attributes, .. }) = self.nodes.get_mut(&parent) {
            attributes.insert(index + usize::from(method == 2), attribute);
        }
        Ok(Some(attribute))
    }

    fn validate_subtree(
        &self,
        id: XmlNodeId,
        expected_parent: Option<XmlNodeId>,
        seen: &mut HashSet<XmlNodeId>,
        depth: usize,
    ) -> Result<(), XmlMutationError> {
        if depth > MAX_ARENA_DEPTH {
            return Err(XmlMutationError::Parse(
                "XML arena nesting exceeds its budget".into(),
            ));
        }
        if !seen.insert(id) {
            return Err(XmlMutationError::Parse("XML arena contains a cycle".into()));
        }
        let Some(node) = self.nodes.get(&id) else {
            return Err(XmlMutationError::Parse(
                "XML arena contains a missing node".into(),
            ));
        };
        if node_parent(node) != expected_parent {
            return Err(XmlMutationError::Parse(
                "XML arena parent link is inconsistent".into(),
            ));
        }
        match node {
            XmlNode::Root { .. } => {
                if id != self.root || expected_parent.is_some() {
                    return Err(XmlMutationError::Parse(
                        "XML arena contains an invalid root node".into(),
                    ));
                }
            }
            XmlNode::Attribute(_) => {
                if expected_parent.is_some_and(|parent| {
                    !matches!(self.nodes.get(&parent), Some(XmlNode::Element { .. }))
                }) {
                    return Err(XmlMutationError::Parse(
                        "XML arena attribute parent is invalid".into(),
                    ));
                }
            }
            XmlNode::Element {
                parent,
                attributes,
                children,
                ..
            } => {
                if *parent != expected_parent {
                    return Err(XmlMutationError::Parse(
                        "XML arena element parent is invalid".into(),
                    ));
                }
                let mut attribute_names = HashSet::new();
                for attribute in attributes {
                    let Some(XmlNode::Attribute(attribute_node)) = self.nodes.get(attribute) else {
                        return Err(XmlMutationError::Parse("invalid XML attribute link".into()));
                    };
                    if attribute_node.parent != Some(id)
                        || !attribute_names.insert(attribute_key(&attribute_node.name))
                    {
                        return Err(XmlMutationError::Parse("invalid XML attribute link".into()));
                    }
                    self.validate_subtree(*attribute, Some(id), seen, depth + 1)?;
                }
                for child in children {
                    if !matches!(self.nodes.get(child), Some(XmlNode::Element { parent: Some(parent), .. } | XmlNode::Text { parent: Some(parent), .. } | XmlNode::Comment { parent: Some(parent), .. } | XmlNode::ProcessingInstruction { parent: Some(parent), .. }) if *parent == id)
                    {
                        return Err(XmlMutationError::Parse("invalid XML child link".into()));
                    }
                    self.validate_subtree(*child, Some(id), seen, depth + 1)?;
                }
            }
            XmlNode::Text { .. }
            | XmlNode::Comment { .. }
            | XmlNode::ProcessingInstruction { .. } => {}
        }
        Ok(())
    }

    fn collect_subtree(&self, id: XmlNodeId, output: &mut Vec<XmlNodeId>) {
        if !self.nodes.contains_key(&id) {
            return;
        }
        output.push(id);
        if let Some(XmlNode::Element {
            attributes,
            children,
            ..
        }) = self.nodes.get(&id)
        {
            for child in attributes.iter().chain(children) {
                self.collect_subtree(*child, output);
            }
        }
    }
}

fn node_parent(node: &XmlNode) -> Option<XmlNodeId> {
    match node {
        XmlNode::Root { .. } => None,
        XmlNode::Element { parent, .. }
        | XmlNode::Text { parent, .. }
        | XmlNode::Comment { parent, .. }
        | XmlNode::ProcessingInstruction { parent, .. } => *parent,
        XmlNode::Attribute(XmlAttribute { parent, .. }) => *parent,
    }
}

fn set_node_parent(node: &mut XmlNode, parent: Option<XmlNodeId>) {
    match node {
        XmlNode::Element { parent: target, .. }
        | XmlNode::Text { parent: target, .. }
        | XmlNode::Comment { parent: target, .. }
        | XmlNode::ProcessingInstruction { parent: target, .. } => *target = parent,
        XmlNode::Attribute(XmlAttribute { parent: target, .. }) => *target = parent,
        XmlNode::Root { .. } => {}
    }
}

fn name_from_qname(name: QName<'_>, prefix: Option<&str>) -> XmlName {
    XmlName {
        namespace: name.namespace_uri().map(str::to_owned),
        local: name.local_part().into(),
        prefix: prefix.map(str::to_owned),
    }
}

fn prefixed_name(name: &XmlName) -> String {
    name.prefix.as_deref().map_or_else(
        || name.local.clone(),
        |prefix| format!("{prefix}:{}", name.local),
    )
}

fn attribute_key(name: &XmlName) -> (Option<String>, String) {
    (name.namespace.clone(), name.local.clone())
}

fn add_name_bytes(add: &mut impl FnMut(usize), name: &XmlName) {
    add(name.local.len());
    add(name.namespace.as_deref().map_or(0, str::len));
    add(name.prefix.as_deref().map_or(0, str::len));
}

fn normalize_method(method: i64) -> i64 {
    if (0..=2).contains(&method) { method } else { 0 }
}

fn normalize_attribute_name(name: &str) -> Result<String, XmlMutationError> {
    let Some((prefix, local)) = name.split_once(':') else {
        validate_document(&format!("<root {name}=\"\" />"))?;
        return Ok(name.into());
    };
    if matches!(prefix, "xml" | "xmlns") || local.contains(':') {
        return Err(XmlMutationError::UnsupportedSerialization(
            "reserved or multiply-qualified attribute names",
        ));
    }
    validate_document(&format!(
        "<{prefix}:root xmlns:{prefix}=\"urn:brera\" {prefix}:{local}=\"\" />"
    ))?;
    Ok(local.into())
}

fn valid_namespace_prefix(prefix: &str) -> bool {
    let mut chars = prefix.chars();
    prefix.is_empty()
        || (chars
            .next()
            .is_some_and(|character| character.is_ncname_start_char())
            && chars.all(|character| character.is_ncname_char())
            && prefix != "xmlns")
}

pub(crate) fn is_simple_path(path: &str) -> bool {
    simple_path_steps(path).is_some() || simple_attribute_path(path).is_some()
}

fn simple_attribute_path(path: &str) -> Option<(&str, &str)> {
    let (owner, name) = path.rsplit_once("/@")?;
    simple_path_steps(owner)?;
    let mut bytes = name.bytes();
    if !bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        || !bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return None;
    }
    Some((owner, name))
}

pub(crate) fn simple_namespace_path(path: &str) -> Option<(&str, &str)> {
    let (owner, prefix) = path.rsplit_once("/namespace::")?;
    if simple_path_steps(owner).is_none() || !valid_namespace_prefix(prefix) {
        return None;
    }
    let mut bytes = prefix.bytes();
    if !bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        || !bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return None;
    }
    Some((owner, prefix))
}

fn simple_path_steps(path: &str) -> Option<Vec<(&str, Option<usize>)>> {
    let mut steps = Vec::new();
    for segment in path.strip_prefix('/')?.split('/') {
        let (name, position) = match segment.split_once('[') {
            Some((name, position)) => {
                let position = position.strip_suffix(']')?;
                if position.is_empty() || !position.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }
                (name, Some(position.parse::<usize>().ok()?))
            }
            None => (segment, None),
        };
        let mut bytes = name.bytes();
        if name != "*"
            && (!bytes
                .next()
                .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
                || !bytes
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.')))
        {
            return None;
        }
        steps.push((name, position));
    }
    Some(steps)
}

fn escape_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
        .replace('\t', "&#x9;")
        .replace('\r', "&#xD;")
        .replace('\n', "&#xA;")
}

pub(crate) fn canonical_declaration(source: &str) -> Option<String> {
    let mut reader = Reader::from_str(source);
    loop {
        let event = reader.read_event().ok()?;
        let Event::Decl(declaration) = event else {
            if matches!(event, Event::Start(_) | Event::Empty(_) | Event::Eof) {
                return None;
            }
            continue;
        };
        let version = String::from_utf8_lossy(&declaration.version().ok()?).into_owned();
        let mut value = format!("<?xml version=\"{version}\"");
        if let Some(Ok(encoding)) = declaration.encoding() {
            value.push_str(" encoding=\"");
            value.push_str(&String::from_utf8_lossy(&encoding));
            value.push('"');
        }
        if let Some(Ok(standalone)) = declaration.standalone() {
            value.push_str(" standalone=\"");
            value.push_str(&String::from_utf8_lossy(&standalone));
            value.push('"');
        }
        value.push_str("?>");
        return Some(value);
    }
}

#[cfg(test)]
mod tests {
    use super::{XmlArena, XmlNode, XmlNodeId};

    #[test]
    fn attribute_integrity_rejects_duplicate_edges_and_names() {
        let mut arena = XmlArena::parse("<root a='1' b='2'/>", false).unwrap();
        let root = arena.select("/root").unwrap()[0];
        let attributes = match arena.nodes.get(&root).unwrap() {
            XmlNode::Element { attributes, .. } => attributes.clone(),
            _ => unreachable!(),
        };
        let name = match arena.nodes.get(&attributes[0]).unwrap() {
            XmlNode::Attribute(attribute) => attribute.name.clone(),
            _ => unreachable!(),
        };
        let mut duplicate_edge = arena.clone();
        if let Some(XmlNode::Element {
            attributes: entries,
            ..
        }) = duplicate_edge.nodes.get_mut(&root)
        {
            entries.push(attributes[0]);
        }
        assert!(duplicate_edge.validate_integrity().is_err());
        if let Some(XmlNode::Attribute(attribute)) = arena.nodes.get_mut(&attributes[1]) {
            attribute.name = name;
        }
        assert!(arena.validate_integrity().is_err());
    }

    #[test]
    fn mutation_allows_namespace_axis_in_predicates() {
        let mut arena = XmlArena::parse("<root xmlns:x='urn:x'><n /></root>", false).unwrap();
        assert_eq!(
            arena
                .set("/root[namespace::*[name()='x']]", "changed", 1, false)
                .unwrap(),
            1
        );
        assert_eq!(
            arena.serialize().unwrap(),
            "<root xmlns:x=\"urn:x\">changed</root>"
        );
        assert_eq!(
            arena
                .select("/root/namespace::*[name()='x']")
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn namespace_axis_targets_follow_declaration_ownership() {
        let cases = [
            (
                "<root xmlns:x='urn:x'/>",
                "/root/namespace::*[name()='x']",
                "<root xmlns:x=\"urn:new\" />",
            ),
            (
                "<root xmlns:x='urn:x'><child/></root>",
                "/root/child/namespace::*[name()='x']",
                "<root xmlns:x=\"urn:new\"><child /></root>",
            ),
            (
                "<root xmlns:x='urn:x'><child xmlns:x='urn:x'/></root>",
                "/root/child/namespace::*[name()='x']",
                "<root xmlns:x=\"urn:x\"><child xmlns:x=\"urn:new\" /></root>",
            ),
            (
                "<root xmlns='urn:d'><child/></root>",
                "/*/*/namespace::*[name()='']",
                "<root xmlns=\"urn:new\"><child /></root>",
            ),
        ];
        for (source, path, expected) in cases {
            let mut arena = XmlArena::parse(source, false).unwrap();
            let target = arena.select(path).unwrap();
            assert_eq!(target.len(), 1, "{source}");
            assert_eq!(arena.set(path, "urn:new", 0, false).unwrap(), 1, "{source}");
            assert_eq!(arena.select(path).unwrap(), target, "{source}");
            assert_eq!(arena.serialize().unwrap(), expected, "{source}");
            assert!(arena.validate_integrity().is_ok(), "{source}");
        }
        let mut arena = XmlArena::parse("<root xmlns:x='urn:x'><child/></root>", false).unwrap();
        let target = arena
            .select("/root/child/namespace::*[name()='x']")
            .unwrap();
        assert_eq!(arena.remove(&target, true, false).unwrap(), 1);
        assert_eq!(arena.serialize().unwrap(), "<root><child /></root>");
        assert!(arena.remove(&target, true, false).is_err());
        let mut arena = XmlArena::parse("<root/>", false).unwrap();
        let target = arena.select("/root/namespace::*[name()='xml']").unwrap();
        assert_eq!(target.len(), 1);
        assert_eq!(
            arena
                .set(
                    "/root/namespace::*[name()='xml']",
                    super::XML_NAMESPACE,
                    0,
                    false
                )
                .unwrap(),
            1
        );
        assert_eq!(
            arena
                .set("/root/namespace::xml", "urn:new", 0, false)
                .unwrap(),
            1
        );
        let xml = arena.serialize().unwrap();
        assert_eq!(xml, "<root />");
        assert_eq!(
            arena.query(&xml, "/root/namespace::xml", 0).unwrap(),
            ["urn:new"]
        );
        assert_eq!(
            arena
                .query(&xml, "/root/namespace::*[local-name()='xml']", 4)
                .unwrap(),
            ["xmlns:xml"]
        );
        assert_eq!(
            arena
                .query(&xml, "/root[namespace::*[name()='xml' and .='urn:new']]", 0)
                .unwrap()
                .len(),
            1
        );
        assert!(arena.remove(&target, true, false).is_err());
        assert_eq!(arena.set("/root/namespace::xml", "", 0, false).unwrap(), 1);
        arena.prune_unreferenced_detached(std::iter::empty::<XmlNodeId>());
        assert!(
            arena
                .query(&xml, "/root/namespace::xml", 0)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn namespace_axis_keeps_shared_and_distinct_declaration_identity() {
        let path = "/root/descendant-or-self::*/namespace::*[name()='x']";
        let mut inherited =
            XmlArena::parse("<root xmlns:x='urn:x'><child/></root>", false).unwrap();
        let nodes = inherited.select(path).unwrap();
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0], nodes[1]);
        assert!(inherited.remove(&nodes, true, true).is_err());

        let mut redeclared = XmlArena::parse(
            "<root xmlns:x='urn:x'><child xmlns:x='urn:x'/></root>",
            false,
        )
        .unwrap();
        let nodes = redeclared.select(path).unwrap();
        assert_eq!(nodes.len(), 2);
        assert_ne!(nodes[0], nodes[1]);
        assert_eq!(redeclared.remove(&nodes, true, true).unwrap(), 2);
        assert_eq!(redeclared.serialize().unwrap(), "<root><child /></root>");
    }

    #[test]
    fn namespace_mutation_preserves_live_and_serialized_name_semantics() {
        let mut arena = XmlArena::parse("<root xmlns:x='urn:x'><x:item/></root>", false).unwrap();
        arena.set("/root/namespace::x", "urn:y", 0, false).unwrap();
        let xml = arena.serialize().unwrap();
        assert_eq!(
            xml,
            "<root xmlns:x=\"urn:y\"><x:item xmlns:x=\"urn:x\" /></root>"
        );
        assert_eq!(
            arena.query(&xml, "/*/*/namespace::x", 0).unwrap(),
            ["urn:y"]
        );

        let mut attribute = XmlArena::parse("<root xmlns:x='urn:x' x:a='v'/>", false).unwrap();
        attribute
            .set("/root/namespace::x", "urn:y", 0, false)
            .unwrap();
        let xml = attribute.serialize().unwrap();
        let (package, _) = crate::xml_tree::parse_document(&xml).unwrap();
        let root = package
            .as_document()
            .root()
            .children()
            .into_iter()
            .find_map(|node| node.element())
            .unwrap();
        assert_eq!(
            root.attribute_value(sxd_document::QName::with_namespace_uri(Some("urn:x"), "a")),
            Some("v")
        );
        assert_eq!(
            attribute
                .query(&xml, "/root/@*[local-name()='a']", 4)
                .unwrap(),
            ["x:a"]
        );

        let mut default = XmlArena::parse("<root xmlns='urn:d'><child/></root>", false).unwrap();
        let target = default.select("/*/namespace::*[name()='']").unwrap();
        assert_eq!(default.remove(&target, true, false).unwrap(), 1);
        let xml = default.serialize().unwrap();
        assert_eq!(xml, "<root xmlns=\"urn:d\"><child /></root>");
        assert!(
            default
                .query(&xml, "/*/namespace::*[name()='']", 0)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn namespace_target_integrity_rejects_invalid_owners() {
        let mut arena = XmlArena::parse("<root xmlns:x='urn:x'/>", false).unwrap();
        let id = arena.select("/root/namespace::x").unwrap()[0];
        let mut invalid = arena.clone();
        std::sync::Arc::make_mut(&mut invalid.namespace_targets)
            .get_mut(&id)
            .unwrap()
            .owner = Some(XmlNodeId(0));
        assert!(invalid.validate_integrity().is_err());
        std::sync::Arc::make_mut(&mut arena.namespace_targets)
            .get_mut(&id)
            .unwrap()
            .value = "wrong".into();
        assert!(arena.validate_integrity().is_err());
    }

    #[test]
    fn deeply_nested_text_can_be_parsed_and_mutated() {
        let xml = format!("{}text{}", "<r>".repeat(511), "</r>".repeat(511));
        let mut arena = XmlArena::parse(&xml, false).unwrap();
        arena.set("/r", "changed", 1, false).unwrap();
        assert_eq!(arena.serialize().unwrap(), "<r>changed</r>");
    }

    #[cfg(target_arch = "wasm32")]
    #[test]
    fn nesting_budget_counts_retained_leaf_nodes() {
        let nested = |inner: &str| format!("{}{inner}{}", "<r>".repeat(512), "</r>".repeat(512));
        for inner in ["text", "<![CDATA[x]]>", "<!--x-->", "<?x?>"] {
            assert!(XmlArena::parse(&nested(inner), false).is_err());
        }
        assert!(XmlArena::parse(&nested(""), false).is_ok());
    }

    #[test]
    fn inner_xml_sets_document_and_attribute_fragments() {
        let mut arena = XmlArena::parse("<root a='old'/>", false).unwrap();
        arena.set("/root/@a", "x&amp;y", 2, false).unwrap();
        assert_eq!(arena.serialize().unwrap(), "<root a=\"x&amp;y\" />");
        arena.set("/root/@a", "x\t\r\ny", 2, false).unwrap();
        let xml = arena.serialize().unwrap();
        assert_eq!(xml, "<root a=\"x&#x9;&#xD;&#xA;y\" />");
        let mut reparsed = XmlArena::parse(&xml, false).unwrap();
        let attribute = reparsed.select_xpath("/root/@a").unwrap()[0];
        assert!(
            matches!(reparsed.nodes.get(&attribute), Some(super::XmlNode::Attribute(value)) if value.value == "x\t\r\ny")
        );
        assert!(arena.set("/root/@a", "a<b/>", 2, false).is_err());
        assert!(arena.set("/root/@a", "a&b", 2, false).is_err());
        let old_root = arena.select("/root").unwrap()[0];
        arena
            .set("/", "<?xml version=\"1.0\"?><!--c--><new/>", 2, false)
            .unwrap();
        assert_eq!(
            arena.serialize().unwrap(),
            "<?xml version=\"1.0\"?><!--c--><new />"
        );
        arena.set_node(old_root, "detached", 1).unwrap();
        arena.validate_integrity().unwrap();
        assert!(arena.set("/", "", 2, false).is_err());
    }

    #[test]
    fn simple_projection_preserves_text_and_cdata_values() {
        let arena = XmlArena::parse(
            "<root><item>a<![CDATA[x<y]]><b>z</b><!--c--></item></root>",
            false,
        )
        .unwrap();
        let nodes = arena.select_simple_path("/root/item[1]").unwrap();
        assert_eq!(arena.project_simple(&nodes, 1).unwrap(), ["ax<yz"]);
        assert_eq!(arena.project_simple(&nodes, 4).unwrap(), ["item"]);
        assert_eq!(
            arena.project_simple(&nodes, 3).unwrap(),
            ["<item>a<![CDATA[x<y]]><b>z</b><!--c--></item>"]
        );

        let mut arena = XmlArena::parse("<root xmlns:p='urn:x'><p:item/></root>", false).unwrap();
        let nodes = arena.select_xpath("/root/*[1]").unwrap();
        assert_eq!(arena.project_simple(&nodes, 4).unwrap(), ["p:item"]);
    }

    #[test]
    fn simple_namespace_projection_matches_general_xpath() {
        for path in [
            "/root/namespace::",
            "/root/namespace::*",
            "/root/namespace::x:y",
            "/root/namespace::p[1]",
            "/root//x/namespace::p",
            "/root/@id/namespace::p",
        ] {
            assert!(super::simple_namespace_path(path).is_none(), "{path}");
        }
        for xml in [
            "<root xmlns:p='urn:outer'><one xmlns:p='urn:inner'/></root>",
            "<root><one xmlns:p='urn:a&amp;b'/></root>",
            "<root><one/><one/></root>",
        ] {
            let arena = XmlArena::parse(xml, false).unwrap();
            for path in [
                "/*/namespace::xml",
                "/root/namespace::p",
                "/root/one[1]/namespace::p",
                "/root/one[1]/namespace::missing",
            ] {
                for style in 0..=4 {
                    let fast = arena.project_simple_namespace(path, style, 1).unwrap();
                    let general = arena.query_limited(xml, path, style, 1).unwrap();
                    assert_eq!(fast, general, "{xml} {path} {style}");
                }
            }
            if xml.contains("<one/><one/>") {
                assert!(
                    arena
                        .project_simple_namespace("/root/one/namespace::xml", 4, 1)
                        .is_none()
                );
            }
        }
        let mut arena = XmlArena::parse("<root />", false).unwrap();
        arena
            .set("/root/namespace::xml", "urn:changed", 0, false)
            .unwrap();
        assert!(
            arena
                .project_simple_namespace("/root/namespace::xml", 4, 1)
                .is_none()
        );
    }

    #[test]
    fn simple_fragment_projection_matches_full_xpath_for_namespace_scopes() {
        for xml in [
            "<root xmlns:x='urn:x' xmlns:y='urn:y'><a><x:item><b y:attr='1'/></x:item></a></root>",
            "<root xmlns='urn:a' xmlns:x='urn:x'><child><plain xmlns=''><x:leaf /></plain></child></root>",
            "<root xmlns:x='urn:a'><x:child xmlns:x='urn:b'><x:leaf /></x:child></root>",
        ] {
            let arena = XmlArena::parse(xml, false).unwrap();
            for path in ["/*", "/*/*", "/*/*/*"] {
                let nodes = arena.select_simple_path(path).unwrap();
                for style in [2, 3] {
                    assert_eq!(
                        arena.project_simple(&nodes, style).unwrap(),
                        arena.query_limited(xml, path, style, usize::MAX).unwrap().1,
                        "{xml} {path} {style}"
                    );
                }
            }
        }
    }

    #[test]
    fn detached_selection_reuses_overlapping_subtrees() {
        let mut arena =
            XmlArena::parse("<root><n><child><child/></child></n></root>", false).unwrap();
        let parent = arena.select("/root/n").unwrap()[0];
        let child = arena.select("/root/n/child").unwrap()[0];
        let grandchild = arena.select("/root/n/child/child").unwrap()[0];
        assert_eq!(arena.remove(&[parent], false, false).unwrap(), 1);
        assert_eq!(
            arena.select_relative(&[parent, child], "/child").unwrap(),
            [child, grandchild]
        );
    }

    #[test]
    fn namespace_declaration_order_survives_arena_serialization() {
        let xml = "<root xmlns:p='urn:p' xmlns:q='urn:q' xmlns='urn:d'><item/></root>";
        let original = XmlArena::parse(xml, false).unwrap();
        let bytes = serde_json::to_vec(&original).unwrap();
        let mut restored: XmlArena = serde_json::from_slice(&bytes).unwrap();
        restored.validate_integrity().unwrap();
        let selected = restored.select("/*/*/namespace::*").unwrap();
        assert_eq!(
            restored
                .project_selected(&selected, xml, 4, usize::MAX)
                .unwrap(),
            ["xmlns", "xmlns:q", "xmlns:p", "xmlns:xml"]
        );
        let selected = restored.select("/*/*/namespace::*[1]").unwrap();
        assert_eq!(
            restored
                .project_selected(&selected, xml, 4, usize::MAX)
                .unwrap(),
            ["xmlns"]
        );
    }

    #[test]
    fn simple_xpath_matches_general_evaluator() {
        let documents = [
            "<root><x><y/><y/></x><x><y/><y/><y/></x><z/><x/></root>",
            "<root xmlns:n='urn:test'><n:x/><x><y/></x><!--x--><x/></root>",
            "<root xmlns='urn:test'><x/><x/></root>",
            "<root><x xmlns=''><y /></x><and/><or/><div/><mod/><x-y/><a.b/><_x0/></root>",
            "<root id='a' xmlns:n='urn:test' n:id='b'><x id='c'/><x id='d'/></root>",
        ];
        let paths = [
            "/root",
            "/root/x",
            "/root/x[1]",
            "/root/x[0]",
            "/root/x[01]",
            "/root/x[000]",
            "/root/x[2]/y",
            "/root/x/y[2]",
            "/root/missing/x",
            "/root/and",
            "/root/or",
            "/root/div",
            "/root/mod",
            "/root/x-y",
            "/root/a.b",
            "/root/_x0",
            "/root/*",
            "/*/*[1]",
            "/root/@id",
            "/root/x/@id",
            "/*/*[1]/@id",
        ];
        for document in documents {
            let mut arena = XmlArena::parse(document, false).unwrap();
            for path in paths {
                assert_eq!(
                    arena.select_simple_path(path).unwrap(),
                    arena.select_xpath(path).unwrap(),
                    "{document} {path}"
                );
            }
            for path in [
                "/root//x",
                "/root/x[@id='1']",
                "/root/x[1.0]",
                "/root/x[last()]",
                "/root/x[1][2]",
                "/root/n:x",
                "/root/@n:id",
                "/root/@*",
                "/root/@id[1]",
            ] {
                assert!(arena.select_simple_path(path).is_none(), "{path}");
            }
        }
        let mut empty = XmlArena::parse("", true).unwrap();
        assert_eq!(
            empty.select_simple_path("/root/x").unwrap(),
            empty.select_xpath("/root/x").unwrap()
        );
    }

    #[test]
    fn unchanged_scalar_set_preserves_arena_storage() {
        let mut arena = XmlArena::parse("<root id='value'><x>text</x></root>", false).unwrap();
        let before = arena.clone();
        assert_eq!(arena.set("/root/@id", "value", 0, false).unwrap(), 1);
        assert!(arena.shares_storage_with(&before));
        assert_eq!(arena.set("/root/@id", "new", 0, false).unwrap(), 1);
        assert!(!arena.shares_storage_with(&before));
        assert_eq!(
            arena.serialize().unwrap(),
            "<root id=\"new\"><x>text</x></root>"
        );
        let mut invalid = arena.clone();
        invalid.set("/root/@id", "bad\0value", 0, false).unwrap();
        assert!(invalid.serialize().is_err());
        assert_eq!(arena.serialize().unwrap(), arena.serialize_dom().unwrap());
    }

    #[test]
    fn simple_document_serialization_matches_dom() {
        for xml in [
            "<root />",
            "<?xml version='1.0'?><!--before--><root a='&quot;&apos;&amp;&#x9;'/>\n<?after value?>",
            "<root><x></x><x/><x>one&amp;two<![CDATA[<three>]]>four</x></root>",
            "<root><a>  </a><!--comment--><?pi?></root>",
            "<?xml version='1.0'?><root a='&#xD;&#xA;&#x9;'>&#xD;&#xA;&#x9;</root>",
            "<root><?empty ?>before<![CDATA[&<]]>after<![CDATA[]]>last</root>",
            "<root xmlns:p='urn:p'><p:child /></root>",
        ] {
            let arena = XmlArena::parse(xml, false).unwrap();
            assert_eq!(
                arena.serialize().unwrap(),
                arena.serialize_dom().unwrap(),
                "{xml}"
            );
        }
        let mut arena = XmlArena::parse("<root a='old'>old</root>", false).unwrap();
        arena.set("/root/@a", "\r\n\t<&'\"", 0, false).unwrap();
        arena.set("/root/text()", "\r\n\t<&'\"", 0, false).unwrap();
        assert_eq!(arena.serialize().unwrap(), arena.serialize_dom().unwrap());
    }

    #[test]
    fn xpath_text_runs_select_the_first_physical_node() {
        let mut arena = XmlArena::parse("<root>abc<![CDATA[def]]>ghi</root>", false).unwrap();
        assert_eq!(arena.select("/root/text()").unwrap().len(), 1);
        assert_eq!(arena.select("/root[text()='abcdefghi']").unwrap().len(), 1);
        assert!(arena.select("/root[text()='abc']").unwrap().is_empty());
        assert_eq!(arena.set("/root/text()", "X", 0, false).unwrap(), 1);
        assert_eq!(
            arena.serialize().unwrap(),
            "<root>X<![CDATA[def]]>ghi</root>"
        );
    }

    #[test]
    fn inner_xml_preserves_fragment_whitespace_and_live_text_identity() {
        let mut arena = XmlArena::parse("<root><x/><y/></root>", false).unwrap();
        assert_eq!(arena.set("/root/x", " ", 2, false).unwrap(), 1);
        assert_eq!(arena.serialize().unwrap(), "<root><x> </x><y /></root>");
        assert!(arena.requires_live_state());
        assert_eq!(arena.select("/root/x/text()").unwrap().len(), 1);
        assert_eq!(arena.set("/root/x", "", 1, false).unwrap(), 1);
        assert!(arena.requires_live_state());
        assert_eq!(arena.select("/root/x/text()").unwrap().len(), 1);
        assert_eq!(arena.set("/root/x", "word", 1, false).unwrap(), 1);
        arena.prune_unreferenced_detached(std::iter::empty::<XmlNodeId>());
        assert!(!arena.requires_live_state());
    }

    #[test]
    fn cloned_arenas_share_unchanged_nodes_without_changing_snapshot_shape() {
        use std::{collections::BTreeMap, sync::Arc};

        let mut original = XmlArena::parse("<root><x>old</x><y>kept</y></root>", false).unwrap();
        let x = original.select("/root/x").unwrap()[0];
        let y = original.select("/root/y").unwrap()[0];
        let mut changed = original.clone();
        assert!(Arc::ptr_eq(&original.nodes.chunks, &changed.nodes.chunks));
        let node = |arena: &XmlArena, id: XmlNodeId| {
            arena.nodes.chunks.range(..=id).next_back().unwrap().1.nodes[&id].clone()
        };
        assert!(Arc::ptr_eq(&node(&original, x), &node(&changed, x)));
        assert_eq!(changed.set("/root/x", "new", 1, false).unwrap(), 1);
        assert!(!Arc::ptr_eq(&original.nodes.chunks, &changed.nodes.chunks));
        assert!(!Arc::ptr_eq(&node(&original, x), &node(&changed, x)));
        assert!(Arc::ptr_eq(&node(&original, y), &node(&changed, y)));
        assert_eq!(
            original.serialize().unwrap(),
            "<root><x>old</x><y>kept</y></root>"
        );
        assert_eq!(
            changed.serialize().unwrap(),
            "<root><x>new</x><y>kept</y></root>"
        );
        let unshared: BTreeMap<_, _> = original
            .nodes
            .iter()
            .map(|(&id, node)| (id, node.clone()))
            .collect();
        assert_eq!(
            serde_json::to_value(&original.nodes).unwrap(),
            serde_json::to_value(&unshared).unwrap()
        );
        assert_eq!(
            rmp_serde::to_vec_named(&original.nodes).unwrap(),
            rmp_serde::to_vec_named(&unshared).unwrap()
        );
        let restored: XmlArena =
            serde_json::from_value(serde_json::to_value(&original).unwrap()).unwrap();
        assert_eq!(restored, original);
    }

    #[test]
    fn cloned_arena_mutations_preserve_untouched_chunks_and_wire_format() {
        use std::sync::Arc;

        let source = format!("<root id='old'>{}</root>", "<x/>".repeat(600));
        let original = XmlArena::parse(&source, false).unwrap();
        let mut changed = original.clone();
        let untouched = original.nodes.chunks.keys().next_back().copied().unwrap();
        assert_eq!(changed.set("/root/@id", "new", 0, false).unwrap(), 1);
        assert!(Arc::ptr_eq(
            &original.nodes.chunks[&untouched],
            &changed.nodes.chunks[&untouched]
        ));
        assert_eq!(original.select_simple_path("/root/@id").unwrap().len(), 1);
        assert!(
            original
                .serialize()
                .unwrap()
                .starts_with("<root id=\"old\">")
        );
        assert!(
            changed
                .serialize()
                .unwrap()
                .starts_with("<root id=\"new\">")
        );
        let wire = rmp_serde::to_vec_named(&changed).unwrap();
        let restored: XmlArena = rmp_serde::from_slice(&wire).unwrap();
        assert_eq!(restored, changed);
        assert_eq!(restored.serialize().unwrap(), changed.serialize().unwrap());
    }

    #[test]
    fn failed_multi_node_mutation_does_not_change_original_arena() {
        let mut original =
            XmlArena::parse("<root xmlns:p='urn:p' a='old'><x/></root>", false).unwrap();
        let attribute = original.select("/root/@a").unwrap()[0];
        let namespace = original.select("/root/namespace::p").unwrap()[0];
        let before = original.serialize().unwrap();
        let mut candidate = original.clone();
        assert!(
            candidate
                .set_selected(&[attribute, namespace], "", 0, true)
                .is_err()
        );
        assert_eq!(original.serialize().unwrap(), before);
        assert!(
            matches!(original.nodes.get(&attribute), Some(XmlNode::Attribute(value)) if value.value == "old")
        );
    }

    #[test]
    fn preserves_namespaces_and_cdata() {
        let mut arena = XmlArena::parse(
            "<root xmlns:x='urn:x'><x:item><![CDATA[a<b]]></x:item></root>",
            false,
        )
        .unwrap();
        assert_eq!(
            arena.serialize().unwrap(),
            "<root xmlns:x=\"urn:x\"><x:item><![CDATA[a<b]]></x:item></root>"
        );
        assert_eq!(arena.select("//*[local-name()='item']").unwrap().len(), 1);
    }

    #[test]
    fn preserves_fragment_empty_default_namespace_on_insert_and_replace() {
        let mut arena = XmlArena::parse("<root xmlns='urn:d'><target /></root>", false).unwrap();
        let root = arena.select("/*[local-name()='root']").unwrap();
        arena.add_node(&root, "<added />", 0, false).unwrap();
        assert_eq!(
            arena.serialize().unwrap(),
            "<root xmlns=\"urn:d\"><target /><added xmlns=\"\" /></root>"
        );
        assert_eq!(
            arena
                .select("/*[local-name()='root']/*[namespace-uri()='']")
                .unwrap()
                .len(),
            1
        );

        let target = arena
            .select("/*[local-name()='root']/*[local-name()='target']")
            .unwrap();
        arena.replace(&target, "<replacement />", false).unwrap();
        assert_eq!(
            arena.serialize().unwrap(),
            "<root xmlns=\"urn:d\"><replacement xmlns=\"\" /><added xmlns=\"\" /></root>"
        );
        let mut roundtrip = XmlArena::parse(&arena.serialize().unwrap(), false).unwrap();
        assert_eq!(
            roundtrip
                .select("/*[local-name()='root']/*[namespace-uri()='']")
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn ids_survive_insertion_and_removal() {
        let mut arena = XmlArena::parse("<root><x/><x/></root>", false).unwrap();
        let selected = arena.select("/root/x").unwrap();
        let first = selected[0];
        arena.add_node(&[first], "<before/>", 1, false).unwrap();
        assert_eq!(arena.select("/root/x").unwrap(), selected);
        arena.remove(&[first], false, false).unwrap();
        assert_eq!(arena.remove(&[first], false, false).unwrap(), 0);
    }

    #[test]
    fn replacement_moves_one_shared_source_across_multiple_targets() {
        let mut arena = XmlArena::parse("<root><x/><x/></root>", false).unwrap();
        let selected = arena.select("/root/x").unwrap();
        assert_eq!(arena.replace(&selected, "<y/>", true).unwrap(), 2);
        assert_eq!(arena.serialize().unwrap(), "<root><y /></root>");
    }

    #[test]
    fn add_node_moves_one_imported_child_across_targets() {
        let mut arena = XmlArena::parse("<root><x/><x/></root>", false).unwrap();
        let selected = arena.select("/root/x").unwrap();
        assert_eq!(arena.add_node(&selected, "<y/>", 1, true).unwrap(), 2);
        assert_eq!(arena.serialize().unwrap(), "<root><x /><y /><x /></root>");
    }

    #[test]
    fn add_attribute_moves_one_imported_attribute_across_elements() {
        let mut arena = XmlArena::parse("<root><x/><x/></root>", false).unwrap();
        let selected = arena.select("/root/x").unwrap();
        assert_eq!(
            arena.add_attribute(&selected, "a", "1", 0, true).unwrap(),
            2
        );
        assert_eq!(
            arena.serialize().unwrap(),
            "<root><x /><x a=\"1\" /></root>"
        );
    }

    #[test]
    fn add_attribute_recomputes_shared_sibling_index() {
        let mut arena = XmlArena::parse("<root><x a=\"1\" b=\"2\"/></root>", false).unwrap();
        let selected = arena.select("/root/x/@*").unwrap();
        assert_eq!(
            arena.add_attribute(&selected, "c", "3", 1, true).unwrap(),
            2
        );
        assert_eq!(
            arena.serialize().unwrap(),
            "<root><x a=\"1\" c=\"3\" b=\"2\" /></root>"
        );
    }

    #[test]
    fn ids_are_monotonic() {
        let mut arena = XmlArena::parse("<root><x/></root>", false).unwrap();
        let id = arena.select("/root/x").unwrap()[0];
        arena.remove(&[id], false, false).unwrap();
        let root = arena.select("/root").unwrap()[0];
        arena.add_node(&[root], "<x/>", 0, false).unwrap();
        let fresh = arena.select("/root/x").unwrap()[0];
        assert!(fresh > id);
        assert_ne!(fresh, XmlNodeId(0));
    }

    #[test]
    fn cached_graph_size_tracks_clones_mutations_and_snapshot_restore() {
        let arena = XmlArena::parse("<root xmlns:p='urn:p'><x a='old'/></root>", false).unwrap();
        let initial = arena.estimated_serialized_bytes();
        assert_eq!(arena.nodes.bytes.get(), Some(&initial));
        let mut changed = arena.clone();
        let attributes = changed.select("/root/x/@a").unwrap();
        changed
            .set_selected(&attributes, "a much longer value", 0, false)
            .unwrap();
        assert_eq!(changed.nodes.bytes.get(), None);
        assert_eq!(arena.estimated_serialized_bytes(), initial);
        assert_eq!(
            changed.estimated_serialized_bytes(),
            changed.estimate_graph_bytes()
        );
        let namespace = changed.select("/root/namespace::*[name()='p']").unwrap()[0];
        assert_eq!(
            changed.estimated_serialized_bytes(),
            changed.estimate_graph_bytes()
        );
        changed
            .set_value(namespace, "urn:longer:namespace")
            .unwrap();
        assert_eq!(changed.nodes.bytes.get(), None);
        assert_eq!(
            changed.estimated_serialized_bytes(),
            changed.estimate_graph_bytes()
        );
        let mut restored: XmlArena =
            serde_json::from_slice(&serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_eq!(restored.nodes.bytes.get(), None);
        assert_eq!(
            restored.estimated_serialized_bytes(),
            changed.estimated_serialized_bytes()
        );
        restored.remove(&[namespace], true, false).unwrap();
        restored.prune_unreferenced_detached(std::iter::empty::<XmlNodeId>());
        assert_eq!(
            restored.estimated_serialized_bytes(),
            restored.estimate_graph_bytes()
        );
    }

    #[test]
    fn saved_whitespace_normalization_preserves_explicit_text() {
        for xml in [
            "<root><x xml:space='preserve'> </x></root>",
            "<root><x>&#32;</x></root>",
            "<root><x><![CDATA[ ]]></x></root>",
            "<?xml version='1.0'?><!--before--><?state ready?>",
        ] {
            assert_eq!(XmlArena::normalize_saved(xml).unwrap(), xml);
        }
        assert_eq!(
            XmlArena::normalize_saved("<root><x> </x></root>").unwrap(),
            "<root><x></x></root>"
        );
    }

    #[test]
    fn detached_nodes_are_pruned_only_without_pins() {
        let mut arena = XmlArena::parse("<root><x><y /></x></root>", false).unwrap();
        let original = arena.clone();
        let bytes = arena.estimated_serialized_bytes();
        let wire = serde_json::to_vec(&arena).unwrap();
        arena.prune_unreferenced_detached(std::iter::empty::<XmlNodeId>());
        assert_eq!(arena.nodes.detached_pending, Some(false));
        assert_eq!(arena, original);
        assert_eq!(arena.estimated_serialized_bytes(), bytes);
        assert_eq!(serde_json::to_vec(&arena).unwrap(), wire);
        let namespace = arena.select("/root/namespace::xml").unwrap()[0];
        arena.prune_unreferenced_detached([namespace]);
        assert!(arena.contains_node(namespace));
        arena.prune_unreferenced_detached(std::iter::empty::<XmlNodeId>());
        assert!(!arena.contains_node(namespace));
        let x = arena.select("/root/x").unwrap()[0];
        let y = arena.select("/root/x/y").unwrap()[0];
        arena.remove(&[x], false, false).unwrap();
        assert_eq!(arena.nodes.detached_pending, None);
        assert!(arena.contains_node(x));
        arena.prune_unreferenced_detached([y]);
        assert!(arena.contains_node(x));
        assert_eq!(arena.nodes.detached_pending, Some(true));
        let mut restored: XmlArena =
            serde_json::from_slice(&serde_json::to_vec(&arena).unwrap()).unwrap();
        assert_eq!(restored.nodes.detached_pending, None);
        assert_eq!(restored, arena);
        restored.prune_unreferenced_detached([y]);
        assert!(restored.contains_node(x));
        restored.prune_unreferenced_detached(std::iter::empty::<XmlNodeId>());
        assert!(!restored.contains_node(x));
        assert!(!restored.contains_node(y));
        assert_eq!(restored.nodes.detached_pending, Some(false));
    }

    #[test]
    fn namespace_pruning_cache_tracks_mutation_and_pins() {
        let mut arena = XmlArena::parse("<root xmlns:p='urn:p'><x /></root>", false).unwrap();
        let namespace = arena.select("/root/namespace::*[name()='p']").unwrap()[0];
        let original = arena.clone();
        let bytes = arena.estimated_serialized_bytes();
        let wire = serde_json::to_vec(&arena).unwrap();
        arena.prune_unreferenced_detached([namespace]);
        assert!(!arena.needs_pruning());
        assert_eq!(arena, original);
        assert_eq!(arena.estimated_serialized_bytes(), bytes);
        assert_eq!(serde_json::to_vec(&arena).unwrap(), wire);

        arena.remove(&[namespace], true, false).unwrap();
        assert!(arena.needs_pruning());
        arena.prune_unreferenced_detached([namespace]);
        assert!(arena.contains_node(namespace));
        assert!(arena.needs_pruning());

        let mut restored: XmlArena =
            serde_json::from_slice(&serde_json::to_vec(&arena).unwrap()).unwrap();
        assert!(restored.needs_pruning());
        restored.prune_unreferenced_detached([namespace]);
        assert!(restored.contains_node(namespace));
        restored.prune_unreferenced_detached(std::iter::empty::<XmlNodeId>());
        assert!(!restored.contains_node(namespace));
        assert!(!restored.needs_pruning());

        let implicit = restored.select("/root/namespace::xml").unwrap()[0];
        restored.set_value(implicit, "urn:changed").unwrap();
        restored.prune_unreferenced_detached(std::iter::empty::<XmlNodeId>());
        assert!(restored.contains_node(implicit));
        assert!(!restored.needs_pruning());
        restored.set_value(implicit, super::XML_NAMESPACE).unwrap();
        assert!(restored.needs_pruning());
        restored.prune_unreferenced_detached(std::iter::empty::<XmlNodeId>());
        assert!(!restored.contains_node(implicit));
    }

    #[test]
    fn detached_element_handles_still_accept_append() {
        let mut arena = XmlArena::parse("<root><x /></root>", false).unwrap();
        let x = arena.select("/root/x").unwrap()[0];
        arena.remove(&[x], false, false).unwrap();
        assert_eq!(arena.add_node(&[x], "<y />", 0, false).unwrap(), 1);
        assert_eq!(arena.serialize().unwrap(), "<root></root>");
        assert!(arena.contains_node(x));
    }
}
