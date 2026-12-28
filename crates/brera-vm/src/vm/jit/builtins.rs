use super::*;

pub(super) fn emit(id: u32, argc: usize, base: u32, f: &mut Function) -> Option<()> {
    let mut ops = f.instructions();
    match (id, argc) {
        (builtin_id::GROUPMATCH, 2..=8) => {
            for i in (0..argc as u32).rev() {
                ops.local_set(base + i);
            }
            ops.i64_const(0);
            for i in 1..argc as u32 {
                ops.local_get(base)
                    .local_get(base + i)
                    .i64_eq()
                    .i64_extend_i32_u()
                    .i64_add();
            }
        }
        (builtin_id::ABS, 1) => {
            ops.local_tee(base)
                .i64_const(i64::MIN)
                .i64_eq()
                .if_(BlockType::Empty)
                .unreachable()
                .end()
                .i64_const(0)
                .local_get(base)
                .i64_sub()
                .local_get(base)
                .local_get(base)
                .i64_const(0)
                .i64_lt_s()
                .select();
        }
        (builtin_id::SIGN, 1) => {
            ops.local_tee(base)
                .i64_const(0)
                .i64_gt_s()
                .i64_extend_i32_u()
                .local_get(base)
                .i64_const(0)
                .i64_lt_s()
                .i64_extend_i32_u()
                .i64_sub();
        }
        (builtin_id::MAX | builtin_id::MIN, 1..=16) => {
            for _ in 1..argc {
                ops.local_set(base + 1)
                    .local_set(base)
                    .local_get(base)
                    .local_get(base + 1)
                    .local_get(base)
                    .local_get(base + 1);
                if id == builtin_id::MAX {
                    ops.i64_ge_s();
                } else {
                    ops.i64_le_s();
                }
                ops.select();
            }
        }
        (builtin_id::LIMIT, 3) => {
            ops.local_set(base + 2)
                .local_set(base + 1)
                .local_set(base)
                .local_get(base + 1)
                .local_get(base + 2)
                .local_get(base)
                .local_get(base)
                .local_get(base + 2)
                .i64_gt_s()
                .select()
                .local_get(base)
                .local_get(base + 1)
                .i64_lt_s()
                .select();
        }
        (builtin_id::INRANGE, 3) => {
            ops.local_set(base + 2)
                .local_set(base + 1)
                .local_tee(base)
                .local_get(base + 1)
                .i64_ge_s()
                .local_get(base)
                .local_get(base + 2)
                .i64_le_s()
                .i32_and()
                .i64_extend_i32_u();
        }
        (builtin_id::GETBIT, 2) => {
            ops.local_tee(base + 1)
                .i64_const(63)
                .i64_gt_u()
                .if_(BlockType::Empty)
                .unreachable()
                .end()
                .local_get(base + 1)
                .i64_shr_s()
                .i64_const(1)
                .i64_and();
        }
        _ => return None,
    }
    Some(())
}
