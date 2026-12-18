use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

use brera_core::{ProgramBundle, ProgramSource, Value, compile_bundle};
use brera_vm::{Vm, VmEvent};

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static ALLOCATED: Cell<usize> = const { Cell::new(0) };
}

struct Meter;

fn track(size: usize) {
    let _ = ACTIVE.try_with(|active| {
        if active.get() {
            let _ = ALLOCATED.try_with(|bytes| bytes.set(bytes.get().saturating_add(size)));
        }
    });
}

unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            track(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) };
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let pointer = unsafe { System.realloc(pointer, layout, size) };
        if !pointer.is_null() {
            track(size);
        }
        pointer
    }
}

#[global_allocator]
static ALLOCATOR: Meter = Meter;

#[test]
fn reference_copy_preserves_state_with_bounded_allocations() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            layer: 0,
            text: "#DIMS ROOT, 1024\n@SYSTEM_TITLE\nCALL F, 2, ROOT\nRETURN\n\
                   @F(ARG, DATA)\n#DIMS REF DATA\n#DIMS DYNAMIC BUFFER, 1024\n\
                   IF ARG == 2\nCALL F, 1, BUFFER\nELSE\nINPUT\nARRAYCOPY \"DATA\", \"ROOT\"\nARRAYCOPY \"ROOT\", \"DATA\"\nINPUT\nENDIF\nRETURN\n".into(),
        }],
        ..ProgramBundle::default()
    }).unwrap();
    let mut initial = Vm::new_without_load_label(program.clone());
    let generation = loop {
        match initial.run(1000) {
            VmEvent::NeedInput { generation, .. } => break generation,
            VmEvent::Yield | VmEvent::OutputBatch { .. } => {}
            event => panic!("expected input, got {event:?}"),
        }
    };
    let before = initial.snapshot();
    assert_eq!(before.reference_storages.len(), 1);
    for explicit in [false, true] {
        let mut snapshot = before.clone();
        let state = &mut snapshot.reference_storages[0].state;
        assert!(state.dense.is_none());
        state.scalar = Value::Text("x".repeat(16 * 1024).into());
        if explicit {
            state.sparse = (0..1024)
                .map(|index| (vec![index], Value::Text("".into())))
                .collect();
        } else {
            state.sparse_defaults = vec![(vec![], vec![1024], Value::Text("".into()))];
        }
        let mut runtime = Vm::restore(program.clone(), snapshot).unwrap();
        runtime.resume_input(generation, Value::Int(0)).unwrap();
        ALLOCATED.set(0);
        ACTIVE.set(true);
        let event = runtime.run(1000);
        ACTIVE.set(false);
        let allocated = ALLOCATED.get();
        assert!(matches!(event, VmEvent::NeedInput { .. }), "{event:?}");
        assert!(
            allocated < 8 * 1024 * 1024,
            "explicit={explicit} allocated={allocated}"
        );
        assert_eq!(
            runtime.evaluate_expression("ROOT:0").unwrap(),
            Value::Text("".into())
        );
        assert_eq!(
            runtime.evaluate_expression("ROOT:1023").unwrap(),
            Value::Text("".into())
        );
    }

    let mut snapshot = before;
    let state = &mut snapshot.reference_storages[0].state;
    let mut dense = vec![Value::Text("".into()); 1024];
    dense[0] = Value::Text("z".into());
    dense[9] = Value::Text("y".into());
    state.dense = Some(dense);
    let mut dirty = vec![false; 1024];
    dirty[9] = true;
    dirty[0] = true;
    state.dense_dirty = Some(dirty);
    state.dense_dirty_indices = Some(vec![9, 0]);
    let mut runtime = Vm::restore(program.clone(), snapshot).unwrap();
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert!(matches!(runtime.run(1000), VmEvent::NeedInput { .. }));
    assert_eq!(
        runtime.evaluate_expression("ROOT:0").unwrap(),
        Value::Text("z".into())
    );
    assert_eq!(
        runtime.evaluate_expression("ROOT:9").unwrap(),
        Value::Text("y".into())
    );
    let after = runtime.snapshot();
    let state = &after.reference_storages[0].state;
    assert_eq!(state.dense_dirty.as_ref().unwrap(), &vec![true; 1024]);
    let expected = [9, 0]
        .into_iter()
        .chain((0..1024).filter(|&index| index != 9 && index != 0))
        .collect::<Vec<_>>();
    assert_eq!(state.dense_dirty_indices.as_ref().unwrap(), &expected);
    Vm::restore(program, after).unwrap();
}
