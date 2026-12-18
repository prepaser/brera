use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    mem::size_of,
};

use brera_codec::quick;
use brera_core::{ProgramBundle, ProgramSource, Value, compile_bundle};
use brera_vm::Vm;

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static ALLOCATED: Cell<usize> = const { Cell::new(0) };
}

struct Meter;

fn track(size: usize) {
    let _ = ACTIVE.try_with(|active| {
        if active.get() {
            let _ = ALLOCATED.try_with(|allocated| {
                allocated.set(allocated.get().saturating_add(size));
            });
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

fn vm(source: &str) -> Vm {
    Vm::new_without_load_label(
        compile_bundle(ProgramBundle {
            sources: vec![ProgramSource {
                path: "ERB/QUICK_ALLOC.ERB".into(),
                text: source.into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("compile quick allocation fixture"),
    )
}

fn measure<T>(operation: impl FnOnce() -> T) -> (usize, T) {
    ALLOCATED.with(|allocated| allocated.set(0));
    ACTIVE.with(|active| active.set(true));
    let value = operation();
    ACTIVE.with(|active| active.set(false));
    (ALLOCATED.with(Cell::get), value)
}

fn dense_vm() -> Vm {
    let mut vm = vm("#DIM ARRAY, 1000000\n@SYSTEM_TITLE\nRETURN\n");
    let changes = (0..256)
        .map(|index| (format!("ARRAY:{index}"), Value::Int(index as i64 + 1)))
        .collect::<Vec<_>>();
    vm.mutate_variables(&changes)
        .expect("populate dense quick-save fixture");
    let snapshot = vm.snapshot_compact();
    assert!(snapshot.dense_variables.iter().any(|values| {
        values
            .as_ref()
            .is_some_and(|values| values.len() == 1_000_000)
    }));
    vm
}

fn static_strings_vm(count: usize) -> Vm {
    let mut program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/QUICK_STRINGS.ERB".into(),
            text: "@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile static-string fixture");
    program
        .strings
        .extend((0..count).map(|index| format!("{index:06}-{}", "x".repeat(128))));
    Vm::new_without_load_label(program)
}

#[test]
fn borrowed_quick_encoding_does_not_clone_large_dense_state() {
    let vm = dense_vm();
    quick::encode_vm(&vm).expect("warm borrowed encoding");
    quick::encode(&vm.snapshot_compact()).expect("warm owned encoding");

    let (borrowed_allocated, borrowed) =
        measure(|| quick::encode_vm(&vm).expect("borrowed quick encoding"));
    let (owned_allocated, owned) =
        measure(|| quick::encode(&vm.snapshot_compact()).expect("owned quick encoding"));

    assert_eq!(borrowed, owned);
    let expected_clone = 1_000_000 * size_of::<Value>();
    assert!(
        owned_allocated >= borrowed_allocated + expected_clone / 2,
        "owned={owned_allocated} borrowed={borrowed_allocated} expected_clone={expected_clone}"
    );
}

#[test]
fn borrowed_quick_encoding_does_not_scale_with_static_strings() {
    let small = static_strings_vm(1);
    let large = static_strings_vm(100_000);
    quick::encode_vm(&small).expect("warm small encoding");
    quick::encode_vm(&large).expect("warm large encoding");

    let (small_allocated, small_bytes) =
        measure(|| quick::encode_vm(&small).expect("small quick encoding"));
    let (large_allocated, large_bytes) =
        measure(|| quick::encode_vm(&large).expect("large quick encoding"));

    assert!(small_bytes.len().abs_diff(large_bytes.len()) <= 36);
    assert!(
        large_allocated <= small_allocated + 128 * 1024,
        "small={small_allocated} large={large_allocated}"
    );
}
