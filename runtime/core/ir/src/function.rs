//! Portable types for the scalar, structured pure-function subset.

pub mod codec;

/// Static types supported by these function bodies.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Type {
    Bool,
    Int,
    Number,
    String,
    Unit,
}

/// Immutable scalar values. Binary64 holds its bits; strings hold UTF-16 units.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Number(u64),
    String(Vec<u16>),
    Unit,
}

impl Value {
    /// Returns the value's static type.
    pub fn ty(&self) -> Type {
        match self {
            Self::Bool(_) => Type::Bool,
            Self::Int(_) => Type::Int,
            Self::Number(_) => Type::Number,
            Self::String(_) => Type::String,
            Self::Unit => Type::Unit,
        }
    }
}

/// A block-local value index. Parameters occupy the first slots.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ValueId(pub u16);

/// An index in the installed module's closed function table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FunctionId(pub u16);

/// A pure module whose calls are resolved in its own function table.
#[derive(Clone, Debug)]
pub struct Program {
    pub functions: Vec<Function>,
}

/// A pure function with explicitly typed parameters and result.
#[derive(Clone, Debug)]
pub struct Function {
    pub parameters: Vec<Type>,
    pub result: Type,
    pub body: Block,
}

/// A sequence of single-assignment instructions followed by an exit.
#[derive(Clone, Debug)]
pub struct Block {
    pub parameters: Vec<Type>,
    pub instructions: Vec<Instruction>,
    pub exit: Exit,
}

/// An operation produces the next unused slot at its declared type.
#[derive(Clone, Debug)]
pub struct Instruction {
    pub result: Type,
    pub operation: Operation,
}

/// An arm obtains only the outer values listed as its typed block inputs.
#[derive(Clone, Debug)]
pub struct Arm {
    pub arguments: Vec<ValueId>,
    pub body: Block,
}

/// Instructions permitted in this pure scalar subset.
#[derive(Clone, Debug)]
pub enum Operation {
    Constant(Value),
    Not(ValueId),
    IntArithmetic(Arithmetic, ValueId, ValueId),
    NumberArithmetic(Arithmetic, ValueId, ValueId),
    IntCompare(Comparison, ValueId, ValueId),
    NumberCompare(Comparison, ValueId, ValueId),
    StringLength(ValueId),
    StringReplace {
        source: ValueId,
        needle: ValueId,
        replacement: ValueId,
        all: bool,
    },
    Loop {
        initial: Vec<ValueId>,
        body: Box<Block>,
    },
    Call {
        function: FunctionId,
        arguments: Vec<ValueId>,
    },
    If {
        condition: ValueId,
        yes: Box<Arm>,
        no: Box<Arm>,
    },
}

/// Numeric operations use the operand type of their instruction.
#[derive(Clone, Copy, Debug)]
pub enum Arithmetic {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

/// Ordered and equality comparisons.
#[derive(Clone, Copy, Debug)]
pub enum Comparison {
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

/// The final control transfer of a block.
#[derive(Clone, Debug)]
pub enum Exit {
    Yield(ValueId),
    Continue(Vec<ValueId>),
    Break(ValueId),
    Return(ValueId),
    Fault(ValueId),
}
