//! The options of the conversions between bytes and text. A call writes them
//! out, and the plan holds each one as a constant.

use crate::ast_lib::ast::*;

/// An option of a conversion, and what it does if the call leaves it out.
struct Switch {
    name: &'static str,
    /// The text for `false` and for `true`. An option without texts is a boolean.
    texts: Option<[&'static str; 2]>,
}

const ALPHABET: Switch = Switch {
    name: "alphabet",
    texts: Some(["base64", "base64url"]),
};

const fn boolean(name: &'static str) -> Switch {
    Switch { name, texts: None }
}

const FROM_BASE64: &[Switch] = &[ALPHABET];
const TO_BASE64: &[Switch] = &[ALPHABET, boolean("omitPadding")];
const TEXT_DECODER: &[Switch] = &[boolean("fatal"), boolean("ignoreBOM")];

/// Returns the options of `conversion` in the order of the operation's
/// operands, or the message for a call that does not write them out.
pub(crate) fn options(
    conversion: &str,
    argument: Option<&Expression>,
) -> Result<Vec<bool>, String> {
    let switches = match conversion {
        "fromBase64" => FROM_BASE64,
        "toBase64" => TO_BASE64,
        "TextDecoder" => TEXT_DECODER,
        _ => &[],
    };
    let mut values = vec![false; switches.len()];
    let Some(argument) = argument else {
        return Ok(values);
    };
    let read = || {
        let Expression::ObjectExpression(object) = argument.get_inner_expression() else {
            return None;
        };
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                return None;
            };
            let name = property.key.static_name().filter(|_| !property.computed)?;
            let index = switches.iter().position(|switch| switch.name == name)?;
            values[index] = match (switches[index].texts, property.value.get_inner_expression()) {
                (Some(texts), Expression::StringLiteral(text)) => {
                    texts.iter().position(|known| *known == text.value)? == 1
                }
                (None, Expression::BooleanLiteral(value)) => value.value,
                _ => return None,
            };
        }
        Some(values)
    };
    read().ok_or_else(|| {
        let forms: Vec<_> = switches
            .iter()
            .map(|switch| match switch.texts {
                Some([off, on]) => format!("{}: \"{off}\" or \"{on}\"", switch.name),
                None => format!("{}: true or false", switch.name),
            })
            .collect();
        format!(
            "write the options of {conversion} in the call, as constants: {}",
            forms.join(", ")
        )
    })
}

/// Reports whether `new TextDecoder(label)` reads UTF-8.
pub(crate) fn is_utf8(label: &Expression) -> bool {
    matches!(label, Expression::StringLiteral(label)
        if matches!(label.value.to_ascii_lowercase().as_str(), "utf-8" | "utf8"))
}
