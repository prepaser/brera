use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet},
};

use sxd_document::dom;

use super::parse::{Axis, Test};
use crate::{
    xml_query::XML_NAMESPACE,
    xml_tree::{CdataNodes, ordered_attributes},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) struct Namespace<'d> {
    pub(crate) parent: dom::Element<'d>,
    pub(crate) prefix: &'d str,
    pub(crate) uri: &'d str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) enum Node<'d> {
    Root(dom::Root<'d>),
    Element(dom::Element<'d>),
    Attribute(dom::Attribute<'d>),
    Text(dom::Text<'d>),
    Comment(dom::Comment<'d>),
    ProcessingInstruction(dom::ProcessingInstruction<'d>),
    Namespace(Namespace<'d>),
}

macro_rules! from_dom {
    ($($ty:ident),* $(,)?) => {$(impl<'d> From<dom::$ty<'d>> for Node<'d> {
        fn from(node: dom::$ty<'d>) -> Self { Self::$ty(node) }
    })*};
}
from_dom!(
    Root,
    Element,
    Attribute,
    Text,
    Comment,
    ProcessingInstruction
);

impl<'d> From<dom::ChildOfRoot<'d>> for Node<'d> {
    fn from(node: dom::ChildOfRoot<'d>) -> Self {
        match node {
            dom::ChildOfRoot::Element(n) => n.into(),
            dom::ChildOfRoot::Comment(n) => n.into(),
            dom::ChildOfRoot::ProcessingInstruction(n) => n.into(),
        }
    }
}

impl<'d> From<dom::ChildOfElement<'d>> for Node<'d> {
    fn from(node: dom::ChildOfElement<'d>) -> Self {
        match node {
            dom::ChildOfElement::Element(n) => n.into(),
            dom::ChildOfElement::Text(n) => n.into(),
            dom::ChildOfElement::Comment(n) => n.into(),
            dom::ChildOfElement::ProcessingInstruction(n) => n.into(),
        }
    }
}

impl<'d> From<dom::ParentOfChild<'d>> for Node<'d> {
    fn from(node: dom::ParentOfChild<'d>) -> Self {
        match node {
            dom::ParentOfChild::Root(n) => n.into(),
            dom::ParentOfChild::Element(n) => n.into(),
        }
    }
}

impl<'d> Node<'d> {
    pub(crate) fn element(self) -> Option<dom::Element<'d>> {
        if let Self::Element(n) = self {
            Some(n)
        } else {
            None
        }
    }

    pub(crate) fn parent(self) -> Option<Self> {
        match self {
            Self::Root(_) => None,
            Self::Element(n) => n.parent().map(Into::into),
            Self::Attribute(n) => n.parent().map(Into::into),
            Self::Text(n) => n.parent().map(Into::into),
            Self::Comment(n) => n.parent().map(Into::into),
            Self::ProcessingInstruction(n) => n.parent().map(Into::into),
            Self::Namespace(n) => Some(n.parent.into()),
        }
    }

    pub(crate) fn root(self) -> Self {
        let mut node = self;
        while let Some(parent) = node.parent() {
            node = parent;
        }
        node
    }

    pub(crate) fn children(self) -> Vec<Self> {
        match self {
            Self::Root(n) => n.children().into_iter().map(Into::into).collect(),
            Self::Element(n) => n.children().into_iter().map(Into::into).collect(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn local_name(self) -> &'d str {
        match self {
            Self::Element(n) => n.name().local_part(),
            Self::Attribute(n) => n.name().local_part(),
            Self::ProcessingInstruction(n) => n.target(),
            Self::Namespace(n) => n.prefix,
            _ => "",
        }
    }

    pub(crate) fn lexical_name(self) -> String {
        let prefix = match self {
            Self::Element(n) => n.preferred_prefix(),
            Self::Attribute(n) => n.preferred_prefix(),
            _ => None,
        };
        let local = self.local_name();
        match prefix.filter(|p| !p.is_empty()) {
            Some(prefix) => format!("{prefix}:{local}"),
            None => local.to_owned(),
        }
    }

    pub(crate) fn namespace_uri(self) -> &'d str {
        match self {
            Self::Element(n) => n.name().namespace_uri().unwrap_or(""),
            Self::Attribute(n) => n.name().namespace_uri().unwrap_or(""),
            _ => "",
        }
    }

    pub(crate) fn string_value(self) -> String {
        match self {
            Self::Attribute(n) => n.value().to_owned(),
            Self::Text(n) => n.text().to_owned(),
            Self::Comment(n) => n.text().to_owned(),
            Self::ProcessingInstruction(n) => n.value().unwrap_or("").to_owned(),
            Self::Namespace(n) => n.uri.to_owned(),
            Self::Root(_) | Self::Element(_) => {
                let mut value = String::new();
                let mut pending = self.children();
                pending.reverse();
                while let Some(node) = pending.pop() {
                    match node {
                        Self::Text(n) => value.push_str(n.text()),
                        Self::Element(_) => pending.extend(node.children().into_iter().rev()),
                        _ => {}
                    }
                }
                value
            }
        }
    }
}

pub(super) struct Navigator<'m, 'd> {
    metadata: &'m CdataNodes<'d>,
    xml_override: OnceCell<&'d str>,
    ranks: HashMap<Node<'d>, (usize, usize)>,
}

impl<'m, 'd> Navigator<'m, 'd> {
    pub(super) fn new(metadata: &'m CdataNodes<'d>) -> Self {
        Self {
            metadata,
            xml_override: OnceCell::new(),
            ranks: HashMap::new(),
        }
    }

    fn namespaces(&self, element: dom::Element<'d>) -> Vec<Node<'d>> {
        let scope = element.namespaces_in_scope();
        let mut seen = HashSet::new();
        let mut result = Vec::new();
        let mut cursor = Some(Node::Element(element));
        while let Some(Node::Element(current)) = cursor {
            if let Some(declarations) = self.metadata.namespace_declarations.get(&current) {
                for (prefix, _) in declarations.iter().rev() {
                    if !seen.insert(prefix.as_str()) {
                        continue;
                    }
                    let binding = if prefix == "xml" {
                        Some(("xml", XML_NAMESPACE))
                    } else if prefix.is_empty() {
                        current.default_namespace_uri().map(|uri| ("", uri))
                    } else {
                        scope
                            .iter()
                            .find(|ns| ns.prefix() == prefix)
                            .map(|ns| (ns.prefix(), ns.uri()))
                    };
                    if let Some((prefix, uri)) = binding.filter(|(_, uri)| !uri.is_empty()) {
                        result.push(Node::Namespace(Namespace {
                            parent: element,
                            prefix,
                            uri,
                        }));
                    }
                }
            }
            cursor = Node::Element(current).parent();
        }
        let mut rest = scope
            .iter()
            .filter(|ns| {
                !seen.contains(ns.prefix()) && ns.prefix() != "xml" && !ns.uri().is_empty()
            })
            .collect::<Vec<_>>();
        rest.sort_by_key(|ns| ns.prefix());
        for ns in rest {
            result.push(Node::Namespace(Namespace {
                parent: element,
                prefix: ns.prefix(),
                uri: ns.uri(),
            }));
        }
        if !seen.contains("xml") {
            let uri = match self.metadata.implicit_xml_override.as_deref() {
                None => XML_NAMESPACE,
                Some(value) => *self
                    .xml_override
                    .get_or_init(|| element.document().create_text(value).text()),
            };
            if !uri.is_empty() {
                result.push(Node::Namespace(Namespace {
                    parent: element,
                    prefix: "xml",
                    uri,
                }));
            }
        }
        result
    }

    fn test(node: Node<'d>, axis: Axis, test: &Test) -> bool {
        match test {
            Test::Node => true,
            Test::Text => matches!(node, Node::Text(_)),
            Test::Comment => matches!(node, Node::Comment(_)),
            Test::ProcessingInstruction(name) => {
                matches!(node, Node::ProcessingInstruction(pi) if name.as_ref().is_none_or(|s| s == pi.target()))
            }
            Test::Any | Test::Name(_) => {
                let principal = match axis {
                    Axis::Attribute => matches!(node, Node::Attribute(_)),
                    Axis::Namespace => matches!(node, Node::Namespace(_)),
                    _ => matches!(node, Node::Element(_)),
                };
                principal
                    && match test {
                        Test::Name(name) => {
                            node.local_name() == name && node.namespace_uri().is_empty()
                        }
                        _ => true,
                    }
            }
        }
    }

    fn descendants(node: Node<'d>) -> Vec<Node<'d>> {
        let mut result = Vec::new();
        let mut pending = node.children();
        pending.reverse();
        while let Some(node) = pending.pop() {
            pending.extend(node.children().into_iter().rev());
            result.push(node);
        }
        result
    }

    pub(super) fn axis(&self, node: Node<'d>, axis: Axis, test: &Test) -> Vec<Node<'d>> {
        let candidates = match axis {
            Axis::SelfNode => vec![node],
            Axis::Child => node.children(),
            Axis::Parent => node.parent().into_iter().collect(),
            Axis::Descendant => Self::descendants(node),
            Axis::DescendantOrSelf => std::iter::once(node)
                .chain(Self::descendants(node))
                .collect(),
            Axis::Ancestor | Axis::AncestorOrSelf => {
                let mut result = Vec::new();
                let mut next = if axis == Axis::Ancestor {
                    node.parent()
                } else {
                    Some(node)
                };
                while let Some(parent) = next {
                    result.push(parent);
                    next = parent.parent();
                }
                result
            }
            Axis::Attribute => node.element().map_or_else(Vec::new, |element| {
                ordered_attributes(
                    element,
                    self.metadata
                        .attribute_orders
                        .get(&element)
                        .map(Vec::as_slice),
                )
                .into_iter()
                .map(Node::Attribute)
                .collect()
            }),
            Axis::Namespace => node
                .element()
                .map_or_else(Vec::new, |element| self.namespaces(element)),
            Axis::FollowingSibling | Axis::PrecedingSibling => {
                if matches!(node, Node::Attribute(_) | Node::Namespace(_)) {
                    return Vec::new();
                }
                let Some(parent) = node.parent() else {
                    return Vec::new();
                };
                let siblings = parent.children();
                let Some(position) = siblings.iter().position(|&candidate| candidate == node)
                else {
                    return Vec::new();
                };
                if axis == Axis::FollowingSibling {
                    siblings[position + 1..].to_vec()
                } else {
                    siblings[..position].iter().rev().copied().collect()
                }
            }
            Axis::Following | Axis::Preceding => {
                let special = matches!(node, Node::Attribute(_) | Node::Namespace(_));
                let anchor = if special {
                    node.parent().unwrap_or(node)
                } else {
                    node
                };
                let mut result = if special && axis == Axis::Following {
                    Self::descendants(anchor)
                } else {
                    Vec::new()
                };
                let mut cursor = anchor;
                while let Some(parent) = cursor.parent() {
                    let siblings = parent.children();
                    let Some(position) = siblings.iter().position(|&n| n == cursor) else {
                        break;
                    };
                    if axis == Axis::Following {
                        for &sibling in &siblings[position + 1..] {
                            result.push(sibling);
                            result.extend(Self::descendants(sibling));
                        }
                    } else {
                        for &sibling in siblings[..position].iter().rev() {
                            let mut descendants = Self::descendants(sibling);
                            descendants.reverse();
                            result.extend(descendants);
                            result.push(sibling);
                        }
                    }
                    cursor = parent;
                }
                result
            }
        };
        candidates
            .into_iter()
            .filter(|&candidate| Self::test(candidate, axis, test))
            .collect()
    }

    pub(super) fn sort(&mut self, nodes: &mut Vec<Node<'d>>) {
        if nodes.len() < 2 {
            return;
        }
        for &node in nodes.iter() {
            if self.ranks.contains_key(&node) {
                continue;
            }
            let owner = match node {
                Node::Namespace(ns) => Node::Element(ns.parent),
                _ => node,
            };
            if !self.ranks.contains_key(&owner) {
                let mut pending = vec![owner.root()];
                while let Some(current) = pending.pop() {
                    self.ranks.insert(current, (self.ranks.len(), 0));
                    pending.extend(current.children().into_iter().rev());
                    if let Node::Element(element) = current {
                        pending.extend(
                            ordered_attributes(
                                element,
                                self.metadata
                                    .attribute_orders
                                    .get(&element)
                                    .map(Vec::as_slice),
                            )
                            .into_iter()
                            .rev()
                            .map(Node::Attribute),
                        );
                    }
                }
            }
            // Namespace nodes follow their owner, before attributes. Only rank scopes used in the result.
            if let Node::Namespace(ns) = node {
                let rank = self.ranks[&owner].0;
                for (i, binding) in self.namespaces(ns.parent).into_iter().enumerate() {
                    self.ranks.insert(binding, (rank, i + 1));
                }
                self.ranks.entry(node).or_insert((rank, usize::MAX));
            }
        }
        nodes.sort_by_cached_key(|node| self.ranks[node]);
        nodes.dedup();
    }
}
