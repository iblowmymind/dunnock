//! Pieces shared by the Dandelion and Daybreak central processors: the
//! 48-bit microinstruction decoder and the AM2901-based ALU.

pub mod alu;
pub mod micro;

pub use alu::Alu;
pub use micro::MicroOp;

/// Instruction-buffer state, encoded as the hardware's ibPtr.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum IbState {
    #[default]
    Empty = 0,
    Byte = 1,
    Full = 2,
    Word = 3,
}

impl IbState {
    /// The hardware's peculiar decrement: Full -> Word -> Byte -> Empty.
    #[inline]
    pub fn dec(self) -> IbState {
        match self {
            IbState::Full => IbState::Word,
            IbState::Word => IbState::Byte,
            _ => IbState::Empty,
        }
    }
}
