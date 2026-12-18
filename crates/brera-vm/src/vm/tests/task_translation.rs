use super::*;

#[test]
fn async_task_inherits_translation_history_without_mutating_parent() {
    let mut translations = brera_core::TranslationTables::default();
    translations.tables.insert(
        "Abl".into(),
        vec![
            ("Mind".into(), "Mind translated".into()),
            ("Skill".into(), "Skill translated".into()),
        ],
    );
    let mut runtime = Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            translations,
            sources: vec![ProgramSource {
                path: "ERB/TASK.ERB".into(),
                text: "#DIMS NAME\n#DIMS OTHER\n#DIMS ABLNAME\n#DIMS HOLD\n\
                       @TASK()\n#FUNCTIONS\n#DIMS TASK_RESULT\nHOLD '= ABLNAME\n\
                       TASK_RESULT '= STRFORM(@\"%NAME,20%|%OTHER,20%\")\nRETURNF TASK_RESULT\n"
                    .into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("compile task translation fixture"),
    );
    runtime.data.variables[runtime.variable_ids["NAME"] as usize] = Value::String("Mind");
    runtime.data.variables[runtime.variable_ids["OTHER"] as usize] = Value::String("Skill");
    runtime.data.variables[runtime.variable_ids["ABLNAME"] as usize] = Value::String("Skill");
    runtime
        .data
        .translation_memory
        .recent
        .push(super::super::RecentTranslation {
            original: "Mind".into(),
            table: brera_core::TranslationTable::Abl,
        });

    let original_memory = runtime.data.translation_memory.clone();
    let mut task = runtime
        .fork_async_task("TASK", Vec::new())
        .expect("fork task");

    let expected = Value::String("     Mind translated|    Skill translated");
    assert_eq!(task.run(100), crate::AsyncTaskEvent::Complete(expected));
    assert_eq!(runtime.data.translation_memory, original_memory);
}
