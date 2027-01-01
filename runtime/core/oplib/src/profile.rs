//! Bootstrap library operation IDs, type signatures, and entry points.

use std::borrow::Cow;

use crate::{
    Fuel, bytes,
    collections::{self, ArrayOp, Data, Error, ProfileCollection},
    mail, markdown,
    numeric::{self, Approximation, Predicate, Unary},
    text::Text,
    time_zone,
    value::ScalarValue,
};

type Result<T> = std::result::Result<T, Error>;
/// Shared execution paths for operations that differ only by a selector.
#[derive(Clone, Copy)]
enum Execute {
    Direct(fn(Vec<Data>, &mut Fuel) -> Result<Data>),
    Text(fn(&[Operand<'_>], &mut Fuel) -> Result<Answer>),
    Collection(ProfileCollection),
    #[cfg(feature = "text")]
    RegExp(&'static str),
    Unary(Unary),
    Predicate(Predicate),
    Approximation(Approximation),
}

/// A type pattern over the plan's local value types. Repeated variables bind one type.
#[derive(Clone, Copy)]
pub enum Shape {
    Bool,
    Int,
    Number,
    String,
    Bytes,
    Null,
    ScalarVariable,
    NonArrayVariable,
    Variable,
    RecordVariable,
    RecordOf(&'static Shape),
    RecordRest,
    Array(&'static Shape),
    Optional(&'static Shape),
    /// A field that a record can lack.
    OptionalField(&'static Shape),
    Nullable(&'static Shape),
    Record(&'static [Shape]),
    Either(&'static Shape, &'static Shape),
    RegExpGroups,
    /// The first argument of the operation. The result leaves it out, so that a
    /// caller can share the value that it has.
    Input,
}

/// Whether the operation requires a regexp literal and a particular global flag.
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Regex {
    None,
    Any,
    Global,
    NonGlobal,
}

/// A parsed literal's source and flags in the operation library representation.
pub struct RegExp<'a> {
    pub source: &'a [u16],
    pub flags: &'a [u16],
}

/// An operand of an operation that reads its texts in place.
pub enum Operand<'a> {
    Text(Cow<'a, Text>),
    Number(f64),
}

/// The result of an operation that reads its texts in place.
pub enum Answer {
    Absent,
    Bool(bool),
    Number(f64),
    Text(Text),
}

/// A library call's positional types, optional suffix, and optional repeated argument.
pub struct Operation {
    pub id: BootstrapLibraryOp,
    pub required: &'static [Shape],
    pub optional: &'static [Shape],
    pub rest: Option<Shape>,
    pub result: Shape,
    pub regex: Regex,
    execute: Execute,
}

impl Operation {
    /// Returns the positional signature for a call of the given arity.
    pub fn arguments(&self, arity: usize) -> Option<impl Iterator<Item = Shape>> {
        let min = self.required.len();
        let max = min + self.optional.len();
        (arity >= min && (arity <= max || self.rest.is_some())).then(|| {
            self.required
                .iter()
                .chain(self.optional)
                .copied()
                .chain(self.rest.into_iter().cycle())
                .take(arity)
        })
    }

    /// Reports whether the operation reads its texts in place and charges for
    /// the part that it reads. Other operations get a copy of each argument,
    /// and the caller charges for the copy.
    pub fn reads_in_place(&self) -> bool {
        matches!(self.execute, Execute::Text(_))
    }

    /// Executes an operation that reads its texts in place.
    pub fn run_in_place(&self, operands: &[Operand<'_>], fuel: &mut Fuel) -> Result<Answer> {
        match self.execute {
            Execute::Text(run) if self.arguments(operands.len()).is_some() => run(operands, fuel),
            _ => Err(Error::InvalidOperands),
        }
    }

    /// Executes the operation with the arguments checked against its signature.
    /// Entries operations return records keyed by the decimal IR field IDs.
    pub fn run(&self, args: Vec<Data>, regex: Option<RegExp<'_>>, fuel: &mut Fuel) -> Result<Data> {
        if self.arguments(args.len()).is_none()
            || match (&regex, self.regex) {
                (None, Regex::None) | (Some(_), Regex::Any) => false,
                (Some(regex), Regex::Global) => !regex.flags.contains(&u16::from(b'g')),
                (Some(regex), Regex::NonGlobal) => regex.flags.contains(&u16::from(b'g')),
                _ => true,
            }
        {
            return Err(Error::InvalidOperands);
        }
        match self.execute {
            Execute::Direct(run) => run(args, fuel),
            Execute::Text(_) => {
                let operands: Vec<_> = args
                    .into_iter()
                    .map(|arg| match arg {
                        Data::Scalar(ScalarValue::String(units)) => {
                            Ok(Operand::Text(Cow::Owned(Text::from_utf16(&units))))
                        }
                        Data::Scalar(ScalarValue::Number(bits)) => {
                            Ok(Operand::Number(f64::from_bits(bits)))
                        }
                        _ => Err(Error::InvalidOperands),
                    })
                    .collect::<Result<_>>()?;
                Ok(match self.run_in_place(&operands, fuel)? {
                    Answer::Absent => collections::UNDEFINED,
                    Answer::Bool(value) => boolean(value),
                    Answer::Number(value) => Data::number(value),
                    Answer::Text(value) => string_value(value),
                })
            }
            Execute::Collection(family) => family.run(args, fuel),
            #[cfg(feature = "text")]
            Execute::RegExp(op) => {
                let mut args = args;
                let regex = regex.ok_or(Error::InvalidOperands)?;
                args.insert(0, units(regex.flags.to_vec()));
                args.insert(0, units(regex.source.to_vec()));
                collections::run_text(op, args, fuel)
            }
            Execute::Unary(op) => Ok(Data::number(op.apply(number(&args, 0)?, fuel)?)),
            Execute::Predicate(op) => {
                let value = if args[0] == collections::UNDEFINED {
                    None
                } else {
                    Some(number(&args, 0)?)
                };
                Ok(boolean(op.test_optional(value, fuel)?))
            }
            Execute::Approximation(op) => Ok(Data::number(op.apply(number(&args, 0)?, fuel)?)),
        }
    }
}

use Shape::*;

const ITEM: Shape = Variable;
const SCALAR: Shape = ScalarVariable;
const ARRAY: Shape = Array(&ITEM);
const OPTIONAL_ITEM: Shape = Optional(&ITEM);
const RECORD: Shape = RecordVariable;
const HOMOGENEOUS_RECORD: Shape = RecordOf(&ITEM);
const TEST_NUMBER: Shape = Either(&Number, &Optional(&Number));
const OPTIONAL_STRING: Shape = Optional(&String);
const STRINGS: Shape = Array(&String);
const TEXT_FIELD: Shape = OptionalField(&String);
const ADDRESSES: Shape = Array(&Record(&[String, TEXT_FIELD]));
const MAIL: Shape = Record(&[
    Array(&Record(&[Bytes, TEXT_FIELD, TEXT_FIELD, String])),
    ADDRESSES,
    ADDRESSES,
    TEXT_FIELD,
    ADDRESSES,
    Array(&Record(&[String, String])),
    TEXT_FIELD,
    STRINGS,
    TEXT_FIELD,
    STRINGS,
    STRINGS,
    ADDRESSES,
    TEXT_FIELD,
    TEXT_FIELD,
    ADDRESSES,
]);
#[cfg(feature = "text")]
const MATCH: Shape = Record(&[Array(&OPTIONAL_STRING), Number, Input, RegExpGroups]);

macro_rules! profile {
    ($(
        $(#[$attribute:meta])?
        $id:literal => $name:ident [$($required:expr),*] [$($optional:expr),*]
        $rest:expr, $result:expr, $regex:ident, $execute:expr;
    )*) => {
        /// A stable operation identifier in the bootstrap execution profile.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        #[repr(u32)]
        pub enum BootstrapLibraryOp {
            $($name = $id,)*
        }

        /// The operations available in this build of the bootstrap profile.
        pub static OPERATIONS: &[Operation] = &[
            $(
                $(#[$attribute])?
                Operation {
                    id: BootstrapLibraryOp::$name,
                    required: &[$($required),*],
                    optional: &[$($optional),*],
                    rest: $rest,
                    result: $result,
                    regex: Regex::$regex,
                    execute: $execute,
                },
            )*
        ];
    };
}

impl BootstrapLibraryOp {
    /// Reports whether the browser build leaves the operation out. Then only a
    /// handler can use it, and the browser does not predict that handler.
    pub fn server_only(id: u32) -> bool {
        [Self::HtmlToMarkdown as u32, Self::ParseMail as u32].contains(&id)
    }

    /// Reports whether the result is still the text that somebody wrote, so that
    /// it keeps the evidence of who wrote and entered it (§8.7.2). No other value
    /// may decide the result, and a person has to read the same characters in the
    /// same order. The operation counts, and not whether the text changed.
    pub fn keeps_writer(id: u32) -> bool {
        // SPEC-PENDING https://github.com/commonfabric/specs/pull/172
        [Self::StringTrim, Self::StringTrimStart, Self::StringTrimEnd]
            .iter()
            .any(|op| *op as u32 == id)
    }

    /// For an operation that only chooses and orders the elements of an array,
    /// the position of the first argument after the array that is an element or
    /// holds some. The arguments before it are numbers. The list holds the
    /// operations that the compiler emits for texts. An element that another
    /// such operation gives back is a new value without an author.
    pub fn elements_from(id: u32) -> Option<usize> {
        let ops = [
            (Self::ArrayConcat, 1),
            (Self::ArrayToSorted, 1),
            (Self::ArrayAt, 2),
            (Self::ArrayWith, 2),
            (Self::ArrayToSpliced, 3),
        ];
        let op = ops.into_iter().find(|(op, _)| *op as u32 == id);
        op.map(|(_, from)| from)
    }

    /// Runs an operation of [`Self::elements_from`] on numbers that stand for
    /// the elements. It gives the same choice for them. Only `ArrayToSorted`
    /// needs the elements themselves, and gives their positions.
    pub fn choose(id: u32, mut args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
        match args.as_mut_slice() {
            [array] if id == Self::ArrayToSorted as u32 => {
                collections::sorted_positions(std::mem::replace(array, Data::Null), fuel)
            }
            _ => operation(id)
                .ok_or(Error::UnknownOperation)?
                .run(args, None, fuel),
        }
    }
}

profile! {
    0 => StringLength [String] [] None, Number, None,
        Execute::Text(|args, fuel| Ok(Answer::Number(source(args, 0)?.length(fuel)? as f64)));
    1 => StringConcat [String, String] [] Some(String), String, None,
        Execute::Text(|args, fuel| {
            let parts: Vec<_> = (0..args.len()).map(|at| source(args, at)).collect::<Result<_>>()?;
            Ok(Answer::Text(Text::join(&parts, fuel)?))
        });
    2 => StringCharAt [String, Number] [] None, String, None,
        Execute::Text(|args, fuel| Ok(Answer::Text(source(args, 0)?.char_at(position(args, 1)?, fuel)?)));
    #[cfg(feature = "text")]
    3 => RegExpTest [String] [] None, Bool, Any, Execute::RegExp("test");
    #[cfg(feature = "text")]
    4 => RegExpSearch [String] [] None, Number, Any, Execute::RegExp("search");
    #[cfg(feature = "text")]
    5 => StringNormalize [String, String] [] None, String, None,
        Execute::Direct(|args, fuel| collections::run_text("normalize", args, fuel));
    #[cfg(feature = "text")]
    6 => RegExpExec [String] [] None, Nullable(&MATCH), Any, Execute::RegExp("exec");
    #[cfg(feature = "text")]
    7 => RegExpMatch [String] [] None, Nullable(&MATCH), NonGlobal, Execute::RegExp("match");
    #[cfg(feature = "text")]
    8 => RegExpMatchGlobal [String] [] None, Nullable(&STRINGS), Global, Execute::RegExp("match");
    #[cfg(feature = "text")]
    9 => RegExpMatchAll [String] [] None, Array(&MATCH), Global, Execute::RegExp("matchAll");
    #[cfg(feature = "text")]
    10 => RegExpSplit [String] [Number] None, Array(&OPTIONAL_STRING), Any, Execute::RegExp("split");
    #[cfg(feature = "text")]
    11 => RegExpReplace [String, String] [] None, String, Any, Execute::RegExp("replace");
    #[cfg(feature = "text")]
    12 => RegExpReplaceAll [String, String] [] None, String, Global, Execute::RegExp("replaceAll");
    13 => StringIndex [String, Number] [] None, OPTIONAL_STRING, None,
        Execute::Text(|args, fuel| Ok(part(source(args, 0)?.index(position(args, 1)?, fuel)?)));
    14 => StringAt [String, Number] [] None, OPTIONAL_STRING, None,
        Execute::Text(|args, fuel| Ok(part(source(args, 0)?.at(position(args, 1)?, fuel)?)));
    15 => StringCharCodeAt [String, Number] [] None, Number, None,
        Execute::Text(|args, fuel| Ok(Answer::Number(source(args, 0)?.char_code_at(position(args, 1)?, fuel)?
            .map_or(f64::NAN, f64::from))));
    16 => StringCodePointAt [String, Number] [] None, Optional(&Number), None,
        Execute::Text(|args, fuel| Ok(source(args, 0)?.code_point_at(position(args, 1)?, fuel)?
            .map_or(Answer::Absent, |point| Answer::Number(f64::from(point)))));
    17 => StringSlice [String] [Number, Number] None, String, None,
        Execute::Text(|args, fuel| Ok(Answer::Text(source(args, 0)?.slice(
            position_or(args, 1, 0.0)?, optional_position(args, 2)?, fuel)?)));
    18 => StringSubstring [String, Number] [Number] None, String, None,
        Execute::Text(|args, fuel| Ok(Answer::Text(source(args, 0)?.substring(
            position(args, 1)?, optional_position(args, 2)?, fuel)?)));
    19 => StringIndexOf [String, String] [Number] None, Number, None,
        Execute::Text(|args, fuel| Ok(found(source(args, 0)?.index_of(
            source(args, 1)?, position_or(args, 2, 0.0)?, fuel)?)));
    20 => StringLastIndexOf [String, String] [Number] None, Number, None,
        Execute::Text(|args, fuel| Ok(found(source(args, 0)?.last_index_of(
            source(args, 1)?, optional_position(args, 2)?, fuel)?)));
    21 => StringIncludes [String, String] [Number] None, Bool, None,
        Execute::Text(|args, fuel| Ok(Answer::Bool(source(args, 0)?.index_of(
            source(args, 1)?, position_or(args, 2, 0.0)?, fuel)?.is_some())));
    22 => StringStartsWith [String, String] [Number] None, Bool, None,
        Execute::Text(|args, fuel| Ok(Answer::Bool(source(args, 0)?.starts_with(
            source(args, 1)?, position_or(args, 2, 0.0)?, fuel)?)));
    23 => StringEndsWith [String, String] [Number] None, Bool, None,
        Execute::Text(|args, fuel| Ok(Answer::Bool(source(args, 0)?.ends_with(
            source(args, 1)?, optional_position(args, 2)?, fuel)?)));
    24 => StringTrim [String] [] None, String, None,
        Execute::Direct(|args, fuel| Ok(string_value(text(&args, 0)?.trim(true, true, fuel)?)));
    25 => StringTrimStart [String] [] None, String, None,
        Execute::Direct(|args, fuel| Ok(string_value(text(&args, 0)?.trim(true, false, fuel)?)));
    26 => StringTrimEnd [String] [] None, String, None,
        Execute::Direct(|args, fuel| Ok(string_value(text(&args, 0)?.trim(false, true, fuel)?)));
    27 => StringLowerCase [String] [] None, String, None,
        Execute::Direct(|args, fuel| Ok(string_value(text(&args, 0)?.case(false, fuel)?)));
    28 => StringUpperCase [String] [] None, String, None,
        Execute::Direct(|args, fuel| Ok(string_value(text(&args, 0)?.case(true, fuel)?)));
    29 => StringPadStart [String, Number] [String] None, String, None,
        Execute::Direct(|args, fuel| pad(&args, true, fuel));
    30 => StringPadEnd [String, Number] [String] None, String, None,
        Execute::Direct(|args, fuel| pad(&args, false, fuel));
    31 => StringRepeat [String, Number] [] None, String, None,
        Execute::Direct(|args, fuel| Ok(string_value(text(&args, 0)?.repeat(number(&args, 1)?, fuel)?)));
    32 => StringSplit [String] [String, Number] None, STRINGS, None,
        Execute::Direct(|args, fuel| {
            let separator = (args.len() > 1).then(|| text(&args, 1)).transpose()?;
            let limit = optional_number(&args, 2)?.map(|n| n.trunc().rem_euclid(4_294_967_296.0) as u32);
            Ok(strings(text(&args, 0)?.split(separator.as_ref(), limit, fuel)?))
        });
    33 => StringReplace [String, String, String] [] None, String, None,
        Execute::Direct(|args, fuel| replace(&args, false, fuel));
    34 => StringReplaceAll [String, String, String] [] None, String, None,
        Execute::Direct(|args, fuel| replace(&args, true, fuel));
    35 => StringCharacters [String] [] None, STRINGS, None,
        Execute::Direct(|args, fuel| Ok(strings(text(&args, 0)?.characters(fuel)?)));
    36 => StringLess [String, String] [] None, Bool, None,
        Execute::Direct(|args, fuel| Ok(boolean(text(&args, 0)?.compare(&text(&args, 1)?, fuel)?.is_lt())));
    37 => StringGreater [String, String] [] None, Bool, None,
        Execute::Direct(|args, fuel| Ok(boolean(text(&args, 0)?.compare(&text(&args, 1)?, fuel)?.is_gt())));
    38 => NumberConvert [SCALAR] [] None, Number, None,
        Execute::Direct(|args, fuel| Ok(Data::number(numeric::number_from_scalar(scalar(&args, 0)?, fuel)?)));
    39 => NumberParseFloat [String] [] None, Number, None,
        Execute::Direct(|args, fuel| Ok(Data::number(numeric::parse_float(&text(&args, 0)?, fuel)?)));
    40 => NumberParseInt [String, Number] [] None, Number, None,
        Execute::Direct(|args, fuel| Ok(Data::number(numeric::parse_int(&text(&args, 0)?, number(&args, 1)?, fuel)?)));
    41 => NumberToFixed [Number, Number] [] None, String, None,
        Execute::Direct(|args, fuel| Ok(string_value(numeric::to_fixed(number(&args, 0)?, number(&args, 1)?, fuel)?)));
    42 => NumberToString [Number] [] None, String, None,
        Execute::Direct(|args, fuel| Ok(string_value(numeric::to_decimal(number(&args, 0)?, fuel)?)));
    43 => NumberToRadix [Number, Number] [] None, OPTIONAL_STRING, None,
        Execute::Direct(|args, fuel| Ok(maybe_text(numeric::to_radix(number(&args, 0)?, number(&args, 1)?, fuel)?)));
    44 => NumberIsFinite [TEST_NUMBER] [] None, Bool, None, Execute::Predicate(Predicate::Finite);
    45 => NumberIsInteger [TEST_NUMBER] [] None, Bool, None, Execute::Predicate(Predicate::Integer);
    46 => NumberIsNaN [TEST_NUMBER] [] None, Bool, None, Execute::Predicate(Predicate::Nan);
    47 => NumberIsSafeInteger [TEST_NUMBER] [] None, Bool, None, Execute::Predicate(Predicate::SafeInteger);
    48 => MathAbs [Number] [] None, Number, None, Execute::Unary(Unary::Abs);
    49 => MathCeil [Number] [] None, Number, None, Execute::Unary(Unary::Ceil);
    50 => MathFloor [Number] [] None, Number, None, Execute::Unary(Unary::Floor);
    51 => MathRound [Number] [] None, Number, None, Execute::Unary(Unary::Round);
    52 => MathTrunc [Number] [] None, Number, None, Execute::Unary(Unary::Trunc);
    53 => MathSign [Number] [] None, Number, None, Execute::Unary(Unary::Sign);
    54 => MathSqrt [Number] [] None, Number, None, Execute::Unary(Unary::Sqrt);
    55 => MathExp [Number] [] None, Number, None, Execute::Approximation(Approximation::Exp);
    56 => MathLog [Number] [] None, Number, None, Execute::Approximation(Approximation::Log);
    57 => MathLog2 [Number] [] None, Number, None, Execute::Approximation(Approximation::Log2);
    58 => MathLog10 [Number] [] None, Number, None, Execute::Approximation(Approximation::Log10);
    59 => MathPower [Number, Number] [] None, Number, None,
        Execute::Direct(|args, fuel| Ok(Data::number(numeric::power(number(&args, 0)?, number(&args, 1)?, fuel)?)));
    60 => MathMin [] [] Some(Number), Number, None,
        Execute::Direct(|args, fuel| Ok(Data::number(numeric::extremum(&numbers(&args)?, false, fuel)?)));
    61 => MathMax [] [] Some(Number), Number, None,
        Execute::Direct(|args, fuel| Ok(Data::number(numeric::extremum(&numbers(&args)?, true, fuel)?)));
    62 => MathHypot [] [] Some(Number), Number, None,
        Execute::Direct(|args, fuel| Ok(Data::number(numeric::hypot(&numbers(&args)?, fuel)?)));
    63 => IntConvert [SCALAR] [] None, Int, None,
        Execute::Direct(|args, fuel| Ok(Data::Scalar(ScalarValue::Int(numeric::integer_from_scalar(scalar(&args, 0)?, fuel)?))));
    64 => IntToString [Int] [] None, String, None,
        Execute::Direct(|args, fuel| Ok(Data::text(&numeric::format_integer(integer(&args, 0)?, fuel)?)));
    65 => IntAsInt64 [Int] [] None, Int, None,
        Execute::Direct(|args, fuel| Ok(Data::Scalar(ScalarValue::Int(numeric::as_int64(integer(&args, 0)?, fuel)?))));
    66 => IntPower [Int, Int] [] None, Int, None,
        Execute::Direct(|args, fuel| Ok(Data::Scalar(ScalarValue::Int(numeric::integer_power(
            integer(&args, 0)?, integer(&args, 1)?, fuel)?))));
    67 => IntShiftLeft [Int, Int] [] None, Int, None,
        Execute::Direct(|args, fuel| int_shift(&args, true, fuel));
    68 => IntShiftRight [Int, Int] [] None, Int, None,
        Execute::Direct(|args, fuel| int_shift(&args, false, fuel));
    69 => ArrayFromArray [ARRAY] [] None, ARRAY, None, Execute::Collection(ProfileCollection::Array(ArrayOp::FromIterable));
    70 => ArrayFromString [String] [] None, STRINGS, None, Execute::Collection(ProfileCollection::Array(ArrayOp::FromIterable));
    71 => ArrayLiteral [ARRAY] [] None, ARRAY, None, Execute::Collection(ProfileCollection::Array(ArrayOp::Identity));
    72 => ArrayValues [ARRAY] [] None, ARRAY, None, Execute::Collection(ProfileCollection::Array(ArrayOp::Identity));
    73 => ArraySpread [ARRAY] [] None, ARRAY, None, Execute::Collection(ProfileCollection::Array(ArrayOp::Identity));
    74 => ArrayLength [ARRAY] [] None, Number, None, Execute::Collection(ProfileCollection::Array(ArrayOp::Length));
    75 => ArrayKeys [ARRAY] [] None, Array(&Number), None, Execute::Collection(ProfileCollection::Array(ArrayOp::Keys));
    76 => ArrayEntries [ARRAY] [] None, Array(&Record(&[Number, ITEM])), None,
        Execute::Direct(|args, fuel| entries(ProfileCollection::Array(ArrayOp::Entries), args, fuel));
    77 => ArrayDestructure [ARRAY] [] None, Record(&[OPTIONAL_ITEM, ARRAY]), None, Execute::Collection(ProfileCollection::Array(ArrayOp::Destructure));
    78 => ArrayIndex [ARRAY, Number] [] None, OPTIONAL_ITEM, None, Execute::Collection(ProfileCollection::Array(ArrayOp::Index));
    79 => ArrayAt [ARRAY, Number] [] None, OPTIONAL_ITEM, None, Execute::Collection(ProfileCollection::Array(ArrayOp::At));
    80 => ArrayIncludes [Array(&SCALAR), SCALAR] [Number] None, Bool, None, Execute::Collection(ProfileCollection::Array(ArrayOp::Includes));
    81 => ArrayIndexOf [Array(&SCALAR), SCALAR] [Number] None, Number, None, Execute::Collection(ProfileCollection::Array(ArrayOp::IndexOf));
    82 => ArrayLastIndexOf [Array(&SCALAR), SCALAR] [Number] None, Number, None, Execute::Collection(ProfileCollection::Array(ArrayOp::LastIndexOf));
    83 => ArraySortText [STRINGS] [] None, STRINGS, None, Execute::Collection(ProfileCollection::Array(ArrayOp::SortText));
    84 => ArraySort [ARRAY] [] None, ARRAY, None, Execute::Collection(ProfileCollection::Array(ArrayOp::Sort));
    85 => ArrayToSorted [ARRAY] [] None, ARRAY, None, Execute::Collection(ProfileCollection::Array(ArrayOp::Sort));
    86 => ArrayReverse [ARRAY] [] None, ARRAY, None, Execute::Collection(ProfileCollection::Array(ArrayOp::Reverse));
    87 => ArrayToReversed [ARRAY] [] None, ARRAY, None, Execute::Collection(ProfileCollection::Array(ArrayOp::Reverse));
    88 => ArrayPop [ARRAY] [] None, Record(&[OPTIONAL_ITEM, ARRAY]), None, Execute::Collection(ProfileCollection::Array(ArrayOp::Pop));
    89 => ArrayShift [ARRAY] [] None, Record(&[OPTIONAL_ITEM, ARRAY]), None, Execute::Collection(ProfileCollection::Array(ArrayOp::Shift));
    90 => ArraySlice [ARRAY] [Number, Number] None, ARRAY, None, Execute::Collection(ProfileCollection::Array(ArrayOp::Slice));
    91 => ArraySplice [ARRAY] [Number, Number] Some(ITEM), Record(&[ARRAY, ARRAY]), None, Execute::Collection(ProfileCollection::Array(ArrayOp::Splice));
    92 => ArrayToSpliced [ARRAY] [Number, Number] Some(ITEM), ARRAY, None, Execute::Collection(ProfileCollection::Array(ArrayOp::ToSpliced));
    93 => ArrayWith [ARRAY, Number, ITEM] [] None, ARRAY, None, Execute::Collection(ProfileCollection::Array(ArrayOp::With));
    94 => ArrayConcat [ARRAY] [] Some(Either(&ARRAY, &NonArrayVariable)), ARRAY, None, Execute::Collection(ProfileCollection::Array(ArrayOp::Concat));
    95 => ArrayPush [ARRAY] [] Some(ITEM), Record(&[Number, ARRAY]), None, Execute::Collection(ProfileCollection::Array(ArrayOp::Push));
    96 => ArrayUnshift [ARRAY] [] Some(ITEM), Record(&[Number, ARRAY]), None, Execute::Collection(ProfileCollection::Array(ArrayOp::Unshift));
    97 => ArrayFill [ARRAY, ITEM] [Number, Number] None, ARRAY, None, Execute::Collection(ProfileCollection::Array(ArrayOp::Fill));
    98 => ArrayFlat [Array(&ARRAY)] [] None, ARRAY, None, Execute::Collection(ProfileCollection::Array(ArrayOp::Flat));
    99 => ArrayJoin [ARRAY] [String] None, String, None, Execute::Collection(ProfileCollection::Array(ArrayOp::Join));
    100 => RecordLiteral [RECORD] [] None, RECORD, None, Execute::Collection(ProfileCollection::Record("literal"));
    101 => RecordSpread [RECORD] [] None, RECORD, None, Execute::Collection(ProfileCollection::Record("spread"));
    102 => RecordRead [HOMOGENEOUS_RECORD, String] [] None, OPTIONAL_ITEM, None, Execute::Collection(ProfileCollection::Record("read"));
    103 => RecordDestructure [HOMOGENEOUS_RECORD, String] [] None,
        Record(&[OPTIONAL_ITEM, RecordRest]), None, Execute::Collection(ProfileCollection::Record("destructure"));
    104 => RecordKeys [RECORD] [] None, STRINGS, None, Execute::Collection(ProfileCollection::Record("Object.keys"));
    105 => RecordValues [HOMOGENEOUS_RECORD] [] None, ARRAY, None, Execute::Collection(ProfileCollection::Record("Object.values"));
    106 => RecordEntries [HOMOGENEOUS_RECORD] [] None, Array(&Record(&[String, ITEM])), None,
        Execute::Direct(|args, fuel| entries(ProfileCollection::Record("Object.entries"), args, fuel));
    107 => RecordAssign [RECORD] [] Some(RECORD), RECORD, None, Execute::Collection(ProfileCollection::Record("Object.assign"));
    108 => BytesFromBase64 [String, Bool] [] None, Bytes, None, Execute::Direct(bytes::from_base64);
    109 => BytesFromHex [String] [] None, Bytes, None, Execute::Direct(bytes::from_hex);
    110 => BytesToBase64 [Bytes, Bool, Bool] [] None, String, None, Execute::Direct(bytes::to_base64);
    111 => BytesToHex [Bytes] [] None, String, None, Execute::Direct(bytes::to_hex);
    112 => BytesFromText [String] [] None, Bytes, None, Execute::Direct(bytes::encode);
    113 => BytesToText [Bytes, Bool, Bool] [] None, String, None, Execute::Direct(bytes::decode);
    114 => HtmlToMarkdown [String] [] None, String, None,
        Execute::Direct(|args, fuel| Ok(string_value(markdown::from_html(&text(&args, 0)?, fuel)?)));
    115 => BytesSha256 [Bytes] [] None, Bytes, None, Execute::Direct(bytes::sha256);
    116 => TimeZoneName [String] [] None, OPTIONAL_STRING, None,
        Execute::Direct(|args, fuel| Ok(time_zone::identifier(&text(&args, 0)?, fuel)?
            .map_or(collections::UNDEFINED, |name| Data::text(&name))));
    117 => TimeZoneOffset [String, Number] [] None, Optional(&Number), None,
        Execute::Direct(|args, fuel| Ok(time_zone::offset(&text(&args, 0)?, number(&args, 1)?, fuel)?
            .map_or(collections::UNDEFINED, |seconds| Data::number(seconds as f64))));
    118 => TimeZoneInstant [String, Number, Bool] [] None, Optional(&Number), None,
        Execute::Direct(|args, fuel| {
            let start = *scalar(&args, 2)? == ScalarValue::Bool(true);
            Ok(time_zone::instant(&text(&args, 0)?, number(&args, 1)?, start, fuel)?
                .map_or(collections::UNDEFINED, Data::number))
        });
    119 => ParseMail [Bytes] [] None, MAIL, None, Execute::Direct(mail::parse);
}

/// Looks up an operation by its portable profile ID.
pub fn operation(id: u32) -> Option<&'static Operation> {
    OPERATIONS
        .binary_search_by_key(&id, |entry| entry.id as u32)
        .ok()
        .map(|index| &OPERATIONS[index])
}

/// Executes an entries operation and encodes each pair as a profile record
/// whose UTF-16 keys name the IR field IDs `0` (key) and `1` (value).
fn entries(family: ProfileCollection, args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let Data::Array(pairs) = family.run(args, fuel)? else {
        return Err(Error::InvalidOperands);
    };
    // Each record adds two one-unit field names to the pair's weight.
    fuel.charge((pairs.len() * 2 * size_of::<u16>()) as u64)?;
    let mut records = Vec::with_capacity(pairs.len());
    for pair in pairs {
        let Data::Array(pair) = pair else {
            return Err(Error::InvalidOperands);
        };
        let [key, value]: [Data; 2] = pair.try_into().map_err(|_| Error::InvalidOperands)?;
        records.push(Data::Record(vec![
            (vec![u16::from(b'0')], key),
            (vec![u16::from(b'1')], value),
        ]));
    }
    let output = Data::Array(records);
    output.weight()?;
    Ok(output)
}

fn scalar(args: &[Data], at: usize) -> Result<&ScalarValue> {
    match args.get(at) {
        Some(Data::Scalar(value)) => Ok(value),
        _ => Err(Error::InvalidOperands),
    }
}

fn number(args: &[Data], at: usize) -> Result<f64> {
    match scalar(args, at)? {
        ScalarValue::Number(bits) => Ok(f64::from_bits(*bits)),
        _ => Err(Error::InvalidOperands),
    }
}

fn numbers(args: &[Data]) -> Result<Vec<f64>> {
    (0..args.len()).map(|at| number(args, at)).collect()
}

fn optional_number(args: &[Data], at: usize) -> Result<Option<f64>> {
    (at < args.len()).then(|| number(args, at)).transpose()
}

fn integer(args: &[Data], at: usize) -> Result<i64> {
    match scalar(args, at)? {
        ScalarValue::Int(value) => Ok(*value),
        _ => Err(Error::InvalidOperands),
    }
}

fn text(args: &[Data], at: usize) -> Result<Text> {
    match scalar(args, at)? {
        ScalarValue::String(units) => Ok(Text::from_utf16(units)),
        _ => Err(Error::InvalidOperands),
    }
}

fn source<'a>(args: &'a [Operand<'_>], at: usize) -> Result<&'a Text> {
    match args.get(at) {
        Some(Operand::Text(text)) => Ok(text),
        _ => Err(Error::InvalidOperands),
    }
}

fn position(args: &[Operand<'_>], at: usize) -> Result<f64> {
    match args.get(at) {
        Some(Operand::Number(value)) => Ok(*value),
        _ => Err(Error::InvalidOperands),
    }
}

fn optional_position(args: &[Operand<'_>], at: usize) -> Result<Option<f64>> {
    (at < args.len()).then(|| position(args, at)).transpose()
}

fn position_or(args: &[Operand<'_>], at: usize, default: f64) -> Result<f64> {
    Ok(optional_position(args, at)?.unwrap_or(default))
}

fn part(text: Option<Text>) -> Answer {
    text.map_or(Answer::Absent, Answer::Text)
}

fn found(at: Option<usize>) -> Answer {
    Answer::Number(at.map_or(-1.0, |at| at as f64))
}

fn boolean(value: bool) -> Data {
    Data::Scalar(ScalarValue::Bool(value))
}

fn units(value: Vec<u16>) -> Data {
    Data::Scalar(ScalarValue::String(value))
}

fn string_value(text: Text) -> Data {
    units(text.to_utf16())
}

fn maybe_text(text: Option<Text>) -> Data {
    text.map_or(collections::UNDEFINED, string_value)
}

fn strings(texts: Vec<Text>) -> Data {
    Data::Array(texts.into_iter().map(string_value).collect())
}

fn pad(args: &[Data], start: bool, fuel: &mut Fuel) -> Result<Data> {
    let filler = (args.len() > 2).then(|| text(args, 2)).transpose()?;
    Ok(string_value(text(args, 0)?.pad(
        number(args, 1)?,
        filler.as_ref(),
        start,
        fuel,
    )?))
}

fn replace(args: &[Data], all: bool, fuel: &mut Fuel) -> Result<Data> {
    Ok(string_value(text(args, 0)?.replace(
        &text(args, 1)?,
        &text(args, 2)?,
        all,
        fuel,
    )?))
}

fn int_shift(args: &[Data], left: bool, fuel: &mut Fuel) -> Result<Data> {
    let value = numeric::integer_shift(integer(args, 0)?, integer(args, 1)?, left, fuel)?;
    Ok(Data::Scalar(ScalarValue::Int(value)))
}
