use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

use brera_core::{ProgramBundle, ProgramSource, compile_bundle};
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

fn dynamic_allocation(pool_size: usize) -> usize {
    let mut program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nRETURNFORM 1 + 2\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    program
        .strings
        .extend((0..pool_size).map(|index| format!("{index:06}-{}", "x".repeat(128))));
    let mut vm = Vm::new_without_load_label(program);
    ALLOCATED.set(0);
    ACTIVE.set(true);
    let event = vm.run(1_000);
    ACTIVE.set(false);
    assert!(matches!(event, VmEvent::Halt { result: 3 }), "{event:?}");
    ALLOCATED.get()
}

#[test]
fn dynamic_compilation_does_not_copy_the_static_string_pool() {
    let small = dynamic_allocation(1);
    let large = dynamic_allocation(100_000);
    assert!(large <= small + 64 * 1024, "small={small}, large={large}");
}
