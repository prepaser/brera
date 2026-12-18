use std::ops::{Index, IndexMut};

use crate::{Instruction, InstructionStore};

use brera_model::__internal::{INSTRUCTION_CHUNK_SIZE, instruction_store_from_chunks};

pub(super) struct CodeBuffer {
    chunks: Vec<Vec<Instruction>>,
    len: usize,
}

impl CodeBuffer {
    pub(super) fn new() -> Self {
        Self {
            chunks: Vec::new(),
            len: 0,
        }
    }

    pub(super) fn push(&mut self, instruction: Instruction) {
        if self
            .chunks
            .last()
            .is_none_or(|chunk| chunk.len() == INSTRUCTION_CHUNK_SIZE)
        {
            self.chunks.push(Vec::with_capacity(INSTRUCTION_CHUNK_SIZE));
        }
        self.chunks
            .last_mut()
            .expect("code chunk")
            .push(instruction);
        self.len += 1;
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn truncate(&mut self, length: usize) {
        if length >= self.len {
            return;
        }
        let chunk_count = length.div_ceil(INSTRUCTION_CHUNK_SIZE);
        self.chunks.truncate(chunk_count);
        let remainder = length % INSTRUCTION_CHUNK_SIZE;
        if remainder != 0
            && let Some(chunk) = self.chunks.last_mut()
        {
            chunk.truncate(remainder);
        }
        self.len = length;
    }

    pub(super) fn into_store(self) -> InstructionStore {
        instruction_store_from_chunks(self.chunks)
    }
}

impl Index<usize> for CodeBuffer {
    type Output = Instruction;

    fn index(&self, index: usize) -> &Self::Output {
        assert!(index < self.len, "instruction index out of bounds");
        &self.chunks[index / INSTRUCTION_CHUNK_SIZE][index % INSTRUCTION_CHUNK_SIZE]
    }
}

impl IndexMut<usize> for CodeBuffer {
    fn index_mut(&mut self, index: usize) -> &mut Self::Output {
        assert!(index < self.len, "instruction index out of bounds");
        &mut self.chunks[index / INSTRUCTION_CHUNK_SIZE][index % INSTRUCTION_CHUNK_SIZE]
    }
}

#[cfg(test)]
mod tests {
    use super::CodeBuffer;
    use crate::Instruction;

    #[test]
    fn preserves_indexing_and_truncation_at_chunk_boundary() {
        let mut code = CodeBuffer::new();
        for index in 0..8193 {
            code.push(Instruction::Return {
                values: Default::default(),
                function_value: false,
                span: crate::Span::line(index as u32, 1, 0),
            });
        }
        assert_eq!(code.len(), 8193);
        assert_eq!(code[4096].span(), crate::Span::line(4096, 1, 0));
        code.truncate(4096);
        assert_eq!(code.len(), 4096);
        let output = code.into_store();
        assert_eq!(output.len(), 4096);
        assert_eq!(output[4095].span(), crate::Span::line(4095, 1, 0));
    }

    #[test]
    fn reuses_a_partial_chunk_after_truncation() {
        let mut code = CodeBuffer::new();
        for _ in 0..4097 {
            code.push(Instruction::Return {
                values: Default::default(),
                function_value: false,
                span: crate::Span::default(),
            });
        }
        code.truncate(4097);
        code[4096] = Instruction::Jump {
            target: 42,
            span: crate::Span::default(),
        };
        code.truncate(4096);
        code.push(Instruction::Jump {
            target: 84,
            span: crate::Span::default(),
        });
        assert!(matches!(code[4096], Instruction::Jump { target: 84, .. }));
        let output = code.into_store();
        assert!(matches!(output[4096], Instruction::Jump { target: 84, .. }));
    }

    #[test]
    fn moves_full_chunk_allocations_without_flattening() {
        let mut code = CodeBuffer::new();
        for index in 0..4096 {
            code.push(Instruction::Return {
                values: Default::default(),
                function_value: false,
                span: crate::Span::line(index, 1, 0),
            });
        }
        let pointer = code.chunks[0].as_ptr();
        let store = code.into_store();
        assert_eq!(store.get(0).unwrap() as *const crate::Instruction, pointer);
    }
}
