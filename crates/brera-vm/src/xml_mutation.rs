use thiserror::Error;

use crate::{
    xml_arena::canonical_declaration,
    xml_document::XmlDocumentError,
    xml_query::{XmlQueryError, outer_xml_with_cdata},
    xml_tree::{materialize_cdata, parse_document},
    xpath::Node,
};

#[derive(Debug, Error, PartialEq, Eq)]
pub enum XmlMutationError {
    #[error("{0}")]
    Document(#[from] XmlDocumentError),
    #[error("invalid XML: {0}")]
    Parse(String),
    #[error("invalid XPath: {0}")]
    Path(String),
    #[error("XPath did not evaluate to a node set")]
    NotNodeSet,
    #[error("XML_SET cannot assign Value to this node type")]
    InvalidValueTarget,
    #[error("XML_SET InnerXml is unsupported for this node type")]
    InvalidInnerXmlTarget,
    #[error("XML_ADD cannot insert into the selected node")]
    InvalidInsertTarget,
    #[error("XML_REMOVE selected a detached node")]
    InvalidRemoveTarget,
    #[error("lexical XML mutation is unsupported for {0}")]
    UnsupportedSerialization(&'static str),
}

impl From<XmlQueryError> for XmlMutationError {
    fn from(error: XmlQueryError) -> Self {
        match error {
            XmlQueryError::Document(err) => Self::Document(err),
            XmlQueryError::Path(err) => Self::Path(err),
            XmlQueryError::NotNodeSet => Self::NotNodeSet,
        }
    }
}

pub fn normalize_document(xml: &str) -> Result<String, XmlMutationError> {
    let (package, markers) = parse_document(xml)?;
    let document = package.as_document();
    let metadata = materialize_cdata(document, markers, true);
    let body = outer_xml_with_cdata(Node::Root(document.root()), &metadata);
    Ok(match canonical_declaration(xml) {
        Some(mut declaration) => {
            declaration.push_str(&body);
            declaration
        }
        None => body,
    })
}

#[cfg(test)]
mod tests {
    use super::{XmlMutationError, normalize_document};
    use crate::xml_arena::XmlArena;

    fn selected(arena: &mut XmlArena, path: &str) -> Vec<crate::xml_arena::XmlNodeId> {
        arena.select(path).unwrap()
    }

    #[test]
    fn sets_value_inner_text_and_inner_xml() {
        let mut arena = XmlArena::parse("<root><x a=\"1\">old</x></root>", false).unwrap();
        assert_eq!(arena.set("/root/x/@a", "2", 0, false).unwrap(), 1);
        assert_eq!(arena.set("/root/x", "new", 1, false).unwrap(), 1);
        assert_eq!(arena.set("/root/x", "a<y />b", 2, false).unwrap(), 1);
        assert_eq!(
            arena.serialize().unwrap(),
            "<root><x a=\"2\">a<y />b</x></root>"
        );
    }

    #[test]
    fn respects_multi_match_gate_and_invalid_targets() {
        let mut arena = XmlArena::parse("<root><x/><x/></root>", false).unwrap();
        assert_eq!(arena.set("/root/x", "v", 1, false).unwrap(), 2);
        assert_eq!(arena.serialize().unwrap(), "<root><x /><x /></root>");
        assert_eq!(arena.set("/root/x", "v", 1, true).unwrap(), 2);
        assert_eq!(arena.serialize().unwrap(), "<root><x>v</x><x>v</x></root>");
        let mut arena = XmlArena::parse("<root />", false).unwrap();
        assert_eq!(
            arena.set("/root", "v", 0, false),
            Err(XmlMutationError::InvalidValueTarget)
        );

        let mut arena = XmlArena::parse("<root><x/><x/></root>", false).unwrap();
        let nodes = selected(&mut arena, "/root/x");
        assert_eq!(arena.add_node(&nodes, "<y />", 0, false), Ok(2));
        assert_eq!(arena.serialize().unwrap(), "<root><x /><x /></root>");
    }

    #[test]
    fn removes_nodes_and_attributes() {
        let mut arena = XmlArena::parse("<root><x/><x/></root>", false).unwrap();
        let nodes = selected(&mut arena, "/root/x");
        assert_eq!(arena.remove(&nodes, false, false).unwrap(), 2);
        assert_eq!(arena.serialize().unwrap(), "<root><x /><x /></root>");
        assert_eq!(arena.remove(&nodes, false, true).unwrap(), 2);
        assert_eq!(arena.serialize().unwrap(), "<root></root>");

        let mut arena = XmlArena::parse("<root a=\"1\" b=\"2\" />", false).unwrap();
        let attributes = selected(&mut arena, "/root/@*");
        assert_eq!(arena.remove(&attributes, true, true).unwrap(), 2);
        assert_eq!(arena.serialize().unwrap(), "<root />");

        let mut arena = XmlArena::parse("<root />", false).unwrap();
        let root = selected(&mut arena, "/root");
        assert_eq!(arena.remove(&root, false, false).unwrap(), 1);
        assert_eq!(arena.serialize().unwrap(), "");
    }

    #[test]
    fn adds_nodes_and_attributes_with_ordered_methods() {
        let mut arena = XmlArena::parse("<root><x /></root>", false).unwrap();
        let root = selected(&mut arena, "/root");
        assert_eq!(arena.add_node(&root, "<y a=\"1\" />", 0, false).unwrap(), 1);
        let x = selected(&mut arena, "/root/x");
        assert_eq!(arena.add_node(&x, "<y />", 1, false).unwrap(), 1);
        let x = selected(&mut arena, "/root/x");
        assert_eq!(arena.add_node(&x, "<z />", 2, false).unwrap(), 1);
        assert_eq!(
            arena.serialize().unwrap(),
            "<root><y /><x /><z /><y a=\"1\" /></root>"
        );

        let mut arena = XmlArena::parse("<root a=\"1\" />", false).unwrap();
        let root = selected(&mut arena, "/root");
        assert_eq!(arena.add_attribute(&root, "b", "2", 0, false).unwrap(), 1);
        assert_eq!(arena.serialize().unwrap(), "<root a=\"1\" b=\"2\" />");

        let mut arena = XmlArena::parse("<root a=\"1\" c=\"3\" />", false).unwrap();
        let attribute = selected(&mut arena, "/root/@c");
        assert_eq!(
            arena.add_attribute(&attribute, "b", "2", 1, false).unwrap(),
            1
        );
        assert_eq!(
            arena.serialize().unwrap(),
            "<root a=\"1\" b=\"2\" c=\"3\" />"
        );
    }

    #[test]
    fn preserves_replacement_count_and_shared_child_move() {
        let mut arena = XmlArena::parse("<root><x>old</x></root>", false).unwrap();
        let nodes = selected(&mut arena, "/root/x");
        assert_eq!(arena.replace(&nodes, "<y a=\"1\" />", false).unwrap(), 1);
        assert_eq!(arena.serialize().unwrap(), "<root><y a=\"1\" /></root>");

        let mut arena = XmlArena::parse("<root><x /><x /></root>", false).unwrap();
        let nodes = selected(&mut arena, "/root/x");
        assert_eq!(arena.replace(&nodes, "<y />", true).unwrap(), 2);
        assert_eq!(arena.serialize().unwrap(), "<root><y /></root>");
    }

    #[test]
    fn preserves_declarations_cdata_namespaces_and_empty_documents() {
        let xml = "<?xml version='1.0' encoding='utf-8'?><root><x><![CDATA[old]]></x></root>";
        assert_eq!(
            normalize_document(xml).unwrap(),
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><root><x><![CDATA[old]]></x></root>"
        );
        let mut arena = XmlArena::parse(xml, false).unwrap();
        assert_eq!(arena.set("/root/x/text()", "new", 0, false).unwrap(), 1);
        assert_eq!(
            arena.serialize().unwrap(),
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><root><x><![CDATA[new]]></x></root>"
        );

        let mut arena = XmlArena::parse(
            "<root xmlns=\"urn:d\" xmlns:x=\"urn:x\"><x:item x:id=\"old\" /></root>",
            false,
        )
        .unwrap();
        let attributes = selected(&mut arena, "//*[local-name()='item']/@*[local-name()='id']");
        assert_eq!(
            arena
                .set(
                    "//*[local-name()='item']/@*[local-name()='id']",
                    "new",
                    0,
                    false,
                )
                .unwrap(),
            1
        );
        assert_eq!(attributes.len(), 1);
        assert!(arena.serialize().unwrap().contains("x:id=\"new\""));

        let mut arena = XmlArena::parse(
            "<root xmlns=\"urn:d\"><child xmlns=\"\"><x /></child></root>",
            false,
        )
        .unwrap();
        assert_eq!(
            arena.serialize().unwrap(),
            "<root xmlns=\"urn:d\"><child xmlns=\"\"><x /></child></root>"
        );
        assert_eq!(
            normalize_document("<root xmlns=\"urn:d\"><child xmlns=\"\"><x /></child></root>")
                .unwrap(),
            "<root xmlns=\"urn:d\"><child xmlns=\"\"><x /></child></root>"
        );
        assert_eq!(
            selected(
                &mut arena,
                "//*[local-name()='child' and namespace-uri()='']"
            )
            .len(),
            1
        );

        let arena = XmlArena::parse(
            "<root xmlns=\"urn:d\" xmlns:p=\"urn:p\"><p:item xmlns=\"\"><x /></p:item></root>",
            false,
        )
        .unwrap();
        assert_eq!(
            arena.serialize().unwrap(),
            "<root xmlns=\"urn:d\" xmlns:p=\"urn:p\"><p:item xmlns=\"\"><x /></p:item></root>"
        );

        let mut arena = XmlArena::parse("<root><a /></root>", false).unwrap();
        let root = selected(&mut arena, "/root");
        assert_eq!(
            arena
                .add_node(&root, "<b><![CDATA[x<y]]></b>", 0, false)
                .unwrap(),
            1
        );
        assert_eq!(
            arena.serialize().unwrap(),
            "<root><a /><b><![CDATA[x<y]]></b></root>"
        );

        let mut arena = XmlArena::parse("<root><x /></root>", false).unwrap();
        let root = selected(&mut arena, "/root");
        assert_eq!(
            arena
                .add_node(&root, "<?xml version='1.0'?><z />", 0, false)
                .unwrap(),
            1
        );
        assert_eq!(arena.serialize().unwrap(), "<root><x /><z /></root>");

        let mut arena = XmlArena::parse("<root><![CDATA[old]]></root>", false).unwrap();
        assert_eq!(arena.set("/root/text()", "new", 0, false).unwrap(), 1);
        assert_eq!(arena.serialize().unwrap(), "<root><![CDATA[new]]></root>");
        assert_eq!(
            arena.set("/root/text()", "a]]>b", 0, false),
            Err(XmlMutationError::UnsupportedSerialization(
                "CDATA values cannot contain ]]>",
            ))
        );

        let mut arena = XmlArena::parse("<root><?pi old?></root>", false).unwrap();
        assert_eq!(
            arena.set("/root/processing-instruction('pi')", "x?>y", 0, false),
            Err(XmlMutationError::UnsupportedSerialization(
                "processing instruction values cannot contain ?>",
            ))
        );

        assert_eq!(
            normalize_document("<root>  <item/>  </root>").unwrap(),
            "<root><item /></root>"
        );
        assert_eq!(
            normalize_document("<root xml:space=\"preserve\">  <item/>  </root>").unwrap(),
            "<root xml:space=\"preserve\">  <item />  </root>"
        );

        assert!(XmlArena::parse("", false).is_err());
        let mut empty = XmlArena::parse("", true).unwrap();
        let root = selected(&mut empty, "/");
        assert_eq!(
            empty
                .add_node(&root, "<root><child /></root>", 0, false)
                .unwrap(),
            1
        );
        assert_eq!(empty.serialize().unwrap(), "<root><child /></root>");
    }
}
