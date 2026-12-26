use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

use brera_core::{ProgramBundle, ProgramSource, compile_bundle};
use brera_vm::{OutputOp, Vm, VmEvent};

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

const REPETITIONS: usize = 64;

fn program(command: &str, alternatives: usize) -> brera_core::Program {
    let mut text = if command == "STRDATA" {
        String::from("#DIMS OUT\n@SYSTEM_TITLE\n")
    } else {
        String::from("@SYSTEM_TITLE\n")
    };
    for _ in 0..REPETITIONS {
        if command == "STRDATA" {
            text.push_str("STRDATA OUT\n");
        } else {
            text.push_str("PRINTDATA\n");
        }
        for _ in 0..alternatives {
            text.push_str("DATA A\n");
        }
        text.push_str("ENDDATA\n");
    }
    if command == "STRDATA" {
        text.push_str("PRINTSL OUT:0\n");
    }
    text.push_str("RETURN\n");
    compile(text)
}

fn compile(text: String) -> brera_core::Program {
    compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/DATA_DISPATCH_ALLOC.ERB".into(),
            text,
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap()
}

fn run_to_halt(vm: &mut Vm, command: &str) -> usize {
    let mut output_count = 0;
    let mut newlines = 0;
    for _ in 0..128 {
        ACTIVE.with(|active| active.set(true));
        let event = vm.run(1_000_000);
        ACTIVE.with(|active| active.set(false));
        match event {
            VmEvent::OutputBatch { ops } => {
                for op in ops {
                    match op {
                        OutputOp::Text { text }
                        | OutputOp::PlainText { text }
                        | OutputOp::SingleLine { text } => {
                            let text = text.as_str().expect("ASCII output");
                            assert!(text.bytes().all(|byte| byte == b'A'));
                            output_count += text.len();
                        }
                        OutputOp::Newline => newlines += 1,
                        other => panic!("unexpected {command} output: {other:?}"),
                    }
                }
            }
            VmEvent::Yield => {}
            VmEvent::Halt { result } => {
                assert_eq!(result, 0);
                assert_eq!(newlines, usize::from(command == "STRDATA"));
                return output_count;
            }
            other => panic!("unexpected {command} event: {other:?}"),
        }
    }
    panic!("{command} did not halt");
}

fn run_allocations(command: &str, alternatives: usize) -> usize {
    let mut vm = Vm::new_without_load_label(program(command, alternatives));
    ALLOCATED.with(|allocated| allocated.set(0));
    let output_count = run_to_halt(&mut vm, command);
    assert_eq!(
        output_count,
        if command == "STRDATA" { 1 } else { REPETITIONS }
    );
    ALLOCATED.with(Cell::get)
}

#[test]
fn data_dispatch_allocation_does_not_scale_with_choice_count() {
    for command in ["PRINTDATA", "STRDATA"] {
        let one = run_allocations(command, 1);
        let many = run_allocations(command, 1_000);
        assert!(
            many <= one + 128 * 1024,
            "{command} run allocation scaled with choices: one={one}, many={many}"
        );
    }
}

#[test]
fn row_sum_allocations_do_not_scale_with_range_length() {
    let allocated = |end| {
        let program = compile(format!(
            "#DIM MATRIX, 2, 10000\n@SYSTEM_TITLE\nMATRIX:1:4 = 13\nX = SUMARRAY(MATRIX:1:0, 2, {end})\nIF X != 13\nTHROW invalid sum\nENDIF\nRETURN\n"
        ));
        let mut vm = Vm::new_without_load_label(program);
        ALLOCATED.set(0);
        run_to_halt(&mut vm, "SUMARRAY");
        ALLOCATED.get()
    };
    let small = allocated(10);
    let large = allocated(10_000);
    assert!(
        large <= small + 4096,
        "row sum allocated {small} vs {large} bytes"
    );
}
