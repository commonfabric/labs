//! Executable profile identity and the typed signatures of its library operations.

use super::*;

/// SHA-256 of the versioned profile name `commonfabric.compiled-row.bootstrap.v1`.
pub const BOOTSTRAP_EXECUTION_PROFILE: ProfileHash = ProfileHash([
    0xda, 0xf0, 0x7a, 0xfa, 0x2a, 0x35, 0x4e, 0x67, 0xbf, 0xcd, 0xc6, 0x48, 0x70, 0x3a, 0x7c, 0x00,
    0x0d, 0x24, 0xe0, 0xa5, 0xac, 0xef, 0x4d, 0xa9, 0x9a, 0x78, 0x3c, 0xc0, 0xab, 0x9e, 0x49, 0xef,
]);

/// An operation identifier in the bootstrap execution profile.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum BootstrapLibraryOp {
    StringLength = 0,
    StringConcat = 1,
    StringCharAt = 2,
    RegExpTest = 3,
    RegExpSearch = 4,
}

pub(super) struct Signature {
    pub arguments: &'static [TypeDef],
    pub result: TypeDef,
    pub regex: bool,
}

pub(super) fn library_signature(id: LibraryOpId) -> Check<Signature> {
    use BootstrapLibraryOp::*;
    use TypeDef::{Bool, Number, String};

    let (arguments, result, regex): (&[_], _, _) = match id.0 {
        n if n == StringLength as u32 => (&[String], Number, false),
        n if n == StringConcat as u32 => (&[String, String], String, false),
        n if n == StringCharAt as u32 => (&[String, Number], String, false),
        n if n == RegExpTest as u32 => (&[String], Bool, true),
        n if n == RegExpSearch as u32 => (&[String], Number, true),
        _ => return Err(PlanRejection::UnknownLibraryOperation(id)),
    };
    Ok(Signature {
        arguments,
        result,
        regex,
    })
}
