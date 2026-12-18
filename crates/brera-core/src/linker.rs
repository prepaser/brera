use std::sync::Arc;

use crate::{
    DISPATCH_STAGE, Diagnostic, Function, FunctionId, NameMap, ValueType, hir::HirProgram,
};

pub(crate) struct LinkedFunctions {
    pub functions: Vec<Function>,
    pub names: NameMap<String, FunctionId>,
    pub return_types: Vec<Option<ValueType>>,
    pub dispatch_chains: Vec<Vec<FunctionId>>,
    pub diagnostics: Vec<Diagnostic>,
}

pub(crate) fn link_functions(
    hir: &HirProgram,
    project_config: &crate::ProjectConfig,
) -> LinkedFunctions {
    let mut functions = Vec::new();
    let mut names = NameMap::default();
    let mut metadata = Vec::new();
    let mut diagnostics = Vec::new();

    for header in &hir.functions {
        let name = project_config.function_name_key(&header.source_name);
        let event = crate::hir::is_event_label(&name);
        if !names.contains_key(&name) {
            names.insert(name.clone(), header.id);
        }
        functions.push(Function {
            id: header.id,
            name: header.name.clone(),
            source_name: header.source_name.clone(),
            entry: 0,
            end: 0,
            source: header.source,
            span: header.span,
            parameters: Arc::from([]),
            local_variables: Vec::new(),
            local_names: Vec::new(),
            temporary_variables: Vec::new(),
            labels: Vec::new(),
            return_type: header.return_type,
            event,
            event_priority: header.event_priority.priority,
            event_later: header.event_priority.later,
            event_single: header.event_single,
            callable: true,
        });
        metadata.push(EventMetadata {
            name,
            only: header.event_only,
            layer: header.layer,
        });
    }

    let return_types = functions
        .iter()
        .map(|function| function.return_type)
        .collect();
    let mut dispatch_chains = vec![Vec::new(); functions.len()];
    let mut groups = NameMap::<&str, Vec<usize>>::default();
    for (id, metadata) in metadata.iter().enumerate() {
        groups.entry(&metadata.name).or_default().push(id);
    }
    for ids in groups.values() {
        let representative = *ids.first().expect("event group is not empty");
        if ids.iter().all(|id| !functions[*id].event) {
            let representative = ids.iter().copied().fold(representative, |active, id| {
                if metadata[id].layer > metadata[active].layer {
                    id
                } else {
                    active
                }
            });
            names.insert(
                metadata[representative].name.clone(),
                representative as FunctionId,
            );
            for id in ids.iter().copied().filter(|id| *id != representative) {
                functions[id].callable = false;
                let shadowing = if metadata[id].layer == metadata[representative].layer {
                    "earlier"
                } else {
                    "higher-layer"
                };
                diagnostics.push(Diagnostic::warning(
                    "W_DUPLICATE_FUNCTION",
                    format!(
                        "{} is shadowed by the {shadowing} definition with id {representative}",
                        metadata[id].name
                    ),
                    functions[id].span,
                ));
            }
            dispatch_chains[representative] = vec![representative as FunctionId];
            continue;
        }
        for id in ids.iter().copied().filter(|id| *id != representative) {
            diagnostics.push(Diagnostic::warning(
                "W_DUPLICATE_FUNCTION",
                format!(
                    "{} is shadowed by the earlier definition with id {representative}",
                    metadata[id].name
                ),
                functions[id].span,
            ));
        }
        let event_ids = ids
            .iter()
            .copied()
            .filter(|id| functions[*id].event)
            .collect::<Vec<_>>();
        let chain = if let Some(only) = event_ids.iter().copied().find(|id| metadata[*id].only) {
            vec![only as FunctionId]
        } else {
            let mut groups = Vec::new();
            for group in 0..3 {
                let functions = event_ids
                    .iter()
                    .copied()
                    .filter(|id| match group {
                        0 => functions[*id].event_priority,
                        1 => !functions[*id].event_priority && !functions[*id].event_later,
                        _ => functions[*id].event_later,
                    })
                    .collect::<Vec<_>>();
                if !functions.is_empty() {
                    groups.push(functions);
                }
            }
            groups
                .into_iter()
                .enumerate()
                .flat_map(|(index, group)| {
                    (index != 0)
                        .then_some(DISPATCH_STAGE)
                        .into_iter()
                        .chain(group.into_iter().map(|id| id as FunctionId))
                })
                .collect()
        };
        dispatch_chains[representative] = chain;
    }

    LinkedFunctions {
        functions,
        names,
        return_types,
        dispatch_chains,
        diagnostics,
    }
}

struct EventMetadata {
    name: String,
    only: bool,
    layer: i32,
}

#[cfg(test)]
mod tests {
    use crate::{DISPATCH_STAGE, Parser, ProgramSource, ValueType, hir::lower};

    fn case_sensitive_config(ignore_case: i64, compat_no_ignore_case: i64) -> crate::ProjectConfig {
        let mut config = crate::ProjectConfig::default();
        config.runtime_values.extend([
            (
                "IgnoreCase".into(),
                crate::ProjectConfigValue::Int(ignore_case),
            ),
            (
                "CompatiFunctionNoignoreCase".into(),
                crate::ProjectConfigValue::Int(compat_no_ignore_case),
            ),
        ]);
        config
    }

    #[test]
    fn keeps_return_types_aligned_with_function_ids() {
        let source = ProgramSource {
            path: "functions.erh".into(),
            text: "@INTEGER\n#FUNCTION\n@STRING\n#FUNCTIONS\n@PLAIN\n".into(),
            layer: 0,
        };
        let parser = Parser;
        let file = parser.parse(0, &source);
        let linked =
            super::link_functions(&lower(&[file], &[source]), &crate::ProjectConfig::default());

        assert_eq!(
            linked.return_types,
            [Some(ValueType::Integer), Some(ValueType::String), None]
        );
    }

    #[test]
    fn links_duplicate_events_in_emuee_order() {
        let sources = vec![
            ProgramSource {
                path: "z.erb".into(),
                text: "@EVENTFIRST\n#LATER\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "a.erb".into(),
                text: "@EVENTFIRST\n#PRI\n".into(),
                layer: 1,
            },
        ];
        let parser = Parser;
        let files = sources
            .iter()
            .enumerate()
            .map(|(id, source)| parser.parse(id as u32, source))
            .collect::<Vec<_>>();
        let linked =
            super::link_functions(&lower(&files, &sources), &crate::ProjectConfig::default());
        assert_eq!(linked.names["EVENTFIRST"], 0);
        assert_eq!(linked.dispatch_chains[0], [1, DISPATCH_STAGE, 0]);
    }

    #[test]
    fn keeps_event_registration_order_within_each_priority_group() {
        let sources = vec![
            ProgramSource {
                path: "z.erb".into(),
                text: "@EVENTFIRST\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "a.erb".into(),
                text: "@EVENTFIRST\n".into(),
                layer: 0,
            },
        ];
        let parser = Parser;
        let files = sources
            .iter()
            .enumerate()
            .map(|(id, source)| parser.parse(id as u32, source))
            .collect::<Vec<_>>();
        let linked =
            super::link_functions(&lower(&files, &sources), &crate::ProjectConfig::default());

        assert_eq!(linked.dispatch_chains[0], [0, 1]);
    }

    #[test]
    fn retains_priority_group_boundaries_and_dual_priority_membership() {
        let source = ProgramSource {
            path: "events.erb".into(),
            text:
                "@EVENTFIRST\n@EVENTFIRST\n#PRI\n#LATER\n@EVENTFIRST\n#PRI\n@EVENTFIRST\n#LATER\n"
                    .into(),
            layer: 0,
        };
        let parser = Parser;
        let file = parser.parse(0, &source);
        let linked =
            super::link_functions(&lower(&[file], &[source]), &crate::ProjectConfig::default());

        assert_eq!(
            linked.dispatch_chains[0],
            [1, 2, DISPATCH_STAGE, 0, DISPATCH_STAGE, 1, 3]
        );
    }

    #[test]
    fn links_the_first_duplicate_non_event_like_emuee() {
        let sources = vec![
            ProgramSource {
                path: "a.erb".into(),
                text: "@DUPLICATE\nPRINTL first\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "b.erb".into(),
                text: "@DUPLICATE\nPRINTL second\n".into(),
                layer: 0,
            },
        ];
        let parser = Parser;
        let files = sources
            .iter()
            .enumerate()
            .map(|(id, source)| parser.parse(id as u32, source))
            .collect::<Vec<_>>();
        let linked =
            super::link_functions(&lower(&files, &sources), &crate::ProjectConfig::default());
        assert_eq!(linked.names["DUPLICATE"], 0);
        assert_eq!(linked.dispatch_chains[0], [0]);
        assert!(linked.functions[0].callable);
        assert!(!linked.functions[1].callable);
        assert!(linked.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "W_DUPLICATE_FUNCTION"
                && diagnostic.message.contains("earlier definition")
        }));
    }

    #[test]
    fn links_the_highest_layer_duplicate_non_event() {
        let sources = vec![
            ProgramSource {
                path: "low.erb".into(),
                text: "@DUPLICATE\nPRINTL low\n".into(),
                layer: 1,
            },
            ProgramSource {
                path: "high.erb".into(),
                text: "@DUPLICATE\nPRINTL high\n".into(),
                layer: 2,
            },
        ];
        let parser = Parser;
        let files = sources
            .iter()
            .enumerate()
            .map(|(id, source)| parser.parse(id as u32, source))
            .collect::<Vec<_>>();
        let linked =
            super::link_functions(&lower(&files, &sources), &crate::ProjectConfig::default());
        assert_eq!(linked.names["DUPLICATE"], 1);
        assert_eq!(linked.dispatch_chains[1], [1]);
        assert!(!linked.functions[0].callable);
        assert!(linked.functions[1].callable);
        assert!(linked.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "W_DUPLICATE_FUNCTION"
                && diagnostic.message.contains("higher-layer definition")
        }));
    }

    #[test]
    fn function_lookup_obeys_ignore_case_and_function_compatibility() {
        let source = ProgramSource {
            path: "case.erb".into(),
            text: "@Mixed\nRETURN 1\n@MIXED\nRETURN 2\n".into(),
            layer: 0,
        };
        let parser = Parser;
        let file = parser.parse(0, &source);
        let hir = lower(&[file], &[source]);

        let insensitive = super::link_functions(&hir, &case_sensitive_config(1, 0));
        assert_eq!(insensitive.names["MIXED"], 0);
        assert!(!insensitive.functions[1].callable);

        let sensitive = super::link_functions(&hir, &case_sensitive_config(1, 1));
        assert_eq!(sensitive.names["Mixed"], 0);
        assert_eq!(sensitive.names["MIXED"], 1);
        assert!(sensitive.functions.iter().all(|function| function.callable));

        let case_sensitive = super::link_functions(&hir, &case_sensitive_config(0, 0));
        assert_eq!(case_sensitive.names["Mixed"], 0);
        assert_eq!(case_sensitive.names["MIXED"], 1);
        assert!(
            case_sensitive
                .functions
                .iter()
                .all(|function| function.callable)
        );
    }

    #[test]
    fn exact_case_event_labels_keep_their_special_meaning() {
        let source = ProgramSource {
            path: "events.erb".into(),
            text: "@eventfirst\nPRINTL plain\n@EVENTFIRST\nPRINTL event\n".into(),
            layer: 0,
        };
        let parser = Parser;
        let file = parser.parse(0, &source);
        let linked =
            super::link_functions(&lower(&[file], &[source]), &case_sensitive_config(0, 0));

        assert!(!linked.functions[0].event);
        assert!(linked.functions[1].event);
        assert_eq!(linked.dispatch_chains[1], [1]);
    }
}
