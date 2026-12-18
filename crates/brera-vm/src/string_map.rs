use brera_core::EraString;
use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::MapAccess, ser::SerializeMap};
use std::{
    collections::HashMap,
    fmt,
    ops::{Index, IndexMut},
    sync::Arc,
};
use sxd_document::dom;
use thiserror::Error;

use crate::{
    xml_query::inner_xml_with_cdata,
    xml_tree::{materialize_cdata, parse_document},
    xpath::Node,
};

pub type StringMaps = IndexMap<EraString, StringMap>;

#[derive(Clone, Debug, Default)]
pub struct StringMap {
    indices: HashMap<Arc<EraString>, usize>,
    entries: Vec<Option<(Arc<EraString>, EraString)>>,
}

impl StringMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.indices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub fn get(&self, key: &EraString) -> Option<&EraString> {
        self.indices
            .get(key)
            .and_then(|&index| self.entries[index].as_ref().map(|(_, value)| value))
    }

    pub fn contains_key(&self, key: &EraString) -> bool {
        self.indices.contains_key(key)
    }

    pub fn insert(&mut self, key: EraString, value: EraString) -> Option<EraString> {
        if let Some(&index) = self.indices.get(&key) {
            return Some(std::mem::replace(
                &mut self.entries[index].as_mut().expect("live entry").1,
                value,
            ));
        }
        let key = Arc::new(key);
        self.indices.insert(key.clone(), self.entries.len());
        self.entries.push(Some((key, value)));
        None
    }

    pub fn remove(&mut self, key: &EraString) -> Option<EraString> {
        let index = self.indices.remove(key)?;
        let (_, value) = self.entries[index].take().expect("live entry");
        if self.entries.len() > 64 && self.indices.len() < self.entries.len() / 2 {
            self.entries.retain(Option::is_some);
            for (index, entry) in self.entries.iter().enumerate() {
                *self
                    .indices
                    .get_mut(&entry.as_ref().expect("live entry").0)
                    .expect("indexed entry") = index;
            }
        }
        Some(value)
    }

    pub fn clear(&mut self) {
        self.indices.clear();
        self.entries.clear();
    }

    pub fn iter(&self) -> impl Iterator<Item = (&EraString, &EraString)> {
        self.entries
            .iter()
            .filter_map(|entry| entry.as_ref().map(|(key, value)| (key.as_ref(), value)))
    }

    pub fn keys(&self) -> impl Iterator<Item = &EraString> {
        self.iter().map(|(key, _)| key)
    }
}

impl PartialEq for StringMap {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len()
            && self
                .iter()
                .all(|(key, value)| other.get(key) == Some(value))
    }
}

impl Eq for StringMap {}

impl Index<&EraString> for StringMap {
    type Output = EraString;
    fn index(&self, key: &EraString) -> &Self::Output {
        self.get(key).expect("map key")
    }
}

impl IndexMut<&EraString> for StringMap {
    fn index_mut(&mut self, key: &EraString) -> &mut Self::Output {
        let index = self.indices[key];
        &mut self.entries[index].as_mut().expect("live entry").1
    }
}

impl FromIterator<(EraString, EraString)> for StringMap {
    fn from_iter<T: IntoIterator<Item = (EraString, EraString)>>(iter: T) -> Self {
        let mut map = Self::new();
        for (key, value) in iter {
            map.insert(key, value);
        }
        map
    }
}

impl Serialize for StringMap {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.len()))?;
        for (key, value) in self.iter() {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for StringMap {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = StringMap;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a string map")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut source: M) -> Result<Self::Value, M::Error> {
                let mut map = StringMap::new();
                while let Some((key, value)) = source.next_entry()? {
                    map.insert(key, value);
                }
                Ok(map)
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MapXmlError {
    #[error("invalid MAP XML: {0}")]
    Invalid(String),
    #[error("MAP XML declarations and DTDs are not supported")]
    UnsupportedDocumentType,
}

pub fn to_xml(maps: &StringMaps, name: &EraString) -> EraString {
    let Some(map) = maps.get(name) else {
        return EraString::new();
    };
    let capacity = map.iter().fold(11_usize, |capacity, (key, value)| {
        capacity
            .saturating_add(key.utf16_len())
            .saturating_add(value.utf16_len())
            .saturating_add(21)
    });
    let mut xml = Vec::with_capacity(capacity);
    xml.extend("<map>".encode_utf16());
    for (key, value) in map.iter() {
        xml.extend("<p><k>".encode_utf16());
        xml.extend(key.to_utf16());
        xml.extend("</k><v>".encode_utf16());
        xml.extend(value.to_utf16());
        xml.extend("</v></p>".encode_utf16());
    }
    xml.extend("</map>".encode_utf16());
    EraString::from_utf16(xml)
}

#[cfg(test)]
fn merge_xml(maps: &mut StringMaps, name: &EraString, xml: &str) -> Result<i64, MapXmlError> {
    let Some(map) = maps.get_mut(name) else {
        return Ok(0);
    };
    let entries = parse_entries(xml)?;
    for (key, value) in entries {
        map.insert(key.into(), value.into());
    }
    Ok(1)
}

pub(crate) fn parse_entries(xml: &str) -> Result<Vec<(String, String)>, MapXmlError> {
    let (package, markers) = parse_document(xml).map_err(|error| match error {
        crate::xml_document::XmlDocumentError::UnsupportedDocumentType => {
            MapXmlError::UnsupportedDocumentType
        }
        crate::xml_document::XmlDocumentError::Invalid(message) => MapXmlError::Invalid(message),
    })?;
    let document = package.as_document();
    let metadata = materialize_cdata(document, markers, true);
    let Some(root) = document
        .root()
        .children()
        .into_iter()
        .find_map(dom::ChildOfRoot::element)
        .filter(|element| schema_element(*element, "map"))
    else {
        return Ok(Vec::new());
    };
    Ok(root
        .children()
        .into_iter()
        .filter_map(|child| child.element())
        .filter(|pair| schema_element(*pair, "p"))
        .filter_map(|pair| {
            let children = pair
                .children()
                .into_iter()
                .filter_map(|child| child.element())
                .collect::<Vec<_>>();
            let keys = children
                .iter()
                .copied()
                .filter(|element| schema_element(*element, "k"))
                .collect::<Vec<_>>();
            let values = children
                .iter()
                .copied()
                .filter(|element| schema_element(*element, "v"))
                .collect::<Vec<_>>();
            if keys.len() != 1 || values.len() != 1 {
                return None;
            }
            let key = Node::Element(keys[0]).string_value();
            let value = inner_xml_with_cdata(values[0], &metadata);
            Some((key, value))
        })
        .collect())
}

fn schema_element(element: dom::Element<'_>, local_name: &str) -> bool {
    element.name().namespace_uri().is_none() && element.name().local_part() == local_name
}

#[cfg(test)]
mod tests {
    use super::{MapXmlError, StringMap, StringMaps, merge_xml, to_xml};
    use brera_core::EraString;
    use indexmap::IndexMap;

    fn maps() -> StringMaps {
        let mut maps = StringMaps::new();
        maps.insert(EraString::from("map"), StringMap::new());
        maps
    }

    #[test]
    fn deletion_preserves_order_and_snapshot_format() {
        let mut map = StringMap::new();
        let mut oracle = IndexMap::new();
        for index in 0..200 {
            let key = EraString::from(index.to_string());
            let value = EraString::from(format!("value-{index}"));
            map.insert(key.clone(), value.clone());
            oracle.insert(key, value);
        }
        for index in (0..175).step_by(2).chain((1..175).step_by(2)) {
            let key = EraString::from(index.to_string());
            assert_eq!(map.remove(&key), oracle.shift_remove(&key));
        }
        for index in [0, 199, 1] {
            let key = EraString::from(index.to_string());
            let value = EraString::from("new");
            assert_eq!(
                map.insert(key.clone(), value.clone()),
                oracle.insert(key, value)
            );
        }
        assert_eq!(
            map.iter().collect::<Vec<_>>(),
            oracle.iter().collect::<Vec<_>>()
        );
        let old = rmp_serde::to_vec(&oracle).unwrap();
        assert_eq!(rmp_serde::to_vec(&map).unwrap(), old);
        let restored: StringMap = rmp_serde::from_slice(&old).unwrap();
        assert_eq!(restored, map);
    }

    #[test]
    fn deserialization_keeps_first_position_of_duplicate_keys() {
        struct DuplicateKeys;
        impl serde::Serialize for DuplicateKeys {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                use serde::ser::SerializeMap;
                let mut map = serializer.serialize_map(Some(3))?;
                for (key, value) in [("a", "old"), ("b", "value"), ("a", "new")] {
                    map.serialize_entry(&EraString::from(key), &EraString::from(value))?;
                }
                map.end()
            }
        }
        let bytes = rmp_serde::to_vec(&DuplicateKeys).unwrap();
        let actual: StringMap = rmp_serde::from_slice(&bytes).unwrap();
        let expected: IndexMap<EraString, EraString> = rmp_serde::from_slice(&bytes).unwrap();
        assert_eq!(
            actual.iter().collect::<Vec<_>>(),
            expected.iter().collect::<Vec<_>>()
        );
    }

    #[test]
    fn serializes_without_escaping_like_emuee() {
        let mut maps = maps();
        maps.get_mut(&EraString::from("map"))
            .unwrap()
            .insert(EraString::from("a&b"), EraString::from("<value>"));
        assert_eq!(
            to_xml(&maps, &EraString::from("map")),
            EraString::from("<map><p><k>a&b</k><v><value></v></p></map>")
        );
        assert_eq!(to_xml(&maps, &EraString::from("missing")), EraString::new());
    }

    #[test]
    fn xml_serialization_keeps_raw_utf16_entries() {
        let mut maps = maps();
        let key = EraString::from_utf16([0xd800]);
        let value = EraString::from_utf16([0xd801]);
        maps.get_mut(&EraString::from("map"))
            .unwrap()
            .insert(key, value);
        let xml = to_xml(&maps, &EraString::from("map"));
        assert_eq!(
            xml.to_utf16(),
            "<map><p><k>"
                .encode_utf16()
                .chain([0xd800])
                .chain("</k><v>".encode_utf16())
                .chain([0xd801])
                .chain("</v></p></map>".encode_utf16())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn merges_inner_text_and_inner_xml() {
        let mut maps = maps();
        maps.get_mut(&EraString::from("map"))
            .unwrap()
            .insert(EraString::from("kept"), EraString::from("old"));
        assert_eq!(
            merge_xml(
                &mut maps,
                &EraString::from("map"),
                "<map><p><k>a&amp;<b>c</b>d</k><v>x<b q='1'>y&amp;z</b>q</v></p></map>"
            ),
            Ok(1)
        );
        let map = maps.get(&EraString::from("map")).unwrap();
        assert_eq!(
            map.get(&EraString::from("kept")),
            Some(&EraString::from("old"))
        );
        assert_eq!(
            map.get(&EraString::from("a&cd")),
            Some(&EraString::from("x<b q=\"1\">y&amp;z</b>q"))
        );
    }

    #[test]
    fn preserves_cdata_comments_processing_instructions_and_empty_elements() {
        let mut maps = maps();
        assert_eq!(
            merge_xml(
                &mut maps,
                &EraString::from("map"),
                "<map><p><k><![CDATA[a<b]]></k><v><x/><!-- c --><![CDATA[x<y]]><?pi q?></v></p></map>"
            ),
            Ok(1)
        );
        assert_eq!(
            maps[&EraString::from("map")].get(&EraString::from("a<b")),
            Some(&EraString::from("<x /><!-- c --><![CDATA[x<y]]><?pi q?>"))
        );
    }

    #[test]
    fn ignores_namespace_qualified_schema_nodes() {
        let mut maps = maps();
        assert_eq!(
            merge_xml(
                &mut maps,
                &EraString::from("map"),
                "<map xmlns='urn:x'><p><k>a</k><v>b</v></p></map>"
            ),
            Ok(1)
        );
        assert!(maps[&EraString::from("map")].is_empty());
    }

    #[test]
    fn materializes_inherited_namespaces_in_values() {
        let mut maps = maps();
        assert_eq!(
            merge_xml(
                &mut maps,
                &EraString::from("map"),
                "<map xmlns:x='urn:x'><p><k>a</k><v><x:item><x:child /></x:item></v></p></map>"
            ),
            Ok(1)
        );
        assert_eq!(
            maps[&EraString::from("map")][&EraString::from("a")],
            EraString::from("<x:item xmlns:x=\"urn:x\"><x:child /></x:item>")
        );
    }

    #[test]
    fn prunes_xml_whitespace_but_honors_xml_space() {
        let mut maps = maps();
        assert_eq!(
            merge_xml(
                &mut maps,
                &EraString::from("map"),
                "<map><p><k> </k><v>  <x/>  </v></p><p><k>keep</k><v xml:space='preserve'>  <x/>  </v></p><p><k>&#160;</k><v>&#12288;</v></p></map>"
            ),
            Ok(1)
        );
        assert_eq!(
            maps[&EraString::from("map")][&EraString::from("")],
            EraString::from("<x />")
        );
        assert_eq!(
            maps[&EraString::from("map")][&EraString::from("keep")],
            EraString::from("  <x />  ")
        );
        assert_eq!(
            maps[&EraString::from("map")][&EraString::from("\u{a0}")],
            EraString::from("\u{3000}")
        );
    }

    #[test]
    fn skips_pairs_without_exactly_one_key_and_value() {
        let mut maps = maps();
        assert_eq!(
            merge_xml(
                &mut maps,
                &EraString::from("map"),
                "<map><p><k>missing</k></p><p><k>duplicate</k><v>1</v><v>2</v></p><p><k>ok</k><v>3</v></p></map>"
            ),
            Ok(1)
        );
        assert_eq!(maps[&EraString::from("map")].len(), 1);
        assert_eq!(
            maps[&EraString::from("map")].get(&EraString::from("ok")),
            Some(&EraString::from("3"))
        );
    }

    #[test]
    fn ignores_nodes_outside_selected_keys_and_values() {
        let mut maps = maps();
        for xml in [
            "<root><p><k>ignored</k><v>value</v></p><![CDATA[x]]>&amp;</root>",
            "<map>text&amp;<![CDATA[x]]><extra><p><k>ignored</k><v>value</v></p></extra></map>",
        ] {
            assert_eq!(merge_xml(&mut maps, &EraString::from("map"), xml), Ok(1));
            assert!(maps[&EraString::from("map")].is_empty());
        }
        assert_eq!(
            merge_xml(
                &mut maps,
                &EraString::from("map"),
                "<map><p>text&amp;<![CDATA[x]]><extra/><extra>ignored</extra><k>key</k><v>value</v></p></map>"
            ),
            Ok(1)
        );
        assert_eq!(
            maps[&EraString::from("map")][&EraString::from("key")],
            EraString::from("value")
        );
    }

    #[test]
    fn rejects_cdata_outside_root_and_multiple_roots_without_mutation() {
        let mut maps = maps();
        maps[&EraString::from("map")].insert(EraString::from("kept"), EraString::from("old"));
        for xml in [
            "<![CDATA[x]]><map/>",
            "<map/><![CDATA[x]]>",
            "<map/><root/>",
        ] {
            assert!(matches!(
                merge_xml(&mut maps, &EraString::from("map"), xml),
                Err(MapXmlError::Invalid(_))
            ));
            assert_eq!(
                maps[&EraString::from("map")].get(&EraString::from("kept")),
                Some(&EraString::from("old"))
            );
            assert_eq!(
                maps[&EraString::from("map")].get(&EraString::from("ok")),
                None
            );
        }
    }

    #[test]
    fn missing_map_does_not_parse_xml() {
        let mut maps = maps();
        assert_eq!(
            merge_xml(&mut maps, &EraString::from("missing"), "<broken"),
            Ok(0)
        );
    }

    #[test]
    fn rejects_invalid_xml_and_document_types() {
        let mut maps = maps();
        assert!(matches!(
            merge_xml(&mut maps, &EraString::from("map"), "<map><p></map>"),
            Err(MapXmlError::Invalid(_))
        ));
        assert_eq!(
            merge_xml(
                &mut maps,
                &EraString::from("map"),
                "<!DOCTYPE map [<!ENTITY x \"value\">]><map><p><k>&x;</k><v>v</v></p></map>"
            ),
            Err(MapXmlError::UnsupportedDocumentType)
        );
    }
}
