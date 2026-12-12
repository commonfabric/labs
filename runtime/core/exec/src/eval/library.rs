//! Adapts bootstrap library identifiers to the structured interpreter.

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::LibraryOpId;
use commonfabric_core_oplib::{collections::Family, profile::BootstrapLibraryOp as Op};
use commonfabric_core_reference::plan_exec::LibraryOp;

pub(super) fn bootstrap() -> BTreeMap<LibraryOpId, LibraryOp> {
    [
        (Op::StringLength, LibraryOp::String("length")),
        (Op::StringConcat, LibraryOp::String("concat")),
        (Op::StringCharAt, LibraryOp::String("charAt")),
        (Op::StringNormalize, LibraryOp::String("normalize")),
        (Op::StringCharacters, LibraryOp::String("characters")),
        (Op::RegExpTest, LibraryOp::RegExp("test")),
        (Op::RegExpSearch, LibraryOp::RegExp("search")),
        (Op::RegExpExec, LibraryOp::RegExp("exec")),
        (Op::RegExpMatch, LibraryOp::RegExp("match")),
        (Op::RegExpMatchGlobal, LibraryOp::RegExp("match")),
        (Op::RegExpMatchAll, LibraryOp::RegExp("matchAll")),
        (Op::RegExpSplit, LibraryOp::RegExp("split")),
        (Op::RegExpReplace, LibraryOp::RegExp("replace")),
        (Op::RegExpReplaceAll, LibraryOp::RegExp("replaceAll")),
        (Op::StringIndex, LibraryOp::String("index")),
        (Op::StringAt, LibraryOp::String("at")),
        (Op::StringCharCodeAt, LibraryOp::String("charCodeAt")),
        (Op::StringCodePointAt, LibraryOp::String("codePointAt")),
        (Op::StringSlice, LibraryOp::String("slice")),
        (Op::StringSubstring, LibraryOp::String("substring")),
        (Op::StringIndexOf, LibraryOp::String("indexOf")),
        (Op::StringLastIndexOf, LibraryOp::String("lastIndexOf")),
        (Op::StringIncludes, LibraryOp::String("includes")),
        (Op::StringStartsWith, LibraryOp::String("startsWith")),
        (Op::StringEndsWith, LibraryOp::String("endsWith")),
        (Op::StringTrim, LibraryOp::String("trim")),
        (Op::StringTrimStart, LibraryOp::String("trimStart")),
        (Op::StringTrimEnd, LibraryOp::String("trimEnd")),
        (Op::StringLowerCase, LibraryOp::String("toLowerCase")),
        (Op::StringUpperCase, LibraryOp::String("toUpperCase")),
        (Op::StringPadStart, LibraryOp::String("padStart")),
        (Op::StringPadEnd, LibraryOp::String("padEnd")),
        (Op::StringRepeat, LibraryOp::String("repeat")),
        (Op::StringSplit, LibraryOp::String("split")),
        (Op::StringReplace, LibraryOp::String("replace")),
        (Op::StringReplaceAll, LibraryOp::String("replaceAll")),
        (Op::NumberConvert, LibraryOp::Numeric("Number")),
        (Op::NumberParseFloat, LibraryOp::Numeric("parseFloat")),
        (Op::NumberParseInt, LibraryOp::Numeric("parseInt")),
        (Op::NumberToFixed, LibraryOp::Numeric("toFixed")),
        (Op::NumberToString, LibraryOp::Numeric("toString")),
        (Op::NumberIsFinite, LibraryOp::Numeric("isFinite")),
        (Op::NumberIsInteger, LibraryOp::Numeric("isInteger")),
        (Op::NumberIsNaN, LibraryOp::Numeric("isNaN")),
        (Op::NumberIsSafeInteger, LibraryOp::Numeric("isSafeInteger")),
        (Op::MathAbs, LibraryOp::Numeric("abs")),
        (Op::MathCeil, LibraryOp::Numeric("ceil")),
        (Op::MathFloor, LibraryOp::Numeric("floor")),
        (Op::MathRound, LibraryOp::Numeric("round")),
        (Op::MathTrunc, LibraryOp::Numeric("trunc")),
        (Op::MathSign, LibraryOp::Numeric("sign")),
        (Op::MathSqrt, LibraryOp::Numeric("sqrt")),
        (Op::MathExp, LibraryOp::Numeric("exp")),
        (Op::MathLog, LibraryOp::Numeric("log")),
        (Op::MathLog2, LibraryOp::Numeric("log2")),
        (Op::MathLog10, LibraryOp::Numeric("log10")),
        (Op::MathPower, LibraryOp::Numeric("pow")),
        (Op::MathMin, LibraryOp::Numeric("min")),
        (Op::MathMax, LibraryOp::Numeric("max")),
        (Op::MathHypot, LibraryOp::Numeric("hypot")),
        (Op::IntConvert, LibraryOp::Numeric("BigInt")),
        (Op::IntToString, LibraryOp::Numeric("toString")),
        (
            Op::ArrayFromArray,
            LibraryOp::Collection(Family::Array, "Array.from"),
        ),
        (
            Op::ArrayFromString,
            LibraryOp::Collection(Family::Array, "Array.from"),
        ),
        (
            Op::ArrayLiteral,
            LibraryOp::Collection(Family::Array, "literal"),
        ),
        (
            Op::ArrayValues,
            LibraryOp::Collection(Family::Array, "values"),
        ),
        (
            Op::ArraySpread,
            LibraryOp::Collection(Family::Array, "spread"),
        ),
        (
            Op::ArrayLength,
            LibraryOp::Collection(Family::Array, "length"),
        ),
        (Op::ArrayKeys, LibraryOp::Collection(Family::Array, "keys")),
        (
            Op::ArrayDestructure,
            LibraryOp::Collection(Family::Array, "destructure"),
        ),
        (
            Op::ArrayIndex,
            LibraryOp::Collection(Family::Array, "index"),
        ),
        (Op::ArrayAt, LibraryOp::Collection(Family::Array, "at")),
        (
            Op::ArrayIncludes,
            LibraryOp::Collection(Family::Array, "includes"),
        ),
        (
            Op::ArrayIndexOf,
            LibraryOp::Collection(Family::Array, "indexOf"),
        ),
        (
            Op::ArrayLastIndexOf,
            LibraryOp::Collection(Family::Array, "lastIndexOf"),
        ),
        (
            Op::ArraySortText,
            LibraryOp::Collection(Family::Array, "sortText"),
        ),
        (Op::ArraySort, LibraryOp::Collection(Family::Array, "sort")),
        (
            Op::ArrayToSorted,
            LibraryOp::Collection(Family::Array, "toSorted"),
        ),
        (
            Op::ArrayReverse,
            LibraryOp::Collection(Family::Array, "reverse"),
        ),
        (
            Op::ArrayToReversed,
            LibraryOp::Collection(Family::Array, "toReversed"),
        ),
        (Op::ArrayPop, LibraryOp::Collection(Family::Array, "pop")),
        (
            Op::ArrayShift,
            LibraryOp::Collection(Family::Array, "shift"),
        ),
        (
            Op::ArraySlice,
            LibraryOp::Collection(Family::Array, "slice"),
        ),
        (
            Op::ArraySplice,
            LibraryOp::Collection(Family::Array, "splice"),
        ),
        (
            Op::ArrayToSpliced,
            LibraryOp::Collection(Family::Array, "toSpliced"),
        ),
        (Op::ArrayWith, LibraryOp::Collection(Family::Array, "with")),
        (
            Op::ArrayConcat,
            LibraryOp::Collection(Family::Array, "concat"),
        ),
        (Op::ArrayPush, LibraryOp::Collection(Family::Array, "push")),
        (
            Op::ArrayUnshift,
            LibraryOp::Collection(Family::Array, "unshift"),
        ),
        (Op::ArrayFill, LibraryOp::Collection(Family::Array, "fill")),
        (Op::ArrayFlat, LibraryOp::Collection(Family::Array, "flat")),
        (Op::ArrayJoin, LibraryOp::Collection(Family::Array, "join")),
        (
            Op::RecordLiteral,
            LibraryOp::Collection(Family::Record, "literal"),
        ),
        (
            Op::RecordSpread,
            LibraryOp::Collection(Family::Record, "spread"),
        ),
        (
            Op::RecordRead,
            LibraryOp::Collection(Family::Record, "read"),
        ),
        (
            Op::RecordDestructure,
            LibraryOp::Collection(Family::Record, "destructure"),
        ),
        (
            Op::RecordKeys,
            LibraryOp::Collection(Family::Record, "Object.keys"),
        ),
        (
            Op::RecordValues,
            LibraryOp::Collection(Family::Record, "Object.values"),
        ),
        (
            Op::RecordAssign,
            LibraryOp::Collection(Family::Record, "Object.assign"),
        ),
    ]
    .into_iter()
    .map(|(id, op)| (LibraryOpId(id as u32), op))
    .collect()
}
