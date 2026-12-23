//! Lowers the conversions between bytes and text.

use commonfabric_core_oplib::profile::BootstrapLibraryOp as Op;

use super::*;
use crate::bytes::options;

impl<'a> Lower<'a, '_> {
    /// Lowers a conversion method of `receiver`, or returns none for another method.
    pub(super) fn bytes(
        &mut self,
        f: &mut Frame,
        receiver: &Ty,
        name: &str,
        object: &'a Expression<'a>,
        args: &[&'a Expression<'a>],
    ) -> Result<Option<Value>> {
        let owner = match receiver {
            Ty::Builtin(owner) => owner.as_str(),
            Ty::Bytes => "Bytes",
            _ => return Ok(None),
        };
        if matches!(owner, "TextEncoder" | "TextDecoder")
            && !matches!(object.get_inner_expression(), Expression::NewExpression(_))
        {
            return Err(f.fail(CONVERTER));
        }
        let (op, value, result, options) = match (owner, name, args) {
            ("Uint8Array", "fromBase64", [text, rest @ ..]) => (
                Op::BytesFromBase64,
                *text,
                TypeDef::Bytes,
                options(name, rest.first().copied()),
            ),
            ("Uint8Array", "fromHex", [text]) => {
                (Op::BytesFromHex, *text, TypeDef::Bytes, Ok(vec![]))
            }
            ("TextEncoder", "encode", [text]) => {
                (Op::BytesFromText, *text, TypeDef::Bytes, Ok(vec![]))
            }
            ("TextDecoder", "decode", [bytes]) => {
                let Expression::NewExpression(decoder) = object.get_inner_expression() else {
                    return Err(f.fail(CONVERTER));
                };
                let argument = decoder.arguments.get(1).and_then(|a| a.as_expression());
                (
                    Op::BytesToText,
                    *bytes,
                    TypeDef::String,
                    options("TextDecoder", argument),
                )
            }
            ("Bytes", "toBase64", _) => (
                Op::BytesToBase64,
                object,
                TypeDef::String,
                options(name, args.first().copied()),
            ),
            ("Bytes", "toHex", []) => (Op::BytesToHex, object, TypeDef::String, Ok(vec![])),
            _ => return Ok(None),
        };
        let mut operands = vec![self.method_operand(f, value)?];
        for value in options.map_err(|message| f.fail(&message))? {
            operands.push(self.literal(f, TypeDef::Bool, Literal::Bool { value }));
        }
        Ok(Some(self.library(f, op, result, operands)))
    }
}

/// The message for `new TextEncoder()` or `new TextDecoder()` as a value.
pub(super) const CONVERTER: &str =
    "call encode or decode on the new object directly, as in new TextDecoder().decode(bytes)";
