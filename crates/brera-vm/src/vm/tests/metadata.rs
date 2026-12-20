use super::*;

use crate::AsyncTaskEvent;
use std::sync::Arc;

#[test]
fn prepared_snapshots_and_async_tasks_share_static_metadata() {
    let runtime = vm("@TASK(ARG:0)\n#FUNCTION\nRETURNF ARG:0 + 2\n");
    let metadata = runtime.metadata.clone();
    assert!(metadata.continuation_compatibility.get().is_none());
    let restored = runtime
        .prepare_snapshot(runtime.snapshot())
        .expect("prepare snapshot");
    assert!(Arc::ptr_eq(&metadata, &restored.metadata));
    assert!(metadata.continuation_compatibility.get().is_some());

    let task = runtime
        .fork_async_task("TASK", vec![Value::Int(40)])
        .expect("fork task");
    assert!(Arc::ptr_eq(&metadata, task.metadata()));
}

#[test]
fn owned_async_task_moves_data_and_leaves_a_restorable_vm() {
    let mut runtime = vm(
        "#DIM WORKARRAY, 200\n@SYSTEM_TITLE\nWORKARRAY:4 = 41\nINPUT\nRETURN\n@TASK()\n#FUNCTION\nRETURNF WORKARRAY:4 + 1\n",
    );
    assert!(matches!(runtime.run(100), VmEvent::NeedInput { .. }));
    let snapshot = runtime.snapshot();
    let variable = runtime.variable_ids["WORKARRAY"];
    let original = runtime.get(variable, &[4]) as *const Value;
    let mut task = runtime.take_async_task("TASK", Vec::new()).unwrap();
    assert_eq!(task.value_ptr(variable, &[4]), original);
    assert_eq!(task.run(100), AsyncTaskEvent::Complete(Value::Int(42)));
    runtime.apply_snapshot(snapshot).unwrap();
    assert_eq!(runtime.get(variable, &[4]), &Value::Int(41));
    let mut fork = runtime.fork_async_task("TASK", Vec::new()).unwrap();
    assert_ne!(
        fork.value_ptr(variable, &[4]),
        runtime.get(variable, &[4]) as *const Value
    );
    assert_eq!(fork.run(100), AsyncTaskEvent::Complete(Value::Int(42)));
    assert_eq!(runtime.get(variable, &[4]), &Value::Int(41));
}

#[test]
fn dynamic_compiler_state_remains_vm_local() {
    let program = vm("@SYSTEM_TITLE\nRETURN\n").program;
    let mut first = Vm::new(program.clone());
    let second = Vm::new(program);
    let metadata = first.metadata.clone();
    let base_length = metadata.dynamic_strings.len();

    first
        .compile_dynamic_expression("\"metadata-local\"", Span::default())
        .expect("dynamic expression");

    assert!(Arc::ptr_eq(&metadata, &first.metadata));
    assert_eq!(metadata.dynamic_strings.len(), base_length);
    assert!(first.dynamic_strings.id("metadata-local").is_some());
    assert!(second.dynamic_strings.id("metadata-local").is_none());
    assert!(!Arc::ptr_eq(&metadata, &second.metadata));
}

#[test]
fn host_initialization_keeps_compiled_program_metadata() {
    let program = compile_bundle(ProgramBundle {
        initial_variables: vec![BundleVariable {
            name: "DRAWLINESTR".into(),
            indices: Vec::new(),
            value: Some(InitialValue::String("-".into())),
            dimensions: None,
            forbidden: false,
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile host fixture");
    let mut runtime = Vm::new(program);
    let metadata = runtime.metadata.clone();
    let mut lengths = (*runtime.data.frame_dense_lengths).clone();
    lengths[0] = Some(17);
    runtime.data.frame_dense_lengths = Arc::new(lengths);
    let lengths = runtime.data.frame_dense_lengths.clone();

    runtime
        .initialize_host_variables(&[("DRAWLINESTR".into(), Value::String("="))])
        .expect("initialize host variable");

    assert!(Arc::ptr_eq(&runtime.metadata, &metadata));
    assert!(Arc::ptr_eq(&runtime.data.frame_dense_lengths, &lengths));
    let draw_line = runtime.variable_ids["DRAWLINESTR"];
    assert_eq!(
        runtime
            .program
            .initial_variables
            .iter()
            .find(|initial| initial.variable == draw_line)
            .expect("draw line initial value")
            .value,
        InitialValue::String("-".into())
    );
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.host_initial_values.len(), 1);
    assert_eq!(
        snapshot.host_initial_values[0].value,
        InitialValue::String("=".into())
    );
    let restored = Vm::restore(runtime.program.clone(), snapshot).expect("restore host override");
    assert_eq!(
        restored.get(restored.variable_ids["DRAWLINESTR"], &[]),
        &Value::String("=")
    );
}

#[test]
fn hot_reload_drops_old_program_metadata() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let old = Arc::downgrade(&runtime.metadata);
    runtime.halted = true;
    runtime
        .hot_reload(vm("@SYSTEM_TITLE\nPRINTL reloaded\nRETURN\n").program)
        .expect("hot reload");
    assert!(old.upgrade().is_none());
}

#[test]
fn shared_metadata_is_released_after_all_vm_owners_drop() {
    let (weak, restored) = {
        let runtime = vm("@SYSTEM_TITLE\nRETURN\n");
        let weak = Arc::downgrade(&runtime.metadata);
        let restored = runtime
            .prepare_snapshot(runtime.snapshot())
            .expect("prepare snapshot");
        (weak, restored)
    };
    assert!(weak.upgrade().is_some());
    drop(restored);
    assert!(weak.upgrade().is_none());
}
