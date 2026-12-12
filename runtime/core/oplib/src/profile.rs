//! Bootstrap library operation IDs, type signatures, and entry points.

use crate::{
    Fuel,
    collections::{self, Data, Error, Family},
    numeric::{self, Approximation, Predicate, Unary},
    text::Text,
    value::ScalarValue,
};

type Result<T> = std::result::Result<T, Error>;
type Execute = fn(Vec<Data>, Option<RegExp<'_>>, &mut Fuel) -> Result<Data>;

/// A type pattern over the plan's local value types. Repeated variables bind one type.
#[derive(Clone, Copy)]
pub enum Shape {
    Bool,
    Int,
    Number,
    String,
    Null,
    ScalarVariable,
    NonArrayVariable,
    Variable,
    RecordVariable,
    RecordOf(&'static Shape),
    RecordRest,
    Array(&'static Shape),
    Optional(&'static Shape),
    Nullable(&'static Shape),
    Record(&'static [Shape]),
    Either(&'static Shape, &'static Shape),
    RegExpGroups,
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
        (self.execute)(args, regex, fuel)
    }
}

use Shape::*;

const ITEM: Shape = Variable;
const SCALAR: Shape = ScalarVariable;
const ARRAY: Shape = Array(&ITEM);
const OPTIONAL_ITEM: Shape = Optional(&ITEM);
const RECORD: Shape = RecordVariable;
const HOMOGENEOUS_RECORD: Shape = RecordOf(&ITEM);
const OPTIONAL_STRING: Shape = Optional(&String);
const STRINGS: Shape = Array(&String);
#[cfg(feature = "text")]
const MATCH: Shape = Record(&[Array(&OPTIONAL_STRING), Number, String, RegExpGroups]);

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

macro_rules! collection {
    ($family:ident, $op:literal) => {
        |args, _, fuel| collections::run(Family::$family, $op, args, fuel)
    };
}

#[cfg(feature = "text")]
macro_rules! regexp {
    ($op:literal) => {
        |mut args, regex, fuel| {
            let regex = regex.ok_or(Error::InvalidOperands)?;
            args.insert(0, units(regex.flags.to_vec()));
            args.insert(0, units(regex.source.to_vec()));
            collections::run_text($op, args, fuel)
        }
    };
}

macro_rules! string {
    (|$args:ident, $fuel:ident| $body:expr) => {
        |$args, _, $fuel| $body
    };
}

macro_rules! number_unary {
    ($op:ident) => {
        |args, _, fuel| Ok(Data::number(Unary::$op.apply(number(&args, 0)?, fuel)?))
    };
}

macro_rules! number_predicate {
    ($op:ident) => {
        |args, _, fuel| Ok(boolean(Predicate::$op.test(number(&args, 0)?, fuel)?))
    };
}

macro_rules! number_approximation {
    ($op:ident) => {
        |args, _, fuel| {
            Ok(Data::number(
                Approximation::$op.apply(number(&args, 0)?, fuel)?,
            ))
        }
    };
}

profile! {
    0 => StringLength [String] [] None, Number, None,
        string!(|args, fuel| Ok(Data::number(text(&args, 0)?.length(fuel)? as f64)));
    1 => StringConcat [String, String] [] Some(String), String, None,
        string!(|args, fuel| {
            let mut output = text(&args, 0)?;
            for index in 1..args.len() {
                output = output.concat(&text(&args, index)?, fuel)?;
            }
            Ok(string_value(output))
        });
    2 => StringCharAt [String, Number] [] None, String, None,
        string!(|args, fuel| Ok(string_value(text(&args, 0)?.char_at(number(&args, 1)?, fuel)?)));
    #[cfg(feature = "text")]
    3 => RegExpTest [String] [] None, Bool, Any, regexp!("test");
    #[cfg(feature = "text")]
    4 => RegExpSearch [String] [] None, Number, Any, regexp!("search");
    #[cfg(feature = "text")]
    5 => StringNormalize [String, String] [] None, String, None,
        |args, _, fuel| collections::run_text("normalize", args, fuel);
    #[cfg(feature = "text")]
    6 => RegExpExec [String] [] None, Nullable(&MATCH), Any, regexp!("exec");
    #[cfg(feature = "text")]
    7 => RegExpMatch [String] [] None, Nullable(&MATCH), NonGlobal, regexp!("match");
    #[cfg(feature = "text")]
    8 => RegExpMatchGlobal [String] [] None, Nullable(&STRINGS), Global, regexp!("match");
    #[cfg(feature = "text")]
    9 => RegExpMatchAll [String] [] None, Array(&MATCH), Global, regexp!("matchAll");
    #[cfg(feature = "text")]
    10 => RegExpSplit [String] [Number] None, Array(&OPTIONAL_STRING), Any, regexp!("split");
    #[cfg(feature = "text")]
    11 => RegExpReplace [String, String] [] None, String, Any, regexp!("replace");
    #[cfg(feature = "text")]
    12 => RegExpReplaceAll [String, String] [] None, String, Global, regexp!("replaceAll");
    13 => StringIndex [String, Number] [] None, OPTIONAL_STRING, None,
        string!(|args, fuel| Ok(maybe_text(text(&args, 0)?.index(number(&args, 1)?, fuel)?)));
    14 => StringAt [String, Number] [] None, OPTIONAL_STRING, None,
        string!(|args, fuel| Ok(maybe_text(text(&args, 0)?.at(number(&args, 1)?, fuel)?)));
    15 => StringCharCodeAt [String, Number] [] None, Number, None,
        string!(|args, fuel| Ok(Data::number(text(&args, 0)?.char_code_at(number(&args, 1)?, fuel)?
            .map_or(f64::NAN, f64::from))));
    16 => StringCodePointAt [String, Number] [] None, Optional(&Number), None,
        string!(|args, fuel| Ok(text(&args, 0)?.code_point_at(number(&args, 1)?, fuel)?
            .map_or(collections::UNDEFINED, |point| Data::number(f64::from(point)))));
    17 => StringSlice [String] [Number, Number] None, String, None,
        string!(|args, fuel| Ok(string_value(text(&args, 0)?.slice(
            number_or(&args, 1, 0.0)?, optional_number(&args, 2)?, fuel)?)));
    18 => StringSubstring [String, Number] [Number] None, String, None,
        string!(|args, fuel| Ok(string_value(text(&args, 0)?.substring(
            number(&args, 1)?, optional_number(&args, 2)?, fuel)?)));
    19 => StringIndexOf [String, String] [Number] None, Number, None,
        string!(|args, fuel| Ok(index(text(&args, 0)?.index_of(
            &text(&args, 1)?, number_or(&args, 2, 0.0)?, fuel)?)));
    20 => StringLastIndexOf [String, String] [Number] None, Number, None,
        string!(|args, fuel| Ok(index(text(&args, 0)?.last_index_of(
            &text(&args, 1)?, optional_number(&args, 2)?, fuel)?)));
    21 => StringIncludes [String, String] [Number] None, Bool, None,
        string!(|args, fuel| Ok(boolean(text(&args, 0)?.index_of(
            &text(&args, 1)?, number_or(&args, 2, 0.0)?, fuel)?.is_some())));
    22 => StringStartsWith [String, String] [Number] None, Bool, None,
        string!(|args, fuel| Ok(boolean(text(&args, 0)?.starts_with(
            &text(&args, 1)?, number_or(&args, 2, 0.0)?, fuel)?)));
    23 => StringEndsWith [String, String] [Number] None, Bool, None,
        string!(|args, fuel| Ok(boolean(text(&args, 0)?.ends_with(
            &text(&args, 1)?, optional_number(&args, 2)?, fuel)?)));
    24 => StringTrim [String] [] None, String, None,
        string!(|args, fuel| Ok(string_value(text(&args, 0)?.trim(true, true, fuel)?)));
    25 => StringTrimStart [String] [] None, String, None,
        string!(|args, fuel| Ok(string_value(text(&args, 0)?.trim(true, false, fuel)?)));
    26 => StringTrimEnd [String] [] None, String, None,
        string!(|args, fuel| Ok(string_value(text(&args, 0)?.trim(false, true, fuel)?)));
    27 => StringLowerCase [String] [] None, String, None,
        string!(|args, fuel| Ok(string_value(text(&args, 0)?.case(false, fuel)?)));
    28 => StringUpperCase [String] [] None, String, None,
        string!(|args, fuel| Ok(string_value(text(&args, 0)?.case(true, fuel)?)));
    29 => StringPadStart [String, Number] [String] None, String, None,
        string!(|args, fuel| pad(&args, true, fuel));
    30 => StringPadEnd [String, Number] [String] None, String, None,
        string!(|args, fuel| pad(&args, false, fuel));
    31 => StringRepeat [String, Number] [] None, String, None,
        string!(|args, fuel| Ok(string_value(text(&args, 0)?.repeat(number(&args, 1)?, fuel)?)));
    32 => StringSplit [String] [String, Number] None, STRINGS, None,
        string!(|args, fuel| {
            let separator = (args.len() > 1).then(|| text(&args, 1)).transpose()?;
            let limit = optional_number(&args, 2)?.map(|n| n.trunc().rem_euclid(4_294_967_296.0) as u32);
            Ok(strings(text(&args, 0)?.split(separator.as_ref(), limit, fuel)?))
        });
    33 => StringReplace [String, String, String] [] None, String, None,
        string!(|args, fuel| replace(&args, false, fuel));
    34 => StringReplaceAll [String, String, String] [] None, String, None,
        string!(|args, fuel| replace(&args, true, fuel));
    35 => StringCharacters [String] [] None, STRINGS, None,
        string!(|args, fuel| Ok(strings(text(&args, 0)?.characters(fuel)?)));
    36 => StringLess [String, String] [] None, Bool, None,
        string!(|args, fuel| Ok(boolean(text(&args, 0)?.compare(&text(&args, 1)?, fuel)?.is_lt())));
    37 => StringGreater [String, String] [] None, Bool, None,
        string!(|args, fuel| Ok(boolean(text(&args, 0)?.compare(&text(&args, 1)?, fuel)?.is_gt())));
    38 => NumberConvert [SCALAR] [] None, Number, None,
        |args, _, fuel| Ok(Data::number(numeric::number_from_scalar(scalar(&args, 0)?, fuel)?));
    39 => NumberParseFloat [String] [] None, Number, None,
        |args, _, fuel| Ok(Data::number(numeric::parse_float(&text(&args, 0)?, fuel)?));
    40 => NumberParseInt [String, Number] [] None, Number, None,
        |args, _, fuel| Ok(Data::number(numeric::parse_int(&text(&args, 0)?, number(&args, 1)?, fuel)?));
    41 => NumberToFixed [Number, Number] [] None, String, None,
        |args, _, fuel| Ok(string_value(numeric::to_fixed(number(&args, 0)?, number(&args, 1)?, fuel)?));
    42 => NumberToString [Number] [] None, String, None,
        |args, _, fuel| Ok(string_value(numeric::to_decimal(number(&args, 0)?, fuel)?));
    43 => NumberToRadix [Number, Number] [] None, OPTIONAL_STRING, None,
        |args, _, fuel| Ok(maybe_text(numeric::to_radix(number(&args, 0)?, number(&args, 1)?, fuel)?));
    44 => NumberIsFinite [Number] [] None, Bool, None, number_predicate!(Finite);
    45 => NumberIsInteger [Number] [] None, Bool, None, number_predicate!(Integer);
    46 => NumberIsNaN [Number] [] None, Bool, None, number_predicate!(Nan);
    47 => NumberIsSafeInteger [Number] [] None, Bool, None, number_predicate!(SafeInteger);
    48 => MathAbs [Number] [] None, Number, None, number_unary!(Abs);
    49 => MathCeil [Number] [] None, Number, None, number_unary!(Ceil);
    50 => MathFloor [Number] [] None, Number, None, number_unary!(Floor);
    51 => MathRound [Number] [] None, Number, None, number_unary!(Round);
    52 => MathTrunc [Number] [] None, Number, None, number_unary!(Trunc);
    53 => MathSign [Number] [] None, Number, None, number_unary!(Sign);
    54 => MathSqrt [Number] [] None, Number, None, number_unary!(Sqrt);
    55 => MathExp [Number] [] None, Number, None, number_approximation!(Exp);
    56 => MathLog [Number] [] None, Number, None, number_approximation!(Log);
    57 => MathLog2 [Number] [] None, Number, None, number_approximation!(Log2);
    58 => MathLog10 [Number] [] None, Number, None, number_approximation!(Log10);
    59 => MathPower [Number, Number] [] None, Number, None,
        |args, _, fuel| Ok(Data::number(numeric::power(number(&args, 0)?, number(&args, 1)?, fuel)?));
    60 => MathMin [] [] Some(Number), Number, None,
        |args, _, fuel| Ok(Data::number(numeric::extremum(&numbers(&args)?, false, fuel)?));
    61 => MathMax [] [] Some(Number), Number, None,
        |args, _, fuel| Ok(Data::number(numeric::extremum(&numbers(&args)?, true, fuel)?));
    62 => MathHypot [] [] Some(Number), Number, None,
        |args, _, fuel| Ok(Data::number(numeric::hypot(&numbers(&args)?, fuel)?));
    63 => IntConvert [SCALAR] [] None, Int, None,
        |args, _, fuel| Ok(Data::Scalar(ScalarValue::Int(numeric::integer_from_scalar(scalar(&args, 0)?, fuel)?)));
    64 => IntToString [Int] [] None, String, None,
        |args, _, fuel| Ok(Data::text(&numeric::format_integer(integer(&args, 0)?, fuel)?));
    65 => IntAsInt64 [Int] [] None, Int, None,
        |args, _, fuel| Ok(Data::Scalar(ScalarValue::Int(numeric::as_int64(integer(&args, 0)?, fuel)?)));
    66 => IntPower [Int, Int] [] None, Int, None,
        |args, _, fuel| Ok(Data::Scalar(ScalarValue::Int(numeric::integer_power(
            integer(&args, 0)?, integer(&args, 1)?, fuel)?)));
    67 => IntShiftLeft [Int, Int] [] None, Int, None,
        |args, _, fuel| int_shift(&args, true, fuel);
    68 => IntShiftRight [Int, Int] [] None, Int, None,
        |args, _, fuel| int_shift(&args, false, fuel);
    69 => ArrayFromArray [ARRAY] [] None, ARRAY, None, collection!(Array, "Array.from");
    70 => ArrayFromString [String] [] None, STRINGS, None, collection!(Array, "Array.from");
    71 => ArrayLiteral [ARRAY] [] None, ARRAY, None, collection!(Array, "literal");
    72 => ArrayValues [ARRAY] [] None, ARRAY, None, collection!(Array, "values");
    73 => ArraySpread [ARRAY] [] None, ARRAY, None, collection!(Array, "spread");
    74 => ArrayLength [ARRAY] [] None, Number, None, collection!(Array, "length");
    75 => ArrayKeys [ARRAY] [] None, Array(&Number), None, collection!(Array, "keys");
    76 => ArrayEntries [ARRAY] [] None, Array(&Record(&[Number, ITEM])), None,
        |args, _, fuel| entries(Family::Array, "entries", args, fuel);
    77 => ArrayDestructure [ARRAY] [] None, Record(&[OPTIONAL_ITEM, ARRAY]), None, collection!(Array, "destructure");
    78 => ArrayIndex [ARRAY, Number] [] None, OPTIONAL_ITEM, None, collection!(Array, "index");
    79 => ArrayAt [ARRAY, Number] [] None, OPTIONAL_ITEM, None, collection!(Array, "at");
    80 => ArrayIncludes [Array(&SCALAR), SCALAR] [Number] None, Bool, None, collection!(Array, "includes");
    81 => ArrayIndexOf [Array(&SCALAR), SCALAR] [Number] None, Number, None, collection!(Array, "indexOf");
    82 => ArrayLastIndexOf [Array(&SCALAR), SCALAR] [Number] None, Number, None, collection!(Array, "lastIndexOf");
    83 => ArraySortText [STRINGS] [] None, STRINGS, None, collection!(Array, "sortText");
    84 => ArraySort [ARRAY] [] None, ARRAY, None, collection!(Array, "sort");
    85 => ArrayToSorted [ARRAY] [] None, ARRAY, None, collection!(Array, "toSorted");
    86 => ArrayReverse [ARRAY] [] None, ARRAY, None, collection!(Array, "reverse");
    87 => ArrayToReversed [ARRAY] [] None, ARRAY, None, collection!(Array, "toReversed");
    88 => ArrayPop [ARRAY] [] None, Record(&[OPTIONAL_ITEM, ARRAY]), None, collection!(Array, "pop");
    89 => ArrayShift [ARRAY] [] None, Record(&[OPTIONAL_ITEM, ARRAY]), None, collection!(Array, "shift");
    90 => ArraySlice [ARRAY] [Number, Number] None, ARRAY, None, collection!(Array, "slice");
    91 => ArraySplice [ARRAY] [Number, Number] Some(ITEM), Record(&[ARRAY, ARRAY]), None, collection!(Array, "splice");
    92 => ArrayToSpliced [ARRAY] [Number, Number] Some(ITEM), ARRAY, None, collection!(Array, "toSpliced");
    93 => ArrayWith [ARRAY, Number, ITEM] [] None, ARRAY, None, collection!(Array, "with");
    94 => ArrayConcat [ARRAY] [] Some(Either(&ARRAY, &NonArrayVariable)), ARRAY, None, collection!(Array, "concat");
    95 => ArrayPush [ARRAY] [] Some(ITEM), Record(&[Number, ARRAY]), None, collection!(Array, "push");
    96 => ArrayUnshift [ARRAY] [] Some(ITEM), Record(&[Number, ARRAY]), None, collection!(Array, "unshift");
    97 => ArrayFill [ARRAY, ITEM] [Number, Number] None, ARRAY, None, collection!(Array, "fill");
    98 => ArrayFlat [Array(&ARRAY)] [] None, ARRAY, None, collection!(Array, "flat");
    99 => ArrayJoin [ARRAY] [String] None, String, None, collection!(Array, "join");
    100 => RecordLiteral [RECORD] [] None, RECORD, None, collection!(Record, "literal");
    101 => RecordSpread [RECORD] [] None, RECORD, None, collection!(Record, "spread");
    102 => RecordRead [HOMOGENEOUS_RECORD, String] [] None, OPTIONAL_ITEM, None, collection!(Record, "read");
    103 => RecordDestructure [HOMOGENEOUS_RECORD, String] [] None,
        Record(&[OPTIONAL_ITEM, RecordRest]), None, collection!(Record, "destructure");
    104 => RecordKeys [RECORD] [] None, STRINGS, None, collection!(Record, "Object.keys");
    105 => RecordValues [HOMOGENEOUS_RECORD] [] None, ARRAY, None, collection!(Record, "Object.values");
    106 => RecordEntries [HOMOGENEOUS_RECORD] [] None, Array(&Record(&[String, ITEM])), None,
        |args, _, fuel| entries(Family::Record, "Object.entries", args, fuel);
    107 => RecordAssign [RECORD] [] Some(RECORD), RECORD, None, collection!(Record, "Object.assign");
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
fn entries(family: Family, op: &str, args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let Data::Array(pairs) = collections::run(family, op, args, fuel)? else {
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

fn number_or(args: &[Data], at: usize, default: f64) -> Result<f64> {
    Ok(optional_number(args, at)?.unwrap_or(default))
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

fn boolean(value: bool) -> Data {
    Data::Scalar(ScalarValue::Bool(value))
}

fn units(value: Vec<u16>) -> Data {
    Data::Scalar(ScalarValue::String(value))
}

fn index(value: Option<usize>) -> Data {
    Data::number(value.map_or(-1.0, |index| index as f64))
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
