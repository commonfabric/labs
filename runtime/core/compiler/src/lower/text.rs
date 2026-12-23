//! Lowers the methods of texts and of regular expressions, and the reads of a
//! match (LANG-152).

use super::*;
use crate::types::matches::{Group, Regex};
use commonfabric_core_oplib::profile::BootstrapLibraryOp as Op;

/// The fields of a match in the operation library.
const TEXTS: u32 = 0;
const MATCH_FIELDS: [&str; 4] = ["[texts]", "index", "input", "groups"];

/// The number of a group that `e` writes as a literal.
pub(super) fn group_number(e: &Expression) -> Option<usize> {
    let Expression::NumericLiteral(number) = e.get_inner_expression() else {
        return None;
    };
    (number.value.fract() == 0. && (0. ..=4096.).contains(&number.value))
        .then_some(number.value as usize)
}

impl<'a> Lower<'a, '_> {
    /// Lowers `method`, which the text or literal text `m.object()` has.
    pub(super) fn text_method(
        &mut self,
        f: &mut Frame,
        c: &'a CallExpression<'a>,
        m: &'a MemberExpression<'a>,
        method: &str,
    ) -> Result<Value> {
        let string = self.ty(TypeDef::String);
        let number = self.ty(TypeDef::Number);
        let first = c.arguments.first().and_then(Argument::as_expression);
        let regex = match first {
            Some(e) => match self
                .graph
                .checked(&f.file, e.get_inner_expression().span())?
            {
                Ty::Regex(regex) => Some(regex.clone()),
                _ => None,
            },
            None => None,
        };
        if let (Some(regex), Some(first)) = (regex, first) {
            let text = self.method_operand(f, m.object())?;
            let literal = self.regex(f, first, false)?;
            return self.regex_method(f, c, method, text, &regex, literal);
        }
        let (op, ty) = match method {
            "split" => (Op::StringSplit, TypeDef::Array { element: string }),
            "normalize" => (Op::StringNormalize, TypeDef::String),
            "at" => (Op::StringAt, TypeDef::Optional { value: string }),
            "charAt" => (Op::StringCharAt, TypeDef::String),
            "charCodeAt" => (Op::StringCharCodeAt, TypeDef::Number),
            "codePointAt" => (Op::StringCodePointAt, TypeDef::Optional { value: number }),
            "concat" => (Op::StringConcat, TypeDef::String),
            "repeat" => (Op::StringRepeat, TypeDef::String),
            "padStart" => (Op::StringPadStart, TypeDef::String),
            "padEnd" => (Op::StringPadEnd, TypeDef::String),
            "indexOf" => (Op::StringIndexOf, TypeDef::Number),
            "lastIndexOf" => (Op::StringLastIndexOf, TypeDef::Number),
            "replace" => (Op::StringReplace, TypeDef::String),
            "replaceAll" => (Op::StringReplaceAll, TypeDef::String),
            "trim" => (Op::StringTrim, TypeDef::String),
            "trimStart" => (Op::StringTrimStart, TypeDef::String),
            "trimEnd" => (Op::StringTrimEnd, TypeDef::String),
            "toLowerCase" => (Op::StringLowerCase, TypeDef::String),
            "toUpperCase" => (Op::StringUpperCase, TypeDef::String),
            "includes" => (Op::StringIncludes, TypeDef::Bool),
            "startsWith" => (Op::StringStartsWith, TypeDef::Bool),
            "endsWith" => (Op::StringEndsWith, TypeDef::Bool),
            "slice" => (Op::StringSlice, TypeDef::String),
            "substring" => (Op::StringSubstring, TypeDef::String),
            _ => {
                return Err(self.graph.error(
                    &f.file,
                    c.span,
                    "PLAN-61",
                    format!("unsupported string method {method}"),
                ));
            }
        };
        let mut values = vec![self.method_operand(f, m.object())?];
        if op == Op::StringNormalize && c.arguments.is_empty() {
            let value = Literal::String {
                value: "NFC".into(),
            };
            values.push(self.literal(f, TypeDef::String, value));
        }
        for argument in &c.arguments {
            let e = argument
                .as_expression()
                .ok_or_else(|| f.fail("use positional arguments"))?;
            values.push(self.method_operand(f, e)?);
        }
        if op == Op::StringConcat && values.len() == 1 {
            return Ok(values.remove(0));
        }
        Ok(self.library(f, op, ty, values))
    }

    /// Lowers a method of `text` that takes the regular expression `literal`.
    fn regex_method(
        &mut self,
        f: &mut Frame,
        c: &'a CallExpression<'a>,
        method: &str,
        text: Value,
        regex: &Regex,
        literal: ConstantId,
    ) -> Result<Value> {
        let mut values = vec![text];
        for argument in c.arguments.iter().skip(1) {
            let e = argument
                .as_expression()
                .ok_or_else(|| f.fail("use positional arguments"))?;
            values.push(self.method_operand(f, e)?);
        }
        let (op, ty) = match method {
            "match" => return self.find(f, Op::RegExpMatch, values, regex, literal),
            "matchAll" => {
                let element = self.match_type(&regex.groups)?;
                (Op::RegExpMatchAll, TypeDef::Array { element })
            }
            "search" => (Op::RegExpSearch, TypeDef::Number),
            "replace" => (Op::RegExpReplace, TypeDef::String),
            "replaceAll" => (Op::RegExpReplaceAll, TypeDef::String),
            "split" => {
                let string = self.ty(TypeDef::String);
                let element = self.optional(string);
                let ty = TypeDef::Array { element };
                let parts = self.library_regex(f, Op::RegExpSplit, ty, values, Some(literal));
                if !regex.certain() {
                    return Ok(parts);
                }
                return self.map_values(f, parts, string, |this, inner, part| {
                    this.certain_text(inner, part)
                });
            }
            _ => return Err(f.fail("use a text here, not a regular expression")),
        };
        Ok(self.library_regex(f, op, ty, values, Some(literal)))
    }

    /// The first match of a text, or every matched text if the expression has
    /// the flag `g` and the operation is `match`. It is null without a match.
    pub(super) fn find(
        &mut self,
        f: &mut Frame,
        op: Op,
        values: Vec<Value>,
        regex: &Regex,
        literal: ConstantId,
    ) -> Result<Value> {
        let (op, found) = if op == Op::RegExpMatch && regex.global {
            let element = self.ty(TypeDef::String);
            let texts = self.ty(TypeDef::Array { element });
            (Op::RegExpMatchGlobal, texts)
        } else {
            (op, self.match_type(&regex.groups)?)
        };
        let ty = self.nullable(found);
        let ty = self.plan.types[ty.0 as usize].clone();
        Ok(self.library_regex(f, op, ty, values, Some(literal)))
    }

    /// The record that the operation library gives for a match. Each literal
    /// with other groups has a type of its own, since the groups decide what a
    /// read of the match gives.
    pub(super) fn match_type(&mut self, groups: &Rc<[Group]>) -> Result<TypeId> {
        if let Some((&ty, _)) = self.matches.iter().find(|(_, known)| *known == groups) {
            return Ok(ty);
        }
        let string = self.ty(TypeDef::String);
        let number = self.ty(TypeDef::Number);
        let element = self.optional(string);
        let texts = self.ty(TypeDef::Array { element });
        let named: Vec<_> = groups
            .iter()
            .filter_map(|group| group.name.clone())
            .collect();
        let slots = (0..named.len() as u32)
            .map(|index| (index, field_type(element)))
            .collect();
        let certain = groups
            .iter()
            .filter(|group| group.name.is_some())
            .map(|group| group.certain);
        let certain = certain.collect();
        let record = TypeId(self.plan.types.len() as u32);
        self.plan.types.push(TypeDef::Record { fields: slots });
        self.names.insert(record, named);
        self.named_groups.insert(record, certain);
        let named = FieldType {
            optional: true,
            ..field_type(record)
        };
        let fields = Map::from([
            (TEXTS, field_type(texts)),
            (1, field_type(number)),
            (2, field_type(string)),
            (3, named),
        ]);
        let ty = TypeId(self.plan.types.len() as u32);
        self.plan.types.push(TypeDef::Record { fields });
        self.names
            .insert(ty, MATCH_FIELDS.map(str::to_owned).to_vec());
        self.matches.insert(ty, groups.clone());
        Ok(ty)
    }

    /// Reads the text of a match at `index`, where 0 is the whole match.
    pub(super) fn match_text(
        &mut self,
        f: &mut Frame,
        found: &Value,
        index: usize,
    ) -> Result<Value> {
        let groups = &self.matches[&found.ty];
        let certain = match index.checked_sub(1) {
            None => true,
            Some(group) => {
                groups
                    .get(group)
                    .ok_or_else(|| f.fail("the regular expression has no such group"))?
                    .certain
            }
        };
        let string = self.ty(TypeDef::String);
        let element = self.optional(string);
        let texts = self.ty(TypeDef::Array { element });
        let texts = f.column(found, TEXTS, texts);
        let index = Literal::Int {
            value: index as i64,
        };
        let index = self.literal(f, TypeDef::Int, index);
        let item = f.push(
            self.ty(TypeDef::Optional { value: element }),
            Operation::ArrayGet {
                array: texts.id,
                index: index.id,
                out_of_range: OutOfRange::Absent,
            },
            texts.trace,
        );
        let text = self.map_optional(f, item, |_, _, value| Ok(value))?;
        if certain {
            self.certain_text(f, text)
        } else {
            Ok(text)
        }
    }

    /// Reads a text that is always present, although the type of the operation
    /// library's result does not say so.
    pub(super) fn certain_text(&mut self, f: &mut Frame, text: Value) -> Result<Value> {
        let string = self.ty(TypeDef::String);
        let present = f.push(
            self.ty(TypeDef::Bool),
            Operation::OptionalIsSome { value: text.id },
            text.trace.clone(),
        );
        let mut yes = self.branch_frame(f, 0)?;
        let mut no = self.branch_frame(f, 1)?;
        let value = yes.push(
            string,
            Operation::OptionalGet { value: text.id },
            text.trace.clone(),
        );
        let empty = Literal::String { value: "".into() };
        let empty = self.literal(&mut no, TypeDef::String, empty);
        Ok(f.push(
            string,
            Operation::If {
                condition: present.id,
                yes: Box::new(yes.arm(string, Some(value.id))),
                no: Box::new(no.arm(string, Some(empty.id))),
            },
            text.trace,
        ))
    }

    /// The characters of a text, by code point, for a loop or a spread. Another
    /// value stays as it is.
    pub(super) fn iterated(&mut self, f: &mut Frame, value: Value) -> Result<Value> {
        let string = self.ty(TypeDef::String);
        if value.ty != string
            && !matches!(self.plan.types[value.ty.0 as usize], TypeDef::Enum { .. })
        {
            return Ok(value);
        }
        let text = self.widen_enum(f, value)?;
        let characters = TypeDef::Array { element: string };
        Ok(self.library(f, Op::StringCharacters, characters, vec![text]))
    }

    /// The constant of the regular expression that `e` writes or names. One
    /// with the flag `g` that has a name keeps a position between the calls of
    /// `test` and `exec` in JavaScript, which are the `stateful` methods.
    pub(super) fn regex(
        &mut self,
        f: &Frame,
        e: &'a Expression<'a>,
        stateful: bool,
    ) -> Result<ConstantId> {
        let mut literal = e.get_inner_expression();
        let mut named = false;
        while let Expression::Identifier(id) = literal
            && let Some(init) = self
                .graph
                .target(&f.file, id)
                .and_then(|key| self.graph.initializer(&key))
        {
            literal = init;
            named = true;
        }
        let text = |argument: Option<&Argument>| match argument {
            Some(Argument::StringLiteral(text)) => text.value.to_string(),
            _ => String::new(),
        };
        let (source, flags) = match literal {
            Expression::RegExpLiteral(r) => {
                (r.regex.pattern.text.to_string(), r.regex.flags.to_string())
            }
            Expression::NewExpression(n) => (text(n.arguments.first()), text(n.arguments.get(1))),
            _ => return Err(f.fail("expected a regular expression literal")),
        };
        let has = |flag: char| flags.contains(flag);
        if flags.chars().any(|flag| !"gimsuv".contains(flag)) || has('u') && has('v') {
            return Err(f.fail("unsupported regex flags"));
        }
        if stateful && named && has('g') {
            return Err(f.fail(
                "a named regular expression with the flag g keeps a position between calls of \
                 `test` and `exec`, which patterns do not support. Remove the flag, or use \
                 `text.matchAll(regexp)`",
            ));
        }
        let source = source.as_str().into();
        let [global, ignore_case, multiline, dot_all] = ['g', 'i', 'm', 's'].map(has);
        let id = ConstantId(self.plan.constants.len() as u32);
        self.plan.constants.push(if has('v') {
            Constant::RegexSets {
                source,
                global,
                ignore_case,
                multiline,
                dot_all,
            }
        } else {
            Constant::Regex {
                source,
                global,
                ignore_case,
                multiline,
                dot_all,
                unicode: has('u'),
            }
        });
        Ok(id)
    }
}
