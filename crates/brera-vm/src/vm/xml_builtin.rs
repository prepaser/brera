use super::persistence::{
    MAX_SNAPSHOT_XML_BYTES, MAX_SNAPSHOT_XML_DOCUMENTS, MAX_SNAPSHOT_XML_RETIRED_BYTES,
    xml_snapshot_bytes_after_replace,
};
use super::*;
use crate::{
    xml_arena::{is_simple_path, simple_namespace_path},
    xml_query::validate_selection,
    xml_tree::parse_document_with_empty,
};
use brera_core::EraString;

const MAX_XML_QUERY_CACHE_ENTRIES: usize = 16;

pub(super) fn strict_xml_text(value: &Value) -> Result<String, &'static str> {
    match value {
        Value::Text(value) => value
            .as_str()
            .map(str::to_owned)
            .ok_or("XML contains an invalid UTF-16 sequence"),
        value => Ok(value.as_string()),
    }
}

pub(super) fn xml_operand_may_mutate(code: &ExprCode) -> bool {
    !matches!(
        code.as_slice(),
        [ExprOp::Int(_) | ExprOp::String(_) | ExprOp::LiteralString(_)]
    )
}

pub(super) enum XmlMutationOutcome {
    Complete(i64),
    Writeback {
        target: Option<VariableTarget>,
        location: VariableLocation,
        updated: String,
        count: i64,
        consumed_arena_bytes: usize,
    },
}

impl Vm {
    pub(super) fn rebuild_xml_cleanup_pending(&mut self) {
        self.xml_cleanup_pending.clear();
        for (name, id) in &self.data.xml_document_ids {
            self.xml_cleanup_pending.insert(*id, name.clone());
        }
        for (id, (name, _)) in &self.data.xml_retired_documents {
            if self.data.xml_arenas.contains_key(id) {
                self.xml_cleanup_pending.insert(*id, name.clone());
            }
        }
    }

    fn cache_xml_arena(&mut self, name: EraString, arena: XmlArena) {
        if let Some(index) = self
            .xml_query_cache
            .iter()
            .position(|(cached, _, _)| cached == &name)
        {
            let cached = self.xml_query_cache.remove(index);
            if cached.1.shares_storage_with(&arena) {
                self.xml_query_cache.push((cached.0, arena, cached.2));
                return;
            }
        }
        let arena_bytes = arena.estimated_serialized_bytes();
        let bytes = arena_bytes.saturating_add(name.utf16_len().saturating_mul(2));
        if bytes > MAX_SNAPSHOT_XML_BYTES {
            return;
        }
        let mut cached_bytes =
            self.xml_query_cache
                .iter()
                .fold(0_usize, |total, (name, _, size)| {
                    total
                        .saturating_add(*size)
                        .saturating_add(name.utf16_len().saturating_mul(2))
                });
        while !self.xml_query_cache.is_empty()
            && (self.xml_query_cache.len() >= MAX_XML_QUERY_CACHE_ENTRIES
                || cached_bytes.saturating_add(bytes) > MAX_SNAPSHOT_XML_BYTES)
        {
            let (name, _, removed) = self.xml_query_cache.remove(0);
            cached_bytes = cached_bytes
                .saturating_sub(removed)
                .saturating_sub(name.utf16_len().saturating_mul(2));
        }
        self.xml_query_cache.push((name, arena, arena_bytes));
    }

    fn insert_xml_arena(&mut self, identity: &XmlDocumentIdentity, arena: XmlArena) {
        self.xml_cleanup_pending
            .insert(identity.id, identity.name.clone());
        self.data.xml_arenas.insert(identity.id, arena);
    }

    fn xml_arena_fault(&self, error: XmlMutationError, code: &str, span: Span) -> VmEvent {
        let code = match &error {
            XmlMutationError::Document(XmlDocumentError::UnsupportedDocumentType) => "E_XML_DTD",
            XmlMutationError::NotNodeSet => "E_XML_XPATH_NODESET",
            XmlMutationError::UnsupportedSerialization(_) => "E_XML_SERIALIZE",
            _ => code,
        };
        let message = error.to_string();
        self.fault(code, &message, span)
    }

    fn xml_query_fault(&self, error: XmlQueryError, operation: &str, span: Span) -> VmEvent {
        let (code, message) = match error {
            XmlQueryError::Document(XmlDocumentError::UnsupportedDocumentType) => (
                "E_XML_DTD",
                format!("{operation} does not support document types or custom entities"),
            ),
            XmlQueryError::Document(XmlDocumentError::Invalid(message)) => ("E_XML_PARSE", message),
            XmlQueryError::Path(message) => ("E_XML_XPATH", message),
            XmlQueryError::NotNodeSet => (
                "E_XML_XPATH_NODESET",
                format!("{operation} XPath must evaluate to a node set"),
            ),
        };
        self.fault(code, &message, span)
    }

    pub(super) fn preflight_xml_source(
        &self,
        by_name: bool,
        source: &Value,
        operation: &str,
        span: Span,
    ) -> Result<(), VmEvent> {
        if by_name || matches!(source, Value::Int(_)) {
            return Ok(());
        }
        let xml =
            strict_xml_text(source).map_err(|message| self.fault("E_XML_PARSE", message, span))?;
        parse_document_with_empty(&xml, false)
            .map(|_| ())
            .map_err(|error| self.xml_query_fault(XmlQueryError::Document(error), operation, span))
    }

    pub(super) fn preflight_xml_path(
        &self,
        by_name: bool,
        source: &Value,
        source_identity: Option<&XmlDocumentIdentity>,
        path: &str,
        operation: &str,
        span: Span,
    ) -> Result<(), VmEvent> {
        if path == "/" || is_simple_path(path) || simple_namespace_path(path).is_some() {
            return Ok(());
        }
        let stored = by_name || matches!(source, Value::Int(_));
        let result = if stored {
            if let Some(arena) =
                source_identity.and_then(|identity| self.data.xml_arenas.get(&identity.id))
            {
                arena.validate_query(path)
            } else {
                let xml = source_identity
                    .and_then(|identity| self.xml_arena_cache(identity))
                    .or_else(|| {
                        self.data
                            .xml_documents
                            .get(&source.as_era_string())
                            .cloned()
                    });
                let Some(xml) = xml else {
                    return Ok(());
                };
                validate_selection(&xml, path, true)
            }
        } else {
            let xml = strict_xml_text(source)
                .map_err(|message| self.fault("E_XML_PARSE", message, span))?;
            validate_selection(&xml, path, false)
        };
        result.map_err(|error| self.xml_query_fault(error, operation, span))
    }

    fn xml_arena_cache(&self, identity: &XmlDocumentIdentity) -> Option<String> {
        if self.data.xml_document_ids.get(&identity.name) == Some(&identity.id) {
            return self.data.xml_documents.get(&identity.name).cloned();
        }
        self.data
            .xml_retired_documents
            .get(&identity.id)
            .filter(|(name, _)| name == &identity.name)
            .map(|(_, xml)| xml.clone())
    }

    fn xml_retained_bytes(&self, exclude: Option<u64>) -> Option<usize> {
        let pending =
            super::persistence::live_pending_xml_arena_bytes(&self.pending_expressions).ok()?;
        let total = pending.checked_add(self.live_active_xml_arena_bytes()?)?;
        self.data
            .xml_arenas
            .iter()
            .filter(|(id, _)| Some(**id) != exclude)
            .try_fold(total, |total, (_, arena)| {
                total.checked_add(arena.estimated_serialized_bytes())
            })
    }

    fn xml_arena_total(&self, arena: &XmlArena, exclude: Option<u64>) -> Option<usize> {
        self.xml_retained_bytes(exclude)?
            .checked_add(arena.estimated_serialized_bytes())
    }

    fn admit_xml_selection(&self, selection: &XmlSelection, span: Span) -> Result<(), VmEvent> {
        let retained = self
            .xml_retained_bytes(None)
            .and_then(|bytes| bytes.checked_add(selection.retained_bytes()?));
        if retained.is_none_or(|bytes| {
            bytes > MAX_SNAPSHOT_XML_BYTES.saturating_add(MAX_SNAPSHOT_XML_RETIRED_BYTES)
        }) {
            return Err(self.fault(
                "E_XML_LIMIT",
                "XML selection exceeds the snapshot limit",
                span,
            ));
        }
        Ok(())
    }

    fn ensure_xml_arena(&mut self, identity: &XmlDocumentIdentity) -> Result<(), XmlMutationError> {
        if self.data.xml_arenas.contains_key(&identity.id) {
            return Ok(());
        }
        let cached = if self.data.xml_document_ids.get(&identity.name) == Some(&identity.id) {
            self.xml_query_cache
                .iter()
                .position(|(name, _, _)| name == &identity.name)
        } else {
            None
        };
        let (arena, arena_bytes) = if let Some(index) = cached {
            let (name, arena, bytes) = self.xml_query_cache.remove(index);
            self.xml_query_cache.push((name, arena.clone(), bytes));
            (arena, bytes)
        } else {
            let xml = self.xml_arena_cache(identity).ok_or_else(|| {
                XmlMutationError::Parse("XML document identity is unavailable".into())
            })?;
            let arena = XmlArena::parse(&xml, true)?;
            let bytes = arena.estimated_serialized_bytes();
            (arena, bytes)
        };
        if arena_bytes > MAX_SNAPSHOT_XML_BYTES {
            return Err(XmlMutationError::UnsupportedSerialization(
                "XML document exceeds the snapshot limit",
            ));
        }
        let total = self
            .xml_retained_bytes(None)
            .and_then(|bytes| bytes.checked_add(arena_bytes));
        if total.is_none_or(|bytes| {
            bytes > MAX_SNAPSHOT_XML_BYTES.saturating_add(MAX_SNAPSHOT_XML_RETIRED_BYTES)
        }) {
            return Err(XmlMutationError::UnsupportedSerialization(
                "XML document arena exceeds the snapshot limit",
            ));
        }
        self.insert_xml_arena(identity, arena);
        Ok(())
    }

    pub(super) fn capture_xml_selection(
        &mut self,
        by_name: bool,
        source: &Value,
        source_identity: Option<&XmlDocumentIdentity>,
        path: &str,
        span: Span,
    ) -> Result<XmlSelection, VmEvent> {
        let stored = by_name || matches!(source, Value::Int(_));
        if stored {
            let Some(identity) = source_identity else {
                return Err(self.fault(
                    "E_XML_XPATH",
                    "XML document identity is unavailable",
                    span,
                ));
            };
            self.ensure_xml_arena(identity)
                .map_err(|error| self.xml_arena_fault(error, "E_XML_PARSE", span))?;
            let Some(mut arena) = self.data.xml_arenas.get(&identity.id).cloned() else {
                return Err(self.fault("E_XML_PARSE", "XML document arena is unavailable", span));
            };
            let previous_targets = arena.namespace_target_count();
            let selected = arena.select(path);
            let nodes =
                selected.map_err(|error| self.xml_arena_fault(error, "E_XML_XPATH", span))?;
            if arena.namespace_target_count() != previous_targets
                && self
                    .xml_arena_total(&arena, Some(identity.id))
                    .is_none_or(|bytes| {
                        bytes
                            > MAX_SNAPSHOT_XML_BYTES.saturating_add(MAX_SNAPSHOT_XML_RETIRED_BYTES)
                    })
            {
                return Err(self.fault(
                    "E_XML_LIMIT",
                    "XML document arena exceeds the snapshot limit",
                    span,
                ));
            }
            self.insert_xml_arena(identity, arena);
            let selection = XmlSelection {
                nodes,
                suffix: String::new(),
                guard_revision: None,
                local_arena: None,
            };
            self.admit_xml_selection(&selection, span)?;
            Ok(selection)
        } else {
            let xml = strict_xml_text(source)
                .map_err(|message| self.fault("E_XML_PARSE", message, span))?;
            let mut arena = XmlArena::parse(&xml, false)
                .map_err(|error| self.xml_arena_fault(error, "E_XML_PARSE", span))?;
            let nodes = arena
                .select(path)
                .map_err(|error| self.xml_arena_fault(error, "E_XML_XPATH", span))?;
            if self.xml_arena_total(&arena, None).is_none_or(|bytes| {
                bytes > MAX_SNAPSHOT_XML_BYTES.saturating_add(MAX_SNAPSHOT_XML_RETIRED_BYTES)
            }) {
                return Err(self.fault(
                    "E_XML_LIMIT",
                    "XML document arena exceeds the snapshot limit",
                    span,
                ));
            }
            let selection = XmlSelection {
                nodes,
                suffix: String::new(),
                guard_revision: None,
                local_arena: Some(arena),
            };
            self.admit_xml_selection(&selection, span)?;
            Ok(selection)
        }
    }

    pub(super) fn capture_xpath_prefix(
        &mut self,
        by_name: bool,
        source: &Value,
        identity: Option<&XmlDocumentIdentity>,
        path: &str,
        span: Span,
    ) -> Result<Option<XmlSelection>, VmEvent> {
        if !(by_name || matches!(source, Value::Int(_))) {
            return Ok(None);
        }
        let selection = if let Some((prefix, suffix)) = crate::xml_query::eager_xpath_prefix(path) {
            let mut selection =
                self.capture_xml_selection(by_name, source, identity, prefix, span)?;
            selection.suffix = suffix.into();
            selection
        } else if crate::xml_query::known_live_xpath(path) {
            return Ok(None);
        } else {
            let identity = identity.ok_or_else(|| {
                self.fault("E_XML_XPATH", "XML document identity is unavailable", span)
            })?;
            self.ensure_xml_arena(identity)
                .map_err(|error| self.xml_arena_fault(error, "E_XML_PARSE", span))?;
            let revision = self
                .data
                .xml_arenas
                .get(&identity.id)
                .ok_or_else(|| {
                    self.fault("E_XML_PARSE", "XML document arena is unavailable", span)
                })?
                .revision();
            XmlSelection {
                nodes: Vec::new(),
                suffix: String::new(),
                guard_revision: Some(revision),
                local_arena: None,
            }
        };
        self.admit_xml_selection(&selection, span)?;
        Ok(Some(selection))
    }

    fn check_xpath_guard(
        &self,
        selection: &XmlSelection,
        identity: Option<&XmlDocumentIdentity>,
        span: Span,
    ) -> Result<bool, VmEvent> {
        let Some(revision) = selection.guard_revision else {
            return Ok(false);
        };
        let current = identity.and_then(|identity| self.data.xml_arenas.get(&identity.id));
        if current.is_none_or(|arena| arena.revision() != revision) {
            return Err(self.fault(
                "E_XML_REENTRANT",
                "XPath selection cannot be resumed after a reentrant XML mutation",
                span,
            ));
        }
        Ok(true)
    }

    pub(super) fn complete_xml_mutation(
        &mut self,
        machine: &mut ExpressionMachine,
        outcome: XmlMutationOutcome,
        span: Span,
    ) -> Result<(), VmEvent> {
        let XmlMutationOutcome::Writeback {
            target,
            location,
            updated,
            count,
            consumed_arena_bytes,
        } = outcome
        else {
            let XmlMutationOutcome::Complete(count) = outcome else {
                unreachable!()
            };
            return machine
                .push_value(Value::Int(count))
                .map_err(|message| self.fault("E_EXPR_STATE", message, span));
        };
        if let Some(target) = target {
            if let Some(index) = target.indices.first().cloned() {
                let popped = self
                    .active_receivers
                    .last()
                    .and_then(|slot| slot.as_ref().map_or(Some(0), |active| active.xml_bytes))
                    .and_then(|bytes| bytes.checked_sub(machine.xml_retained_bytes()?));
                let consumed = match popped {
                    Some(0) => 0,
                    Some(bytes) if bytes == consumed_arena_bytes => bytes,
                    _ => {
                        return Err(self.fault(
                            "E_XML_LIMIT",
                            "XML arena accounting is inconsistent",
                            span,
                        ));
                    }
                };
                let total = self
                    .xml_retained_bytes(None)
                    .and_then(|bytes| bytes.checked_sub(consumed))
                    .and_then(|bytes| bytes.checked_add(updated.len()));
                if total.is_none_or(|bytes| {
                    bytes > MAX_SNAPSHOT_XML_BYTES.saturating_add(MAX_SNAPSHOT_XML_RETIRED_BYTES)
                }) {
                    return Err(self.fault(
                        "E_XML_LIMIT",
                        "XML writeback exceeds the snapshot limit",
                        span,
                    ));
                }
                machine.push(
                    index,
                    ExpressionSink::XmlWriteback {
                        target,
                        next: 1,
                        values: Vec::new(),
                        updated,
                        count,
                    },
                );
                return Ok(());
            }
            let variable = self.resolve_reference_checked(target.variable, span)?;
            self.set_checked(variable, Vec::new(), Value::String(updated), span)?;
        } else {
            self.set_checked(
                location.variable,
                location.indices,
                Value::String(updated),
                span,
            )?;
        }
        machine
            .push_value(Value::Int(count))
            .map_err(|message| self.fault("E_EXPR_STATE", message, span))
    }

    fn commit_xml_arena(
        &mut self,
        identity: &XmlDocumentIdentity,
        mut arena: XmlArena,
        span: Span,
    ) -> Result<(), VmEvent> {
        if self
            .data
            .xml_arenas
            .get(&identity.id)
            .is_some_and(|current| current.shares_storage_with(&arena))
        {
            return Ok(());
        }
        let changed = self
            .data
            .xml_arenas
            .get(&identity.id)
            .is_none_or(|current| current != &arena);
        let updated = arena
            .serialize()
            .map_err(|error| self.xml_arena_fault(error, "E_XML_SERIALIZE", span))?;
        if updated.len() > MAX_SNAPSHOT_XML_BYTES {
            return Err(self.fault(
                "E_XML_LIMIT",
                "XML document exceeds the snapshot limit",
                span,
            ));
        }
        let arena_bytes = self.xml_arena_total(&arena, Some(identity.id));
        if arena_bytes.is_none_or(|bytes| {
            bytes > MAX_SNAPSHOT_XML_BYTES.saturating_add(MAX_SNAPSHOT_XML_RETIRED_BYTES)
        }) {
            return Err(self.fault(
                "E_XML_LIMIT",
                "XML document arena exceeds the snapshot limit",
                span,
            ));
        }
        if self.data.xml_document_ids.get(&identity.name) == Some(&identity.id) {
            let Some(bytes) = xml_snapshot_bytes_after_replace(
                &self.data.xml_documents,
                &identity.name,
                &updated,
            ) else {
                return Err(self.fault(
                    "E_XML_LIMIT",
                    "XML document exceeds the snapshot limit",
                    span,
                ));
            };
            if bytes > MAX_SNAPSHOT_XML_BYTES {
                return Err(self.fault(
                    "E_XML_LIMIT",
                    "XML document exceeds the snapshot limit",
                    span,
                ));
            }
            self.xml_query_cache
                .retain(|(name, _, _)| name != &identity.name);
            self.data
                .xml_documents
                .insert(identity.name.clone(), updated);
        } else {
            let Some((retired_name, retired_xml)) =
                self.data.xml_retired_documents.get(&identity.id).cloned()
            else {
                return Err(self.fault(
                    "E_XML_PARSE",
                    "XML document identity is unavailable",
                    span,
                ));
            };
            if retired_name != identity.name {
                return Err(self.fault("E_XML_PARSE", "XML document identity is invalid", span));
            }
            let Some(total) = super::persistence::xml_retired_documents_snapshot_bytes(
                &self.data.xml_retired_documents,
            ) else {
                return Err(self.fault(
                    "E_XML_LIMIT",
                    "XML document archive exceeds the snapshot limit",
                    span,
                ));
            };
            let old = std::mem::size_of::<u64>()
                .checked_add(retired_name.utf16_len().saturating_mul(2))
                .and_then(|bytes| bytes.checked_add(retired_xml.len()))
                .unwrap_or(usize::MAX);
            let new = std::mem::size_of::<u64>()
                .checked_add(identity.name.utf16_len().saturating_mul(2))
                .and_then(|bytes| bytes.checked_add(updated.len()))
                .unwrap_or(usize::MAX);
            let Some(total) = total
                .checked_sub(old)
                .and_then(|bytes| bytes.checked_add(new))
            else {
                return Err(self.fault(
                    "E_XML_LIMIT",
                    "XML document archive exceeds the snapshot limit",
                    span,
                ));
            };
            if total > super::persistence::MAX_SNAPSHOT_XML_RETIRED_BYTES {
                return Err(self.fault(
                    "E_XML_LIMIT",
                    "XML document archive exceeds the snapshot limit",
                    span,
                ));
            }
            self.data
                .xml_retired_documents
                .insert(identity.id, (identity.name.clone(), updated));
        }
        if self.data.xml_document_ids.get(&identity.name) == Some(&identity.id)
            && arena.requires_live_state()
        {
            self.xml_live_arenas.insert(identity.id);
        } else {
            self.xml_live_arenas.remove(&identity.id);
        }
        if changed {
            arena.mark_mutated();
        }
        self.insert_xml_arena(identity, arena);
        Ok(())
    }

    fn mutate_xml_named<F>(
        &mut self,
        identity: &XmlDocumentIdentity,
        span: Span,
        operation: &str,
        mutate: F,
    ) -> Result<i64, VmEvent>
    where
        F: FnOnce(&mut XmlArena) -> Result<i64, XmlMutationError>,
    {
        self.ensure_xml_arena(identity)
            .map_err(|error| self.xml_arena_fault(error, "E_XML_PARSE", span))?;
        let Some(current) = self.data.xml_arenas.get(&identity.id).cloned() else {
            return Ok(-1);
        };
        let mut candidate = current;
        let count = mutate(&mut candidate)
            .map_err(|error| self.xml_mutation_fault(error, operation, span))?;
        if count > 0 {
            self.commit_xml_arena(identity, candidate, span)?;
        }
        Ok(count)
    }

    fn xml_mutation_fault(&self, error: XmlMutationError, operation: &str, span: Span) -> VmEvent {
        let (code, message) = match error {
            XmlMutationError::Document(XmlDocumentError::UnsupportedDocumentType) => (
                "E_XML_DTD",
                format!("{operation} does not support document types or custom entities"),
            ),
            XmlMutationError::Document(XmlDocumentError::Invalid(message))
            | XmlMutationError::Parse(message) => ("E_XML_PARSE", message),
            XmlMutationError::Path(message) => ("E_XML_XPATH", message),
            XmlMutationError::NotNodeSet => (
                "E_XML_XPATH_NODESET",
                format!("{operation} XPath must evaluate to a node set"),
            ),
            XmlMutationError::UnsupportedSerialization(message) => {
                ("E_XML_SERIALIZE", message.into())
            }
            XmlMutationError::InvalidValueTarget
            | XmlMutationError::InvalidInnerXmlTarget
            | XmlMutationError::InvalidInsertTarget
            | XmlMutationError::InvalidRemoveTarget => (
                match operation {
                    "XML_SET" => "E_XML_SET_TARGET",
                    "XML_ADD" => "E_XML_ADD_TARGET",
                    "XML_REMOVE" => "E_XML_REMOVE_TARGET",
                    _ => "E_XML_REPLACE_TARGET",
                },
                format!("{operation} selected an invalid target"),
            ),
        };
        self.fault(code, &message, span)
    }

    fn mutate_xml_local<F>(
        &mut self,
        mut selection: XmlSelection,
        span: Span,
        operation: &str,
        mutate: F,
    ) -> Result<(XmlSelection, String, i64), VmEvent>
    where
        F: FnOnce(&mut XmlArena, &[XmlNodeId]) -> Result<i64, XmlMutationError>,
    {
        let Some(mut arena) = selection.local_arena.take() else {
            return Err(self.fault("E_XML_PARSE", "XML source arena is unavailable", span));
        };
        let count = mutate(&mut arena, &selection.nodes)
            .map_err(|error| self.xml_mutation_fault(error, operation, span))?;
        let updated = arena
            .serialize()
            .map_err(|error| self.xml_arena_fault(error, "E_XML_SERIALIZE", span))?;
        if updated.len() > MAX_SNAPSHOT_XML_BYTES {
            return Err(self.fault(
                "E_XML_LIMIT",
                "XML document exceeds the snapshot limit",
                span,
            ));
        }
        selection.local_arena = Some(arena);
        Ok((selection, updated, count))
    }

    fn next_xml_document_id(&mut self) -> u64 {
        loop {
            let id = self.data.xml_document_next_id.max(1);
            self.data.xml_document_next_id = id.wrapping_add(1).max(1);
            if !self
                .data
                .xml_document_ids
                .values()
                .any(|current| *current == id)
                && !self.data.xml_retired_documents.contains_key(&id)
            {
                return id;
            }
        }
    }

    pub(super) fn xml_current_identity(&mut self, name: &EraString) -> Option<XmlDocumentIdentity> {
        if !self.data.xml_documents.contains_key(name) {
            return None;
        }
        let id = self
            .data
            .xml_document_ids
            .get(name)
            .copied()
            .filter(|id| *id != 0)
            .unwrap_or_else(|| {
                let id = self.next_xml_document_id();
                self.data.xml_document_ids.insert(name.clone(), id);
                self.xml_cleanup_pending.insert(id, name.clone());
                id
            });
        Some(XmlDocumentIdentity {
            name: name.clone(),
            id,
        })
    }

    pub(super) fn replace_xml_document(&mut self, name: EraString, xml: String) {
        self.xml_query_cache
            .retain(|(cached, _, _)| cached != &name);
        if let Some(id) = self.data.xml_document_ids.shift_remove(&name) {
            self.xml_live_arenas.remove(&id);
            self.data.xml_arenas.remove(&id);
            self.xml_cleanup_pending.remove(&id);
        }
        self.data.xml_documents.insert(name, xml);
    }

    pub(super) fn xml_source_document(
        &mut self,
        name: &EraString,
        identity: Option<&XmlDocumentIdentity>,
    ) -> Option<String> {
        if let Some(identity) = identity {
            if &identity.name != name {
                return None;
            }
            if self.data.xml_document_ids.get(name) == Some(&identity.id) {
                if let Some(arena) = self.data.xml_arenas.get(&identity.id) {
                    return arena.serialize().ok();
                }
                return self.data.xml_documents.get(name).cloned();
            }
            if let Some(arena) = self.data.xml_arenas.get(&identity.id) {
                return arena.serialize().ok();
            }
            return self
                .data
                .xml_retired_documents
                .get(&identity.id)
                .filter(|(retired_name, _)| retired_name == name)
                .map(|(_, xml)| xml.clone());
        }
        self.data.xml_documents.get(name).cloned()
    }

    pub(super) fn can_retire_xml_documents(
        &self,
        names: impl IntoIterator<Item = EraString>,
    ) -> bool {
        let mut seen = std::collections::HashSet::new();
        let mut count = self.data.xml_retired_documents.len();
        let mut bytes = match super::persistence::xml_retired_documents_snapshot_bytes(
            &self.data.xml_retired_documents,
        ) {
            Some(bytes) => bytes,
            None => return false,
        };
        for name in names {
            let Some(xml) = self.data.xml_documents.get(&name) else {
                continue;
            };
            let Some(id) = self
                .data
                .xml_document_ids
                .get(&name)
                .copied()
                .filter(|id| *id != 0)
            else {
                continue;
            };
            if !seen.insert(id) {
                continue;
            }
            let old = self
                .data
                .xml_retired_documents
                .get(&id)
                .map(|(old_name, old_xml)| {
                    std::mem::size_of::<u64>()
                        .checked_add(old_name.utf16_len().saturating_mul(2))
                        .and_then(|bytes| bytes.checked_add(old_xml.len()))
                        .unwrap_or(usize::MAX)
                });
            let new = std::mem::size_of::<u64>()
                .checked_add(name.utf16_len().saturating_mul(2))
                .and_then(|bytes| bytes.checked_add(xml.len()))
                .unwrap_or(usize::MAX);
            let Some(next_bytes) = bytes
                .checked_sub(old.unwrap_or(0))
                .and_then(|bytes| bytes.checked_add(new))
            else {
                return false;
            };
            bytes = next_bytes;
            if old.is_none() {
                count = count.saturating_add(1);
            }
        }
        count <= super::persistence::MAX_SNAPSHOT_XML_RETIRED_DOCUMENTS
            && bytes <= super::persistence::MAX_SNAPSHOT_XML_RETIRED_BYTES
    }

    fn can_retire_xml_document(&self, name: &EraString) -> bool {
        self.can_retire_xml_documents(std::iter::once(name.clone()))
    }

    pub(super) fn retire_xml_document(&mut self, name: &EraString) -> bool {
        self.xml_query_cache.retain(|(cached, _, _)| cached != name);
        if !self.data.xml_documents.contains_key(name) {
            if let Some(id) = self.data.xml_document_ids.shift_remove(name) {
                self.xml_live_arenas.remove(&id);
                self.data.xml_arenas.remove(&id);
                self.xml_cleanup_pending.remove(&id);
            }
            return true;
        }
        let Some(id) = self
            .data
            .xml_document_ids
            .get(name)
            .copied()
            .filter(|id| *id != 0)
        else {
            self.data.xml_documents.shift_remove(name);
            self.data.xml_document_ids.shift_remove(name);
            return true;
        };
        if !self.can_retire_xml_document(name) {
            return false;
        }
        let xml = self.data.xml_documents.shift_remove(name).unwrap();
        self.data.xml_document_ids.shift_remove(name);
        self.xml_live_arenas.remove(&id);
        self.xml_cleanup_pending.insert(id, name.clone());
        self.data
            .xml_retired_documents
            .insert(id, (name.clone(), xml));
        true
    }

    pub(super) fn prune_xml_retired_documents(&mut self) {
        if self.xml_cleanup_pending.is_empty() && self.data.xml_retired_documents.is_empty() {
            return;
        }
        let references = self.referenced_xml_document_ids();
        if self.xml_cleanup_pending.keys().any(|id| {
            self.data
                .xml_arenas
                .get(id)
                .is_some_and(XmlArena::needs_pruning)
        }) {
            let pinned = self.referenced_xml_node_ids();
            for id in self.xml_cleanup_pending.keys() {
                if let Some(arena) = self.data.xml_arenas.get_mut(id)
                    && arena.needs_pruning()
                {
                    arena.prune_unreferenced_detached(
                        pinned.get(id).into_iter().flat_map(|nodes| nodes.iter()),
                    );
                }
            }
        }
        let pending = std::mem::take(&mut self.xml_cleanup_pending);
        for (id, name) in pending {
            let active = self.data.xml_document_ids.get(&name) == Some(&id);
            let pinned = references.contains(&id);
            if active && !pinned && !self.xml_live_arenas.contains(&id) {
                self.data.xml_document_ids.shift_remove(&name);
                if let Some(arena) = self.data.xml_arenas.remove(&id) {
                    self.cache_xml_arena(name, arena);
                }
            } else if (pinned && (!active || !self.xml_live_arenas.contains(&id)))
                || self
                    .data
                    .xml_arenas
                    .get(&id)
                    .is_some_and(XmlArena::needs_pruning)
            {
                self.xml_cleanup_pending.insert(id, name);
            }
        }
        let unreferenced = self
            .data
            .xml_retired_documents
            .keys()
            .copied()
            .filter(|id| !references.contains(id))
            .collect::<Vec<_>>();
        for id in unreferenced {
            self.data.xml_retired_documents.shift_remove(&id);
            self.data.xml_arenas.remove(&id);
            self.xml_cleanup_pending.remove(&id);
        }
    }

    fn referenced_xml_document_ids(&self) -> std::collections::HashSet<u64> {
        self.pending_expressions
            .iter()
            .flat_map(|pending| pending.machine().frames.iter())
            .filter_map(|frame| frame.sink.xml_source_identity())
            .map(|identity| identity.id)
            .collect()
    }

    fn referenced_xml_node_ids(&self) -> HashMap<u64, std::collections::HashSet<XmlNodeId>> {
        let mut pinned = HashMap::new();
        for frame in self
            .pending_expressions
            .iter()
            .flat_map(|pending| pending.machine().frames.iter())
        {
            let mut sink = &frame.sink;
            while let ExpressionSink::BuiltinGraphicsGuard { sink: inner, .. } = sink {
                sink = inner;
            }
            let (identity, selection) = match sink {
                ExpressionSink::XmlSetPath { request, .. }
                | ExpressionSink::XmlSetValue { request, .. }
                | ExpressionSink::XmlSetAllBeforeValue { request, .. }
                | ExpressionSink::XmlSetStyleBeforeValue { request, .. }
                | ExpressionSink::XmlSetFinish { request, .. } => {
                    (request.source_identity.as_ref(), request.selection.as_ref())
                }
                ExpressionSink::XmlGetOutput {
                    source_identity,
                    selection,
                    ..
                }
                | ExpressionSink::XmlGetStyleBeforeOutput {
                    source_identity,
                    selection,
                    ..
                }
                | ExpressionSink::XmlGetOutputAfterStyle {
                    source_identity,
                    selection,
                    ..
                }
                | ExpressionSink::XmlGetStyle {
                    source_identity,
                    selection,
                    ..
                } => (source_identity.as_ref(), selection.as_ref()),
                ExpressionSink::XmlRemovePath { request, .. }
                | ExpressionSink::XmlRemoveAll { request, .. } => {
                    (request.source_identity.as_ref(), request.selection.as_ref())
                }
                ExpressionSink::XmlAdd { request, state, .. }
                | ExpressionSink::XmlAddOrdered { request, state, .. } => {
                    (request.source_identity.as_ref(), state.selection.as_ref())
                }
                ExpressionSink::XmlReplace { request, state, .. }
                | ExpressionSink::XmlReplaceOrdered { request, state, .. } => {
                    (request.source_identity.as_ref(), state.selection.as_ref())
                }
                _ => (None, None),
            };
            let (Some(identity), Some(selection)) = (identity, selection) else {
                continue;
            };
            if selection.local_arena.is_some()
                || !self
                    .data
                    .xml_arenas
                    .get(&identity.id)
                    .is_some_and(XmlArena::needs_pruning)
            {
                continue;
            }
            pinned
                .entry(identity.id)
                .or_insert_with(std::collections::HashSet::new)
                .extend(selection.nodes.iter().copied());
        }
        pinned
    }

    fn live_xml_from_source(&self, source: &str, span: Span) -> Result<Option<XmlArena>, VmEvent> {
        if !source.contains("&#") {
            return Ok(None);
        }
        let arena = XmlArena::parse(source, false)
            .map_err(|error| self.xml_arena_fault(error, "E_XML_PARSE", span))?;
        Ok(arena.requires_live_state().then_some(arena))
    }

    fn check_xml_arena_capacity(
        &self,
        arena: Option<&XmlArena>,
        exclude: Option<u64>,
        span: Span,
    ) -> Result<(), VmEvent> {
        let Some(arena) = arena else {
            return Ok(());
        };
        let total = self.xml_arena_total(arena, exclude);
        if total.is_none_or(|total| {
            total > MAX_SNAPSHOT_XML_BYTES.saturating_add(MAX_SNAPSHOT_XML_RETIRED_BYTES)
        }) {
            return Err(self.fault(
                "E_XML_LIMIT",
                "XML document arena exceeds the snapshot limit",
                span,
            ));
        }
        Ok(())
    }

    fn store_xml_document(
        &mut self,
        name: EraString,
        xml: String,
        arena: Option<XmlArena>,
        span: Span,
    ) -> Result<(), VmEvent> {
        let Some(bytes) = xml_snapshot_bytes_after_replace(&self.data.xml_documents, &name, &xml)
        else {
            return Err(self.fault(
                "E_XML_LIMIT",
                "XML document size exceeds the snapshot limit",
                span,
            ));
        };
        if bytes > MAX_SNAPSHOT_XML_BYTES {
            return Err(self.fault(
                "E_XML_LIMIT",
                "XML document size exceeds the snapshot limit",
                span,
            ));
        }
        let replaced_id = self.data.xml_document_ids.get(&name).copied();
        self.check_xml_arena_capacity(arena.as_ref(), replaced_id, span)?;
        self.replace_xml_document(name.clone(), xml);
        if let Some(arena) = arena {
            let identity = self
                .xml_current_identity(&name)
                .expect("stored XML document exists");
            self.xml_live_arenas.insert(identity.id);
            self.insert_xml_arena(&identity, arena);
        }
        Ok(())
    }

    pub(super) fn eval_xml_builtin(
        &mut self,
        id: u32,
        args: &[Value],
        name: &str,
        span: Span,
    ) -> Option<Result<Value, VmEvent>> {
        if !matches!(
            id,
            builtin_id::XML_DOCUMENT
                | builtin_id::XML_EXIST
                | builtin_id::XML_RELEASE
                | builtin_id::XML_TOSTR
        ) {
            return None;
        }
        let key = |index: usize| {
            args.get(index)
                .map_or_else(EraString::new, Value::as_era_string)
        };
        macro_rules! arity {
            ($min:expr, $max:expr) => {{
                if ($min..=$max).contains(&args.len()) {
                    Ok(())
                } else {
                    Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!(
                            "{name} expects {}..={} arguments, got {}",
                            $min,
                            $max,
                            args.len()
                        ),
                        span,
                    ))
                }
            }};
        }
        Some((|| -> Result<Value, VmEvent> {
            match id {
                builtin_id::XML_DOCUMENT => {
                    arity!(2, 2)?;
                    let name = key(0);
                    if self.data.xml_documents.contains_key(&name) {
                        return Ok(Value::Int(0));
                    }
                    if self.data.xml_documents.len() >= MAX_SNAPSHOT_XML_DOCUMENTS {
                        return Ok(Value::Int(0));
                    }
                    let xml = strict_xml_text(&args[1])
                        .map_err(|message| self.fault("E_XML_PARSE", message, span))?;
                    match normalize_xml_document(&xml) {
                        Ok(normalized) => {
                            let arena = self.live_xml_from_source(&xml, span)?;
                            self.store_xml_document(name, normalized, arena, span)?;
                            Ok(Value::Int(1))
                        }
                        Err(XmlMutationError::Document(XmlDocumentError::Invalid(message)))
                        | Err(XmlMutationError::Parse(message)) => {
                            Err(self.fault("E_XML_PARSE", &message, span))
                        }
                        Err(XmlMutationError::Document(
                            XmlDocumentError::UnsupportedDocumentType,
                        )) => Err(self.fault(
                            "E_XML_DTD",
                            "XML_DOCUMENT does not support document types or custom entities",
                            span,
                        )),
                        Err(error) => Err(self.fault("E_XML_PARSE", &error.to_string(), span)),
                    }
                }
                builtin_id::XML_EXIST => {
                    arity!(1, 1)?;
                    Ok(Value::Int(i64::from(
                        self.data.xml_documents.contains_key(&key(0)),
                    )))
                }
                builtin_id::XML_RELEASE => {
                    arity!(1, 1)?;
                    let name = key(0);
                    Ok(Value::Int(i64::from(
                        self.data.xml_documents.contains_key(&name)
                            && self.retire_xml_document(&name),
                    )))
                }
                builtin_id::XML_TOSTR => {
                    arity!(1, 1)?;
                    let name = key(0);
                    let xml = self
                        .data
                        .xml_document_ids
                        .get(&name)
                        .and_then(|id| self.data.xml_arenas.get(id))
                        .and_then(|arena| arena.serialize().ok())
                        .or_else(|| self.data.xml_documents.get(&name).cloned())
                        .unwrap_or_default();
                    Ok(Value::String(xml))
                }
                _ => unreachable!("validated XML builtin id"),
            }
        })())
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn continue_xml_get_style(
        &mut self,
        machine: &mut ExpressionMachine,
        by_name: bool,
        source: Value,
        path: String,
        output: Option<VariableId>,
        do_output: bool,
        output_style: Option<ExprCode>,
        source_identity: Option<XmlDocumentIdentity>,
        selection: Option<XmlSelection>,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(output_style) = output_style {
            machine.push(
                output_style,
                ExpressionSink::XmlGetStyle {
                    by_name,
                    source,
                    path,
                    output,
                    do_output,
                    source_identity,
                    selection,
                },
            );
            return Ok(());
        }
        let count = self.finish_xml_get(
            by_name,
            source,
            &path,
            output,
            do_output,
            0,
            source_identity,
            selection,
            span,
        )?;
        machine
            .push_value(Value::Int(count))
            .map_err(|message| self.fault("E_EXPR_STATE", message, span))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn finish_xml_get(
        &mut self,
        by_name: bool,
        source: Value,
        path: &str,
        output: Option<VariableId>,
        do_output: bool,
        output_style: i64,
        source_identity: Option<XmlDocumentIdentity>,
        selection: Option<XmlSelection>,
        span: Span,
    ) -> Result<i64, VmEvent> {
        self.record_approximation(
            if by_name { "XML_GET_BYNAME" } else { "XML_GET" },
            "canonical-xml-lexical-form",
            span,
        );
        let stored = by_name || matches!(source, Value::Int(_));
        let selection = match selection {
            Some(selection)
                if self.check_xpath_guard(&selection, source_identity.as_ref(), span)? =>
            {
                None
            }
            other => other,
        };
        let output_limit = if do_output {
            output
                .or_else(|| self.resolve_variable("RESULTS"))
                .and_then(|variable| self.resolve_reference(variable))
                .and_then(|variable| self.resolved_layout(variable))
                .and_then(|layout| layout.dimensions.first().copied())
                .map_or(0, |length| length as usize)
        } else {
            0
        };
        let captured_values = if let Some(selection) = selection {
            let identity = source_identity.as_ref().ok_or_else(|| {
                self.fault("E_XML_XPATH", "XML document identity is unavailable", span)
            })?;
            let mut arena = self
                .data
                .xml_arenas
                .get(&identity.id)
                .cloned()
                .ok_or_else(|| {
                    self.fault("E_XML_PARSE", "XML document arena is unavailable", span)
                })?;
            let selected = arena
                .select_relative(&selection.nodes, &selection.suffix)
                .map_err(|error| self.xml_arena_fault(error, "E_XML_XPATH", span))?;
            let limited = &selected[..selected.len().min(output_limit)];
            let values = if let Some(values) = arena.project_simple(limited, output_style) {
                values
            } else {
                let xml = self
                    .xml_source_document(&identity.name, Some(identity))
                    .ok_or_else(|| {
                        self.fault("E_XML_PARSE", "XML document arena is unavailable", span)
                    })?;
                arena
                    .project_selected(&selected, &xml, output_style, output_limit)
                    .map_err(|error| self.xml_query_fault(error, "XML_GET", span))?
            };
            Some((selected.len(), values))
        } else {
            None
        };
        let fast_values = if captured_values.is_none()
            && stored
            && (!do_output || matches!(output_style, 0..=4))
            && let Some(identity) = source_identity.as_ref()
            && self.data.xml_document_ids.get(&identity.name) == Some(&identity.id)
        {
            if let Some(index) = self
                .xml_query_cache
                .iter()
                .position(|(name, _, _)| name == &identity.name)
            {
                let cached = self.xml_query_cache.remove(index);
                self.xml_query_cache.push(cached);
            } else {
                let arena = self.data.xml_arenas.get(&identity.id).cloned().or_else(|| {
                    self.data
                        .xml_documents
                        .get(&identity.name)
                        .and_then(|xml| XmlArena::parse(xml, true).ok())
                });
                if let Some(arena) = arena {
                    self.cache_xml_arena(identity.name.clone(), arena);
                }
            }
            self.xml_query_cache
                .last()
                .filter(|(name, _, _)| name == &identity.name)
                .and_then(|(_, arena, _)| {
                    arena
                        .project_simple_namespace(path, output_style, output_limit)
                        .or_else(|| {
                            arena.select_simple_path(path).and_then(|nodes| {
                                let count = nodes.len();
                                if output_limit == 0 {
                                    return Some((count, Vec::new()));
                                }
                                arena
                                    .project_simple(&nodes[..count.min(output_limit)], output_style)
                                    .map(|values| (count, values))
                            })
                        })
                })
        } else {
            None
        };
        let (count, values) = if let Some(values) = captured_values.or(fast_values) {
            values
        } else {
            let xml = if stored {
                let name = source.as_era_string();
                let Some(xml) = self.xml_source_document(&name, source_identity.as_ref()) else {
                    return Ok(-1);
                };
                xml
            } else {
                strict_xml_text(&source)
                    .map_err(|message| self.fault("E_XML_PARSE", message, span))?
            };
            if stored {
                match source_identity
                    .as_ref()
                    .and_then(|identity| self.data.xml_arenas.get(&identity.id))
                {
                    Some(arena) => arena.query_limited(&xml, path, output_style, output_limit),
                    None => crate::xml_query::select_limited(
                        &xml,
                        path,
                        output_style,
                        true,
                        output_limit,
                    ),
                }
            } else {
                crate::xml_query::select_limited(&xml, path, output_style, false, output_limit)
            }
            .map_err(|error| self.xml_query_fault(error, "XML_GET", span))?
        };
        if do_output {
            let variable = match output {
                Some(variable) => self.resolve_reference_checked(variable, span)?,
                None => self.resolve_variable("RESULTS").ok_or_else(|| {
                    self.fault(
                        "E_XML_OUTPUT",
                        "XML_GET RESULTS output storage is unavailable",
                        span,
                    )
                })?,
            };
            let target =
                self.resolve_mutable_array_slice_values(variable, Vec::new(), "XML_GET", span)?;
            let Some(layout) = self.resolved_layout(target.variable) else {
                return Err(self.fault(
                    "E_XML_OUTPUT",
                    "XML_GET output has an invalid variable layout",
                    span,
                ));
            };
            if layout.value_type != ValueType::String {
                return Err(self.fault(
                    "E_XML_OUTPUT",
                    "XML_GET output must be a string array",
                    span,
                ));
            }
            for (index, value) in values.iter().take(target.length).enumerate() {
                let mut indices = target.prefix.clone();
                indices.push(index as i64);
                self.set_internal(target.variable, indices, Value::String(value.clone()));
            }
        }
        Ok(count as i64)
    }

    pub(super) fn start_xml_mutation_source(
        &mut self,
        machine: &mut ExpressionMachine,
        source: ExprCode,
        mut request: XmlMutationRequest,
        span: Span,
    ) -> Result<(), VmEvent> {
        match &mut request {
            XmlMutationRequest::Add(request) => {
                request.source = Some(source);
                return self.start_xml_add_ordered(machine, request.clone(), span);
            }
            XmlMutationRequest::Replace(request) => {
                request.source = Some(source);
                return self.start_xml_replace_ordered(machine, request.clone(), span);
            }
            _ => {}
        }
        let Some(target) = request.source_target().cloned() else {
            machine.push(source, ExpressionSink::XmlMutationSource { request });
            return Ok(());
        };
        if let Some(index) = target.indices.first().cloned() {
            machine.push(
                index,
                ExpressionSink::XmlMutationSourceIndex {
                    request,
                    target,
                    next: 1,
                    values: Vec::new(),
                },
            );
            return Ok(());
        }
        let variable = self.resolve_reference_checked(target.variable, span)?;
        let source = self.get_checked(variable, &[], span)?;
        let mut request = request;
        request.set_source_location(VariableLocation {
            variable,
            indices: Vec::new(),
        });
        self.continue_xml_mutation_source(machine, request, source, span)
    }

    fn start_xml_add_ordered(
        &mut self,
        machine: &mut ExpressionMachine,
        request: XmlAddRequest,
        span: Span,
    ) -> Result<(), VmEvent> {
        let state = XmlAddState::default();
        if let Some(method) = request.method.clone() {
            machine.push(
                method,
                ExpressionSink::XmlAddOrdered {
                    request,
                    state,
                    stage: 0,
                },
            );
            return Ok(());
        }
        self.start_xml_add_source(machine, request, state, span)
    }

    pub(super) fn start_xml_add_source(
        &mut self,
        machine: &mut ExpressionMachine,
        request: XmlAddRequest,
        state: XmlAddState,
        span: Span,
    ) -> Result<(), VmEvent> {
        let source = request
            .source
            .clone()
            .ok_or_else(|| self.fault("E_EXPR_STATE", "missing XML_ADD source expression", span))?;
        let Some(target) = request.source_target.clone() else {
            machine.push(
                source,
                ExpressionSink::XmlAddOrdered {
                    request,
                    state,
                    stage: 1,
                },
            );
            return Ok(());
        };
        if let Some(index) = target.indices.first().cloned() {
            machine.push(
                index,
                ExpressionSink::XmlAddSourceIndex {
                    request,
                    state,
                    target,
                    next: 1,
                    values: Vec::new(),
                },
            );
            return Ok(());
        }
        let variable = self.resolve_reference_checked(target.variable, span)?;
        let source = self.get_checked(variable, &[], span)?;
        let mut request = request;
        request.source_location = Some(VariableLocation {
            variable,
            indices: Vec::new(),
        });
        self.continue_xml_add_ordered(machine, request, state, 1, source, span)
    }

    pub(super) fn start_xml_replace_ordered(
        &mut self,
        machine: &mut ExpressionMachine,
        request: XmlReplaceRequest,
        _span: Span,
    ) -> Result<(), VmEvent> {
        machine.push(
            request.replacement.clone(),
            ExpressionSink::XmlReplaceOrdered {
                request,
                state: XmlReplaceState::default(),
                stage: 0,
            },
        );
        Ok(())
    }

    pub(super) fn start_xml_replace_source(
        &mut self,
        machine: &mut ExpressionMachine,
        request: XmlReplaceRequest,
        state: XmlReplaceState,
        span: Span,
    ) -> Result<(), VmEvent> {
        let source = request.source.clone().ok_or_else(|| {
            self.fault(
                "E_EXPR_STATE",
                "missing XML_REPLACE source expression",
                span,
            )
        })?;
        let Some(target) = request.source_target.clone() else {
            machine.push(
                source,
                ExpressionSink::XmlReplaceOrdered {
                    request,
                    state,
                    stage: 1,
                },
            );
            return Ok(());
        };
        if let Some(index) = target.indices.first().cloned() {
            machine.push(
                index,
                ExpressionSink::XmlReplaceSourceIndex {
                    request,
                    state,
                    target,
                    next: 1,
                    values: Vec::new(),
                },
            );
            return Ok(());
        }
        let variable = self.resolve_reference_checked(target.variable, span)?;
        let source = self.get_checked(variable, &[], span)?;
        let mut request = request;
        request.source_location = Some(VariableLocation {
            variable,
            indices: Vec::new(),
        });
        self.continue_xml_replace_ordered(machine, request, state, 1, source, span)
    }

    pub(super) fn continue_xml_mutation_source(
        &mut self,
        machine: &mut ExpressionMachine,
        mut request: XmlMutationRequest,
        source: Value,
        span: Span,
    ) -> Result<(), VmEvent> {
        if request.by_name() || matches!(source, Value::Int(_)) {
            let name = source.as_era_string();
            request.set_source_identity(self.xml_current_identity(&name));
            if request.source_identity().is_none() {
                machine
                    .push_value(Value::Int(-1))
                    .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                return Ok(());
            }
        }
        let operation = match &request {
            XmlMutationRequest::Set(_) => "XML_SET",
            XmlMutationRequest::Remove(_) => "XML_REMOVE",
            XmlMutationRequest::Add(_) => "XML_ADD",
            XmlMutationRequest::Replace(_) => "XML_REPLACE",
        };
        self.preflight_xml_source(request.by_name(), &source, operation, span)?;
        match request {
            XmlMutationRequest::Set(request) => machine.push(
                request.path.clone(),
                ExpressionSink::XmlSetPath { request, source },
            ),
            XmlMutationRequest::Remove(request) => machine.push(
                request.path.clone(),
                ExpressionSink::XmlRemovePath { request, source },
            ),
            XmlMutationRequest::Add(request) => {
                self.continue_xml_add(machine, request, XmlAddState::default(), 0, source, span)?
            }
            XmlMutationRequest::Replace(request) => self.continue_xml_replace(
                machine,
                request,
                XmlReplaceState::default(),
                0,
                source,
                span,
            )?,
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn continue_xml_set_style(
        &mut self,
        machine: &mut ExpressionMachine,
        by_name: bool,
        source_location: Option<VariableLocation>,
        source: Value,
        source_identity: Option<XmlDocumentIdentity>,
        path: String,
        value: String,
        set_all: bool,
        style: Option<ExprCode>,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(style) = style {
            machine.push(
                style,
                ExpressionSink::XmlSetStyle {
                    by_name,
                    source_location,
                    source,
                    path,
                    value,
                    set_all,
                    source_identity,
                },
            );
            return Ok(());
        }
        let count = self.finish_xml_set(
            by_name,
            source_location,
            None,
            source,
            source_identity,
            &path,
            &value,
            set_all,
            0,
            None,
            span,
        )?;
        self.complete_xml_mutation(machine, count, span)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn finish_xml_set(
        &mut self,
        by_name: bool,
        source_location: Option<VariableLocation>,
        source_target: Option<VariableTarget>,
        source: Value,
        source_identity: Option<XmlDocumentIdentity>,
        path: &str,
        value: &str,
        set_all: bool,
        style: i64,
        selection: Option<XmlSelection>,
        span: Span,
    ) -> Result<XmlMutationOutcome, VmEvent> {
        self.record_approximation(
            if by_name { "XML_SET_BYNAME" } else { "XML_SET" },
            "canonical-xml-lexical-form",
            span,
        );
        let stored = by_name || matches!(source, Value::Int(_));
        if stored {
            let Some(identity) = source_identity.as_ref() else {
                return Ok(XmlMutationOutcome::Complete(-1));
            };
            let selection = match selection {
                Some(selection) if self.check_xpath_guard(&selection, Some(identity), span)? => {
                    None
                }
                other => other,
            };
            return self
                .mutate_xml_named(identity, span, "XML_SET", |arena| {
                    if let Some(selection) = selection {
                        let selected =
                            arena.select_relative(&selection.nodes, &selection.suffix)?;
                        arena.set_selected(&selected, value, style, set_all)
                    } else {
                        arena.set(path, value, style, set_all)
                    }
                })
                .map(XmlMutationOutcome::Complete);
        }
        let Some(location) = source_location else {
            return Err(self.fault(
                "E_XML_SET_SOURCE",
                "XML_SET string source must be a mutable scalar string variable",
                span,
            ));
        };
        let xml =
            strict_xml_text(&source).map_err(|message| self.fault("E_XML_PARSE", message, span))?;
        let mut arena = XmlArena::parse(&xml, false)
            .map_err(|error| self.xml_arena_fault(error, "E_XML_PARSE", span))?;
        let count = arena
            .set(path, value, style, set_all)
            .map_err(|error| self.xml_mutation_fault(error, "XML_SET", span))?;
        if count > 0 {
            let updated = arena
                .serialize()
                .map_err(|error| self.xml_arena_fault(error, "E_XML_SERIALIZE", span))?;
            if updated.len() > MAX_SNAPSHOT_XML_BYTES {
                return Err(self.fault(
                    "E_XML_LIMIT",
                    "XML document exceeds the snapshot limit",
                    span,
                ));
            }
            return Ok(XmlMutationOutcome::Writeback {
                target: source_target,
                location,
                updated,
                count,
                consumed_arena_bytes: 0,
            });
        }
        Ok(XmlMutationOutcome::Complete(count))
    }

    pub(super) fn finish_xml_remove(
        &mut self,
        mut request: XmlRemoveRequest,
        source: Value,
        _path: &str,
        set_all: bool,
        span: Span,
    ) -> Result<XmlMutationOutcome, VmEvent> {
        let name = match (request.attribute, request.by_name) {
            (true, true) => "XML_REMOVEATTRIBUTE_BYNAME",
            (true, false) => "XML_REMOVEATTRIBUTE",
            (false, true) => "XML_REMOVENODE_BYNAME",
            (false, false) => "XML_REMOVENODE",
        };
        self.record_approximation(name, "canonical-xml-lexical-form", span);
        let stored = request.by_name || matches!(source, Value::Int(_));
        let selection = request.selection.take().ok_or_else(|| {
            self.fault(
                "E_EXPR_STATE",
                "XML_REMOVE lost its captured node selection",
                span,
            )
        })?;
        if stored {
            let Some(identity) = request.source_identity.as_ref() else {
                return Ok(XmlMutationOutcome::Complete(-1));
            };
            let nodes = selection.nodes;
            return self
                .mutate_xml_named(identity, span, "XML_REMOVE", |arena| {
                    arena.remove(&nodes, request.attribute, set_all)
                })
                .map(XmlMutationOutcome::Complete);
        }
        let Some(location) = request.source_location else {
            return Err(self.fault(
                "E_XML_REMOVE_SOURCE",
                "XML_REMOVE string source must be a mutable scalar string variable",
                span,
            ));
        };
        let consumed_arena_bytes = selection.retained_bytes().ok_or_else(|| {
            self.fault(
                "E_XML_LIMIT",
                "XML selection exceeds the snapshot limit",
                span,
            )
        })?;
        let (selection, updated, count) =
            self.mutate_xml_local(selection, span, "XML_REMOVE", |arena, nodes| {
                arena.remove(nodes, request.attribute, set_all)
            })?;
        if count > 0 {
            return Ok(XmlMutationOutcome::Writeback {
                target: request.source_target,
                location,
                updated,
                count,
                consumed_arena_bytes,
            });
        }
        drop(selection);
        Ok(XmlMutationOutcome::Complete(count))
    }

    pub(super) fn continue_xml_add_ordered(
        &mut self,
        machine: &mut ExpressionMachine,
        mut request: XmlAddRequest,
        mut state: XmlAddState,
        stage: u8,
        value: Value,
        span: Span,
    ) -> Result<(), VmEvent> {
        match stage {
            0 => {
                state.method = value.as_int();
                return self.start_xml_add_source(machine, request, state, span);
            }
            1 => {
                if request.by_name || matches!(value, Value::Int(_)) {
                    let name = value.as_era_string();
                    request.source_identity = self.xml_current_identity(&name);
                    if request.source_identity.is_none() {
                        machine
                            .push_value(Value::Int(-1))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        return Ok(());
                    }
                }
                self.preflight_xml_source(request.by_name, &value, "XML_ADD", span)?;
                state.source = Some(value);
            }
            2 => {
                state.path = strict_xml_text(&value)
                    .map_err(|message| self.fault("E_XML_XPATH", message, span))?;
            }
            3 => state.set_all = value.as_int() != 0,
            4 => {
                state.payload = strict_xml_text(&value)
                    .map_err(|message| self.fault("E_XML_PARSE", message, span))?;
            }
            5 => {
                state.attribute_value = strict_xml_text(&value)
                    .map_err(|message| self.fault("E_XML_PARSE", message, span))?;
            }
            _ => return Err(self.fault("E_EXPR_STATE", "invalid XML_ADD stage", span)),
        }
        let next = match stage {
            1 => Some((request.path.clone(), 2)),
            2 => {
                let source = state
                    .source
                    .as_ref()
                    .ok_or_else(|| self.fault("E_EXPR_STATE", "missing XML_ADD source", span))?;
                state.selection = Some(self.capture_xml_selection(
                    request.by_name,
                    source,
                    request.source_identity.as_ref(),
                    &state.path,
                    span,
                )?);
                if state
                    .selection
                    .as_ref()
                    .is_some_and(|selection| selection.nodes.is_empty())
                {
                    machine
                        .push_value(Value::Int(0))
                        .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    return Ok(());
                }
                request
                    .set_all
                    .clone()
                    .map(|expression| (expression, 3))
                    .or_else(|| Some((request.payload.clone(), 4)))
            }
            3 => Some((request.payload.clone(), 4)),
            4 => request
                .attribute_value
                .clone()
                .map(|expression| (expression, 5)),
            _ => None,
        };
        if let Some((expression, stage)) = next {
            machine.push(
                expression,
                ExpressionSink::XmlAddOrdered {
                    request,
                    state,
                    stage,
                },
            );
            return Ok(());
        }
        let outcome = self.finish_xml_add(request, state.clone(), state.set_all, span)?;
        self.complete_xml_mutation(machine, outcome, span)
    }

    pub(super) fn continue_xml_replace_ordered(
        &mut self,
        machine: &mut ExpressionMachine,
        mut request: XmlReplaceRequest,
        mut state: XmlReplaceState,
        stage: u8,
        value: Value,
        span: Span,
    ) -> Result<(), VmEvent> {
        match stage {
            0 => {
                state.replacement = strict_xml_text(&value)
                    .map_err(|message| self.fault("E_XML_PARSE", message, span))?;
                normalize_xml_document(&state.replacement)
                    .map_err(|error| self.xml_replace_fault(error, span))?;
                return self.start_xml_replace_source(machine, request, state, span);
            }
            1 => {
                if request.by_name || request.whole_document || matches!(value, Value::Int(_)) {
                    let name = value.as_era_string();
                    request.source_identity = self.xml_current_identity(&name);
                    if request.source_identity.is_none() {
                        machine
                            .push_value(Value::Int(-1))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        return Ok(());
                    }
                }
                self.preflight_xml_source(
                    request.by_name || request.whole_document,
                    &value,
                    "XML_REPLACE",
                    span,
                )?;
                state.source = Some(value);
            }
            2 => {
                state.path = strict_xml_text(&value)
                    .map_err(|message| self.fault("E_XML_XPATH", message, span))?;
                let source = state.source.as_ref().ok_or_else(|| {
                    self.fault("E_EXPR_STATE", "missing XML_REPLACE source", span)
                })?;
                state.selection = Some(self.capture_xml_selection(
                    request.by_name,
                    source,
                    request.source_identity.as_ref(),
                    &state.path,
                    span,
                )?);
            }
            3 => {
                let outcome = self.finish_xml_replace(request, state, value.as_int() != 0, span)?;
                self.complete_xml_mutation(machine, outcome, span)?;
                return Ok(());
            }
            _ => return Err(self.fault("E_EXPR_STATE", "invalid XML_REPLACE stage", span)),
        }
        let next = match stage {
            1 if request.whole_document => None,
            1 => request.path.clone().map(|expression| (expression, 2)),
            2 => {
                if state
                    .selection
                    .as_ref()
                    .is_some_and(|selection| selection.nodes.is_empty())
                {
                    machine
                        .push_value(Value::Int(0))
                        .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    return Ok(());
                }
                request.set_all.clone().map(|expression| (expression, 3))
            }
            _ => None,
        };
        if let Some((expression, stage)) = next {
            machine.push(
                expression,
                ExpressionSink::XmlReplaceOrdered {
                    request,
                    state,
                    stage,
                },
            );
            return Ok(());
        }
        let outcome = self.finish_xml_replace(request, state, false, span)?;
        self.complete_xml_mutation(machine, outcome, span)
    }

    pub(super) fn continue_xml_add(
        &mut self,
        machine: &mut ExpressionMachine,
        mut request: XmlAddRequest,
        mut state: XmlAddState,
        stage: u8,
        value: Value,
        span: Span,
    ) -> Result<(), VmEvent> {
        match stage {
            0 => {
                if request.by_name || matches!(value, Value::Int(_)) {
                    let name = value.as_era_string();
                    request.source_identity = self.xml_current_identity(&name);
                }
                state.source = Some(value);
            }
            1 => {
                state.path = strict_xml_text(&value)
                    .map_err(|message| self.fault("E_XML_XPATH", message, span))?;
                let source = state
                    .source
                    .as_ref()
                    .ok_or_else(|| self.fault("E_EXPR_STATE", "missing XML_ADD source", span))?;
                state.selection = Some(self.capture_xml_selection(
                    request.by_name,
                    source,
                    request.source_identity.as_ref(),
                    &state.path,
                    span,
                )?);
                if state
                    .selection
                    .as_ref()
                    .is_some_and(|selection| selection.nodes.is_empty())
                {
                    machine
                        .push_value(Value::Int(0))
                        .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    return Ok(());
                }
            }
            2 => {
                state.payload = strict_xml_text(&value)
                    .map_err(|message| self.fault("E_XML_PARSE", message, span))?
            }
            3 => {
                state.attribute_value = strict_xml_text(&value)
                    .map_err(|message| self.fault("E_XML_PARSE", message, span))?
            }
            4 => state.method = value.as_int(),
            5 => {
                let outcome = self.finish_xml_add(request, state, value.as_int() != 0, span)?;
                return self.complete_xml_mutation(machine, outcome, span);
            }
            _ => return Err(self.fault("E_EXPR_STATE", "invalid XML_ADD stage", span)),
        }
        let next = match stage {
            0 => Some((request.path.clone(), 1)),
            1 => Some((request.payload.clone(), 2)),
            2 => request
                .attribute_value
                .clone()
                .map(|expression| (expression, 3))
                .or_else(|| request.method.clone().map(|expression| (expression, 4)))
                .or_else(|| request.set_all.clone().map(|expression| (expression, 5))),
            3 => request
                .method
                .clone()
                .map(|expression| (expression, 4))
                .or_else(|| request.set_all.clone().map(|expression| (expression, 5))),
            4 => request.set_all.clone().map(|expression| (expression, 5)),
            _ => None,
        };
        if let Some((expression, stage)) = next {
            machine.push(
                expression,
                ExpressionSink::XmlAdd {
                    request,
                    state,
                    stage,
                },
            );
            return Ok(());
        }
        let outcome = self.finish_xml_add(request, state, false, span)?;
        self.complete_xml_mutation(machine, outcome, span)
    }

    pub(super) fn finish_xml_add(
        &mut self,
        request: XmlAddRequest,
        state: XmlAddState,
        set_all: bool,
        span: Span,
    ) -> Result<XmlMutationOutcome, VmEvent> {
        let name = match (request.attribute, request.by_name) {
            (true, true) => "XML_ADDATTRIBUTE_BYNAME",
            (true, false) => "XML_ADDATTRIBUTE",
            (false, true) => "XML_ADDNODE_BYNAME",
            (false, false) => "XML_ADDNODE",
        };
        self.record_approximation(name, "canonical-xml-lexical-form", span);
        let source = state
            .source
            .ok_or_else(|| self.fault("E_EXPR_STATE", "missing XML_ADD source", span))?;
        let stored = request.by_name || matches!(source, Value::Int(_));
        let selection = state.selection.ok_or_else(|| {
            self.fault(
                "E_EXPR_STATE",
                "XML_ADD lost its captured node selection",
                span,
            )
        })?;
        if stored {
            let Some(identity) = request.source_identity.as_ref() else {
                return Ok(XmlMutationOutcome::Complete(-1));
            };
            let nodes = selection.nodes;
            return self
                .mutate_xml_named(identity, span, "XML_ADD", |arena| {
                    if request.attribute {
                        arena.add_attribute(
                            &nodes,
                            &state.payload,
                            &state.attribute_value,
                            state.method,
                            set_all,
                        )
                    } else {
                        arena.add_node(&nodes, &state.payload, state.method, set_all)
                    }
                })
                .map(XmlMutationOutcome::Complete);
        }
        let Some(location) = request.source_location else {
            return Err(self.fault(
                "E_XML_ADD_SOURCE",
                "XML_ADD string source must be a mutable scalar string variable",
                span,
            ));
        };
        let consumed_arena_bytes = selection.retained_bytes().ok_or_else(|| {
            self.fault(
                "E_XML_LIMIT",
                "XML selection exceeds the snapshot limit",
                span,
            )
        })?;
        let (_selection, updated, count) =
            self.mutate_xml_local(selection, span, "XML_ADD", |arena, nodes| {
                if request.attribute {
                    arena.add_attribute(
                        nodes,
                        &state.payload,
                        &state.attribute_value,
                        state.method,
                        set_all,
                    )
                } else {
                    arena.add_node(nodes, &state.payload, state.method, set_all)
                }
            })?;
        if count > 0 {
            return Ok(XmlMutationOutcome::Writeback {
                target: request.source_target,
                location,
                updated,
                count,
                consumed_arena_bytes,
            });
        }
        Ok(XmlMutationOutcome::Complete(count))
    }

    pub(super) fn continue_xml_replace(
        &mut self,
        machine: &mut ExpressionMachine,
        mut request: XmlReplaceRequest,
        mut state: XmlReplaceState,
        stage: u8,
        value: Value,
        span: Span,
    ) -> Result<(), VmEvent> {
        match stage {
            0 => {
                if request.by_name || matches!(value, Value::Int(_)) {
                    let name = value.as_era_string();
                    request.source_identity = self.xml_current_identity(&name);
                }
                state.source = Some(value);
            }
            1 => {
                state.path = strict_xml_text(&value)
                    .map_err(|message| self.fault("E_XML_XPATH", message, span))?;
                let source = state.source.as_ref().ok_or_else(|| {
                    self.fault("E_EXPR_STATE", "missing XML_REPLACE source", span)
                })?;
                state.selection = Some(self.capture_xml_selection(
                    request.by_name,
                    source,
                    request.source_identity.as_ref(),
                    &state.path,
                    span,
                )?);
            }
            2 => {
                state.replacement = strict_xml_text(&value)
                    .map_err(|message| self.fault("E_XML_PARSE", message, span))?
            }
            3 => {
                let outcome = self.finish_xml_replace(request, state, value.as_int() != 0, span)?;
                return self.complete_xml_mutation(machine, outcome, span);
            }
            _ => return Err(self.fault("E_EXPR_STATE", "invalid XML_REPLACE stage", span)),
        }
        let next = match stage {
            0 if request.whole_document => Some((request.replacement.clone(), 2)),
            0 => request.path.clone().map(|expression| (expression, 1)),
            1 => Some((request.replacement.clone(), 2)),
            2 => request.set_all.clone().map(|expression| (expression, 3)),
            _ => None,
        };
        if let Some((expression, stage)) = next {
            machine.push(
                expression,
                ExpressionSink::XmlReplace {
                    request,
                    state,
                    stage,
                },
            );
            return Ok(());
        }
        let outcome = self.finish_xml_replace(request, state, false, span)?;
        self.complete_xml_mutation(machine, outcome, span)
    }

    pub(super) fn finish_xml_replace(
        &mut self,
        request: XmlReplaceRequest,
        state: XmlReplaceState,
        set_all: bool,
        span: Span,
    ) -> Result<XmlMutationOutcome, VmEvent> {
        self.record_approximation(
            if request.by_name {
                "XML_REPLACE_BYNAME"
            } else {
                "XML_REPLACE"
            },
            "canonical-xml-lexical-form",
            span,
        );
        let source = state
            .source
            .ok_or_else(|| self.fault("E_EXPR_STATE", "missing XML_REPLACE source", span))?;
        let replacement = normalize_xml_document(&state.replacement)
            .map_err(|error| self.xml_replace_fault(error, span))?;
        let key = source.as_era_string();
        if request.whole_document {
            if !self.data.xml_documents.contains_key(&key) {
                return Ok(XmlMutationOutcome::Complete(-1));
            }
            let Some(bytes) =
                xml_snapshot_bytes_after_replace(&self.data.xml_documents, &key, &replacement)
            else {
                return Err(self.fault(
                    "E_XML_LIMIT",
                    "XML document size exceeds the snapshot limit",
                    span,
                ));
            };
            if bytes > MAX_SNAPSHOT_XML_BYTES {
                return Err(self.fault(
                    "E_XML_LIMIT",
                    "XML document size exceeds the snapshot limit",
                    span,
                ));
            }
            let arena = self.live_xml_from_source(&state.replacement, span)?;
            self.check_xml_arena_capacity(arena.as_ref(), None, span)?;
            if !self.can_retire_xml_document(&key) || !self.retire_xml_document(&key) {
                return Err(self.fault(
                    "E_XML_LIMIT",
                    "XML document archive exceeds the snapshot limit",
                    span,
                ));
            }
            self.store_xml_document(key, replacement, arena, span)?;
            return Ok(XmlMutationOutcome::Complete(1));
        }
        let stored = request.by_name || matches!(source, Value::Int(_));
        let selection = state.selection.ok_or_else(|| {
            self.fault(
                "E_EXPR_STATE",
                "XML_REPLACE lost its captured node selection",
                span,
            )
        })?;
        if stored {
            let Some(identity) = request.source_identity.as_ref() else {
                return Ok(XmlMutationOutcome::Complete(-1));
            };
            let nodes = selection.nodes;
            return self
                .mutate_xml_named(identity, span, "XML_REPLACE", |arena| {
                    arena.replace(&nodes, &replacement, set_all)
                })
                .map(XmlMutationOutcome::Complete);
        }
        let Some(location) = request.source_location else {
            return Err(self.fault(
                "E_XML_REPLACE_SOURCE",
                "XML_REPLACE string source must be a mutable scalar string variable",
                span,
            ));
        };
        let consumed_arena_bytes = selection.retained_bytes().ok_or_else(|| {
            self.fault(
                "E_XML_LIMIT",
                "XML selection exceeds the snapshot limit",
                span,
            )
        })?;
        let (_selection, updated, count) =
            self.mutate_xml_local(selection, span, "XML_REPLACE", |arena, nodes| {
                arena.replace(nodes, &replacement, set_all)
            })?;
        if count > 0 {
            return Ok(XmlMutationOutcome::Writeback {
                target: request.source_target,
                location,
                updated,
                count,
                consumed_arena_bytes,
            });
        }
        Ok(XmlMutationOutcome::Complete(count))
    }

    pub(super) fn xml_replace_fault(&self, error: XmlMutationError, span: Span) -> VmEvent {
        let (code, message) = match error {
            XmlMutationError::Document(XmlDocumentError::UnsupportedDocumentType) => (
                "E_XML_DTD",
                "XML_REPLACE does not support document types or custom entities".into(),
            ),
            XmlMutationError::Document(XmlDocumentError::Invalid(message))
            | XmlMutationError::Parse(message) => ("E_XML_PARSE", message),
            XmlMutationError::Path(message) => ("E_XML_XPATH", message),
            XmlMutationError::NotNodeSet => (
                "E_XML_XPATH_NODESET",
                "XML_REPLACE XPath must evaluate to a node set".into(),
            ),
            XmlMutationError::UnsupportedSerialization(message) => {
                ("E_XML_SERIALIZE", message.into())
            }
            XmlMutationError::InvalidInsertTarget
            | XmlMutationError::InvalidValueTarget
            | XmlMutationError::InvalidInnerXmlTarget
            | XmlMutationError::InvalidRemoveTarget => (
                "E_XML_REPLACE_TARGET",
                "XML_REPLACE selected an invalid replacement target".into(),
            ),
        };
        self.fault(code, &message, span)
    }
}
