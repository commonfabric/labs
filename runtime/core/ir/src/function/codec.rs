//! Canonical bytes for the pure scalar-function section.

use commonfabric_core_oplib::text::{MAX_STRING_UNITS, Text};
use sha2::{Digest, Sha256};

use crate::integer;

use super::{
    Arithmetic, Arm, Block, Comparison, Exit, Function, FunctionId, Instruction, Operation,
    Program, Type, Value, ValueId,
};

const HEADER: &[u8] = b"CRSF\x01";
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_LIST: usize = 1_024;
const MAX_DEPTH: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Encoding,
    Size,
    Text,
    Number,
}

type Result<T> = std::result::Result<T, Error>;

/// Encodes the scalar module in function-table order.
pub fn encode(program: &Program) -> Result<Vec<u8>> {
    let mut writer = Writer(HEADER.to_vec());
    writer.list(&program.functions, Writer::function)?;
    Ok(writer.0)
}

/// Decodes strictly canonical syntax. Run the function verifier before execution.
pub fn decode(bytes: &[u8]) -> Result<Program> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::Size);
    }
    let body = bytes.strip_prefix(HEADER).ok_or(Error::Encoding)?;
    let mut reader = Reader(body);
    let functions = reader.list(Reader::function)?;
    if !reader.0.is_empty() {
        return Err(Error::Encoding);
    }
    Ok(Program { functions })
}

/// Computes the digest of the canonical scalar module, independent of debug data.
pub fn hash(program: &Program) -> Result<[u8; 32]> {
    Ok(Sha256::digest(encode(program)?).into())
}

struct Writer(Vec<u8>);

impl Writer {
    fn bytes(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.len() > MAX_BYTES - self.0.len() {
            return Err(Error::Size);
        }
        self.0.extend_from_slice(bytes);
        Ok(())
    }

    fn byte(&mut self, byte: u8) -> Result<()> {
        self.bytes(&[byte])
    }

    fn unsigned(&mut self, number: u64) -> Result<()> {
        integer::write_unsigned(number, |byte| self.byte(byte))
    }

    fn list<T>(
        &mut self,
        items: &[T],
        mut write: impl FnMut(&mut Self, &T) -> Result<()>,
    ) -> Result<()> {
        if items.len() > MAX_LIST {
            return Err(Error::Size);
        }
        self.unsigned(items.len() as u64)?;
        for item in items {
            write(self, item)?;
        }
        Ok(())
    }

    fn id(&mut self, id: &ValueId) -> Result<()> {
        self.unsigned(u64::from(id.0))
    }

    fn ty(&mut self, ty: &Type) -> Result<()> {
        self.byte(match ty {
            Type::Bool => 0,
            Type::Int => 1,
            Type::Number => 2,
            Type::String => 3,
            Type::Unit => 4,
        })
    }

    fn value(&mut self, value: &Value) -> Result<()> {
        self.ty(&value.ty())?;
        match value {
            Value::Bool(value) => self.byte(u8::from(*value)),
            Value::Int(value) => self.unsigned(integer::zigzag_encode(*value)),
            Value::Number(bits) => self.bytes(&number(*bits)?.to_be_bytes()),
            Value::String(units) => {
                if units.len() > MAX_STRING_UNITS {
                    return Err(Error::Size);
                }
                let text = Text::from_utf16(units);
                self.unsigned(text.index_key().len() as u64)?;
                self.bytes(text.index_key())
            }
            Value::Unit => Ok(()),
        }
    }

    fn function(&mut self, function: &Function) -> Result<()> {
        self.list(&function.parameters, Writer::ty)?;
        self.ty(&function.result)?;
        self.block(&function.body, 0)
    }

    fn block(&mut self, block: &Block, depth: usize) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(Error::Size);
        }
        self.list(&block.parameters, Writer::ty)?;
        self.list(&block.instructions, |writer, instruction| {
            writer.ty(&instruction.result)?;
            writer.operation(&instruction.operation, depth)
        })?;
        match &block.exit {
            Exit::Yield(id) => {
                self.byte(0)?;
                self.id(id)
            }
            Exit::Continue(ids) => {
                self.byte(1)?;
                self.list(ids, Writer::id)
            }
            Exit::Break(id) => {
                self.byte(2)?;
                self.id(id)
            }
            Exit::Return(id) => {
                self.byte(3)?;
                self.id(id)
            }
            Exit::Fault(id) => {
                self.byte(4)?;
                self.id(id)
            }
        }
    }

    fn pair(&mut self, op: u8, subcode: u8, left: &ValueId, right: &ValueId) -> Result<()> {
        self.bytes(&[op, subcode])?;
        self.id(left)?;
        self.id(right)
    }

    fn operation(&mut self, operation: &Operation, depth: usize) -> Result<()> {
        match operation {
            Operation::Constant(value) => {
                self.byte(0)?;
                self.value(value)
            }
            Operation::Not(id) => {
                self.byte(1)?;
                self.id(id)
            }
            Operation::IntArithmetic(op, a, b) => self.pair(2, arithmetic_tag(*op), a, b),
            Operation::NumberArithmetic(op, a, b) => self.pair(3, arithmetic_tag(*op), a, b),
            Operation::IntCompare(op, a, b) => self.pair(4, comparison_tag(*op), a, b),
            Operation::NumberCompare(op, a, b) => self.pair(5, comparison_tag(*op), a, b),
            Operation::StringLength(id) => {
                self.byte(6)?;
                self.id(id)
            }
            Operation::StringReplace {
                source,
                needle,
                replacement,
                all,
            } => {
                self.byte(if *all { 11 } else { 10 })?;
                self.id(source)?;
                self.id(needle)?;
                self.id(replacement)
            }
            Operation::Loop { initial, body } => {
                self.byte(7)?;
                self.list(initial, Writer::id)?;
                self.block(body, depth + 1)
            }
            Operation::Call {
                function,
                arguments,
            } => {
                self.byte(8)?;
                self.unsigned(u64::from(function.0))?;
                self.list(arguments, Writer::id)
            }
            Operation::If { condition, yes, no } => {
                self.byte(9)?;
                self.id(condition)?;
                for arm in [yes, no] {
                    self.list(&arm.arguments, Writer::id)?;
                    self.block(&arm.body, depth + 1)?;
                }
                Ok(())
            }
        }
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, count: usize) -> Result<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(count).ok_or(Error::Encoding)?;
        self.0 = tail;
        Ok(head)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }

    fn unsigned(&mut self) -> Result<u64> {
        integer::read_unsigned(|| self.byte(), Error::Encoding)
    }

    fn list<T>(&mut self, mut read: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let count = self.unsigned()?;
        if count > MAX_LIST as u64 {
            return Err(Error::Size);
        }
        (0..count).map(|_| read(self)).collect()
    }

    fn index(&mut self) -> Result<u16> {
        self.unsigned()?.try_into().map_err(|_| Error::Encoding)
    }

    fn id(&mut self) -> Result<ValueId> {
        self.index().map(ValueId)
    }

    fn ty(&mut self) -> Result<Type> {
        Ok(match self.byte()? {
            0 => Type::Bool,
            1 => Type::Int,
            2 => Type::Number,
            3 => Type::String,
            4 => Type::Unit,
            _ => return Err(Error::Encoding),
        })
    }

    fn value(&mut self) -> Result<Value> {
        Ok(match self.ty()? {
            Type::Bool => Value::Bool(match self.byte()? {
                0 => false,
                1 => true,
                _ => return Err(Error::Encoding),
            }),
            Type::Int => Value::Int(integer::zigzag_decode(self.unsigned()?)),
            Type::Number => Value::Number(number(u64::from_be_bytes(
                self.bytes(8)?.try_into().map_err(|_| Error::Encoding)?,
            ))?),
            Type::String => {
                let bytes = self.unsigned()?;
                if bytes > (MAX_STRING_UNITS * 3) as u64 {
                    return Err(Error::Size);
                }
                let text =
                    Text::from_index_key(self.bytes(bytes as usize)?).map_err(|_| Error::Text)?;
                let units = text.to_utf16();
                if units.len() > MAX_STRING_UNITS {
                    return Err(Error::Size);
                }
                Value::String(units)
            }
            Type::Unit => Value::Unit,
        })
    }

    fn function(&mut self) -> Result<Function> {
        Ok(Function {
            parameters: self.list(Reader::ty)?,
            result: self.ty()?,
            body: self.block(0)?,
        })
    }

    fn block(&mut self, depth: usize) -> Result<Block> {
        if depth > MAX_DEPTH {
            return Err(Error::Size);
        }
        let parameters = self.list(Reader::ty)?;
        let instructions = self.list(|reader| {
            Ok(Instruction {
                result: reader.ty()?,
                operation: reader.operation(depth)?,
            })
        })?;
        let exit = match self.byte()? {
            0 => Exit::Yield(self.id()?),
            1 => Exit::Continue(self.list(Reader::id)?),
            2 => Exit::Break(self.id()?),
            3 => Exit::Return(self.id()?),
            4 => Exit::Fault(self.id()?),
            _ => return Err(Error::Encoding),
        };
        Ok(Block {
            parameters,
            instructions,
            exit,
        })
    }

    fn arm(&mut self, depth: usize) -> Result<Box<Arm>> {
        Ok(Box::new(Arm {
            arguments: self.list(Reader::id)?,
            body: self.block(depth)?,
        }))
    }

    fn operation(&mut self, depth: usize) -> Result<Operation> {
        Ok(match self.byte()? {
            0 => Operation::Constant(self.value()?),
            1 => Operation::Not(self.id()?),
            2 => Operation::IntArithmetic(arithmetic(self.byte()?)?, self.id()?, self.id()?),
            3 => Operation::NumberArithmetic(arithmetic(self.byte()?)?, self.id()?, self.id()?),
            4 => Operation::IntCompare(comparison(self.byte()?)?, self.id()?, self.id()?),
            5 => Operation::NumberCompare(comparison(self.byte()?)?, self.id()?, self.id()?),
            6 => Operation::StringLength(self.id()?),
            7 => Operation::Loop {
                initial: self.list(Reader::id)?,
                body: Box::new(self.block(depth + 1)?),
            },
            8 => Operation::Call {
                function: FunctionId(self.index()?),
                arguments: self.list(Reader::id)?,
            },
            9 => Operation::If {
                condition: self.id()?,
                yes: self.arm(depth + 1)?,
                no: self.arm(depth + 1)?,
            },
            tag @ (10 | 11) => Operation::StringReplace {
                source: self.id()?,
                needle: self.id()?,
                replacement: self.id()?,
                all: tag == 11,
            },
            _ => return Err(Error::Encoding),
        })
    }
}

fn number(bits: u64) -> Result<u64> {
    if crate::canonical_number_bits(f64::from_bits(bits)) != bits {
        Err(Error::Number)
    } else {
        Ok(bits)
    }
}

fn arithmetic_tag(code: Arithmetic) -> u8 {
    match code {
        Arithmetic::Add => 0,
        Arithmetic::Subtract => 1,
        Arithmetic::Multiply => 2,
        Arithmetic::Divide => 3,
        Arithmetic::Remainder => 4,
    }
}

fn arithmetic(tag: u8) -> Result<Arithmetic> {
    use Arithmetic::*;
    [Add, Subtract, Multiply, Divide, Remainder]
        .get(usize::from(tag))
        .copied()
        .ok_or(Error::Encoding)
}

fn comparison_tag(code: Comparison) -> u8 {
    match code {
        Comparison::Equal => 0,
        Comparison::NotEqual => 1,
        Comparison::Less => 2,
        Comparison::LessEqual => 3,
        Comparison::Greater => 4,
        Comparison::GreaterEqual => 5,
    }
}

fn comparison(tag: u8) -> Result<Comparison> {
    use Comparison::*;
    [Equal, NotEqual, Less, LessEqual, Greater, GreaterEqual]
        .get(usize::from(tag))
        .copied()
        .ok_or(Error::Encoding)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAN: u64 = 0x7ff8_0000_0000_0000;

    fn constant(value: Value) -> Program {
        let result = value.ty();
        Program {
            functions: vec![Function {
                parameters: Vec::new(),
                result,
                body: Block {
                    parameters: Vec::new(),
                    instructions: vec![Instruction {
                        result,
                        operation: Operation::Constant(value),
                    }],
                    exit: Exit::Return(ValueId(0)),
                },
            }],
        }
    }

    #[test]
    fn string_replace_tags_and_operands_round_trip_canonical_bytes() {
        for (all, tag) in [(false, 10), (true, 11)] {
            let parameters = vec![Type::String; 3];
            let program = Program {
                functions: vec![Function {
                    parameters: parameters.clone(),
                    result: Type::String,
                    body: Block {
                        parameters,
                        instructions: vec![Instruction {
                            result: Type::String,
                            operation: Operation::StringReplace {
                                source: ValueId(2),
                                needle: ValueId(0),
                                replacement: ValueId(1),
                                all,
                            },
                        }],
                        exit: Exit::Return(ValueId(3)),
                    },
                }],
            };
            let expected = [
                b'C', b'R', b'S', b'F', 1, 1, 3, 3, 3, 3, 3, 3, 3, 3, 3, 1, 3, tag, 2, 0, 1, 3, 3,
            ];
            assert_eq!(encode(&program).unwrap(), expected);
            let decoded = decode(&expected).unwrap();
            assert!(matches!(
                decoded.functions[0].body.instructions[0].operation,
                Operation::StringReplace {
                    source: ValueId(2),
                    needle: ValueId(0),
                    replacement: ValueId(1),
                    all: decoded_all,
                } if all == decoded_all
            ));
        }
    }

    #[test]
    fn scalar_constants_match_canonical_bytes_and_preserve_unpaired_surrogates() {
        let surrogate = constant(Value::String(vec![0xd800]));
        let replacement = constant(Value::String(vec![0xfffd]));
        let a = encode(&surrogate).unwrap();
        let b = encode(&replacement).unwrap();
        assert_eq!(
            a,
            [
                b'C', b'R', b'S', b'F', 1, 1, 0, 3, 0, 1, 3, 0, 3, 3, 0xed, 0xa0, 0x80, 3, 0
            ]
        );
        assert_eq!(
            b,
            [
                b'C', b'R', b'S', b'F', 1, 1, 0, 3, 0, 1, 3, 0, 3, 3, 0xef, 0xbf, 0xbd, 3, 0
            ]
        );
        assert_ne!(hash(&surrogate).unwrap(), hash(&replacement).unwrap());
        for value in [
            Value::Bool(false),
            Value::Bool(true),
            Value::Unit,
            Value::Int(i64::MIN),
            Value::Int(i64::MAX),
            Value::Int(-1),
            Value::Int(0),
            Value::Number(NAN),
            Value::Number(f64::NEG_INFINITY.to_bits()),
            Value::Number((-0.0_f64).to_bits()),
            Value::Number(0.0_f64.to_bits()),
            Value::String(vec![0xd800, 0, 0xd83d, 0xde00, 0xdc00]),
        ] {
            let encoded = encode(&constant(value)).unwrap();
            assert_eq!(encode(&decode(&encoded).unwrap()).unwrap(), encoded);
        }
    }

    #[test]
    fn scalar_integers_keep_their_minimal_bootstrap_encoding() {
        let prefix = b"CRSF\x01\x01\x00\x01\x00\x01\x01\x00\x01";
        let suffix = [3, 0];
        for (value, payload) in [
            (-1, &[1][..]),
            (64, &[128, 1]),
            (i64::MAX, &[254, 255, 255, 255, 255, 255, 255, 255, 255, 1]),
            (i64::MIN, &[255, 255, 255, 255, 255, 255, 255, 255, 255, 1]),
        ] {
            let expected = [prefix.as_slice(), payload, &suffix].concat();
            assert_eq!(encode(&constant(Value::Int(value))).unwrap(), expected);
            let program = decode(&expected).unwrap();
            let Operation::Constant(Value::Int(decoded)) =
                program.functions[0].body.instructions[0].operation
            else {
                panic!("expected a signed integer constant");
            };
            assert_eq!(decoded, value);
        }
        for payload in [
            &[128, 0][..],
            &[255, 255, 255, 255, 255, 255, 255, 255, 255, 2],
            &[128; 10],
        ] {
            let invalid = [prefix.as_slice(), payload, &suffix].concat();
            assert_eq!(decode(&invalid).unwrap_err(), Error::Encoding);
        }
    }

    #[test]
    fn refuses_padded_numbers_invalid_text_and_truncated_or_trailing_sections() {
        let canonical = encode(&constant(Value::String(vec![0xd800]))).unwrap();
        for end in 0..canonical.len() {
            assert!(decode(&canonical[..end]).is_err());
        }
        let mut trailing = canonical.clone();
        trailing.push(0);
        assert_eq!(decode(&trailing).unwrap_err(), Error::Encoding);

        let mut padded = canonical.clone();
        padded.splice(5..6, [0x81, 0]);
        assert_eq!(decode(&padded).unwrap_err(), Error::Encoding);

        let mut split_pair = canonical;
        split_pair.splice(13..17, [6, 0xed, 0xa0, 0x80, 0xed, 0xb0, 0x80]);
        assert_eq!(decode(&split_pair).unwrap_err(), Error::Text);

        assert_eq!(
            encode(&constant(Value::Number(NAN + 1))).unwrap_err(),
            Error::Number
        );
        let mut nan = encode(&constant(Value::Number(NAN))).unwrap();
        nan[20] |= 1;
        assert_eq!(decode(&nan).unwrap_err(), Error::Number);
    }
}
