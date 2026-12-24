//! Converts declaration objects in author order and keeps the complete CSS
//! value on the renderer's style channel. Reports the declarations that no
//! style can hold where literals and constants decide them.
use super::*;
use commonfabric_core_oplib::{
    Fuel,
    collections::{Data, UNDEFINED},
    profile::{self, BootstrapLibraryOp as Op},
    value::ScalarValue,
};
use commonfabric_core_verify::{
    computed_drawing_attribute, drawing_attribute, refused_declaration,
};

/// Stands in a text for a part that is known only when it renders.
const UNKNOWN: char = '\0';

/// Separates the parts that a text was put together from.
const SEAM: char = '\u{1}';

/// The work for all checks of computed styles in a build, in the units of
/// `Constants::work`. It is fixed, so these checks cannot use up the budget of
/// the build. A style that is reached after that is checked where it renders.
pub(in crate::lower) const TOTAL_WORK: usize = 65536;

/// A block with the values around it that its parameters stand for.
type Scope<'b> = (&'b [ValueId], &'b Block);

/// Finds the instruction that produced `value` in the innermost of `scopes`,
/// or in `f` where there is none, with the scopes its operands belong to.
fn definition<'b>(
    f: &'b Frame,
    mut scopes: &'b [Scope<'b>],
    mut value: ValueId,
) -> Option<(&'b [Scope<'b>], &'b Operation)> {
    while let Some(((arguments, block), outer)) = scopes.split_last() {
        let Some(&argument) = arguments.get(value.0 as usize) else {
            let index = (value.0 as usize).checked_sub(arguments.len())?;
            let mut results = block.instructions.iter().filter(|i| i.result.is_some());
            return Some((scopes, &results.nth(index)?.operation));
        };
        scopes = outer;
        value = argument;
    }
    Some((scopes, f.definition(value)?))
}

/// What constants say about one value.
#[derive(Clone, PartialEq)]
enum Fact {
    Unknown,
    /// A scalar, or `UNDEFINED` for an optional value that is absent.
    Scalar(Data),
    /// A case of an enum.
    Case(u32),
    /// A text put together from parts, which can hold `UNKNOWN` and `SEAM`.
    Text(String),
}

impl Fact {
    fn bool(value: bool) -> Self {
        Self::Scalar(Data::Scalar(ScalarValue::Bool(value)))
    }

    fn text(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Scalar(Data::Scalar(ScalarValue::String(units))) => {
                String::from_utf16_lossy(units)
            }
            _ => UNKNOWN.into(),
        }
    }

    fn length(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Scalar(Data::Scalar(ScalarValue::String(units))) => units.len(),
            _ => 0,
        }
    }

    fn scalar(&self) -> Option<Data> {
        match self {
            Self::Text(text) if !text.contains(UNKNOWN) => {
                Some(Data::text(&text.replace(SEAM, "")))
            }
            Self::Scalar(data @ Data::Scalar(_)) if *data != UNDEFINED => Some(data.clone()),
            _ => None,
        }
    }
}

/// A value that a function can produce.
#[derive(Clone)]
struct Choice {
    fact: Fact,

    /// Whether the value depends on a condition that constants do not decide.
    conditional: bool,
}

impl From<Fact> for Choice {
    fn from(fact: Fact) -> Self {
        Self {
            fact,
            conditional: false,
        }
    }
}

/// Reads what constants decide about the values of a function in progress. A
/// condition that constants decide selects its branch. Any other condition
/// leaves both.
struct Constants<'a> {
    plan: &'a ExecutablePlan,
    f: &'a Frame,

    /// The remaining work. One unit finds the instruction for a value, or
    /// copies 16 bytes.
    work: usize,

    /// The number of values in progress, each an operand of the one before.
    depth: u32,

    /// Set at a limit. Every value that is resolved after that is unknown.
    exhausted: bool,
}

impl Constants<'_> {
    /// Bounds the work for one style, since a helper is resolved again at each
    /// of its uses.
    const WORK: usize = 4096;

    /// Bounds the recursion.
    const DEPTH: u32 = 64;

    fn spend(&mut self, length: usize) {
        let cost = 1 + length / 16;
        self.exhausted |= self.work < cost;
        self.work = self.work.saturating_sub(cost);
    }

    /// Lists what the part of `value` at `path`, a list of record fields, can
    /// be. A text with several parts that have a choice is listed once with all
    /// of these parts unknown, and once for each choice of one of them.
    fn choices(&mut self, scopes: &[Scope], value: ValueId, path: &[u32]) -> Vec<Choice> {
        self.spend(0);
        self.exhausted |= self.depth == Self::DEPTH;
        if self.exhausted {
            return vec![Fact::Unknown.into()];
        }
        let Some((scopes, operation)) = definition(self.f, scopes, value) else {
            return vec![Fact::Unknown.into()];
        };
        self.depth += 1;
        let mut found: Vec<Choice> = Vec::new();
        for choice in self.results(scopes, operation, path) {
            self.spend(choice.fact.length());
            match found.iter_mut().find(|other| other.fact == choice.fact) {
                Some(other) => other.conditional &= choice.conditional,
                None => found.push(choice),
            }
        }
        self.depth -= 1;
        // Conditions that all lead to one value do not decide it.
        if let [only] = found.as_mut_slice() {
            only.conditional = false;
        }
        found
    }

    /// Returns the value of `condition` where constants decide it.
    fn decide(&mut self, scopes: &[Scope], condition: ValueId) -> Option<bool> {
        match self.single(scopes, condition) {
            Fact::Scalar(Data::Scalar(ScalarValue::Bool(value))) => Some(value),
            _ => None,
        }
    }

    /// Lists what `arm` yields to the instruction that holds it.
    fn yielded(&mut self, scopes: &[Scope], arm: &Arm, path: &[u32]) -> Vec<Choice> {
        match arm.body.exit {
            Exit::Yield { value: Some(value) } => {
                let scopes = [scopes, &[(&arm.arguments, &arm.body)]].concat();
                self.choices(&scopes, value, path)
            }
            Exit::Return { .. } | Exit::Fault { .. } | Exit::InvalidValue => vec![],
            _ => vec![Fact::Unknown.into()],
        }
    }

    /// Adds what the function returns from `block` to `found`. Reports whether
    /// the end of the block can be reached without a return. `conditional` says
    /// whether `block` is reached only under a condition, and is updated for
    /// what follows the block.
    fn returned(
        &mut self,
        scopes: &[Scope],
        (arguments, block): Scope,
        path: &[u32],
        conditional: &mut bool,
        found: &mut Vec<Choice>,
    ) -> bool {
        let scopes = &[scopes, &[(arguments, block)]].concat()[..];
        for instruction in &block.instructions {
            self.spend(0);
            if self.exhausted {
                found.push(Fact::Unknown.into());
                return false;
            }
            match &instruction.operation {
                operation if !operation.may_exit_function() => {}
                Operation::If { condition, yes, no } => {
                    let decided = self.decide(scopes, *condition);
                    // What follows depends on the condition as well.
                    *conditional |= decided.is_none();
                    let mut reached = false;
                    for (value, arm) in [(true, yes), (false, no)] {
                        if decided.is_none_or(|decided| decided == value) {
                            let block = (&arm.arguments[..], &arm.body);
                            reached |= self.returned(scopes, block, path, conditional, found);
                        }
                    }
                    if !reached {
                        return false;
                    }
                }
                _ => {
                    found.push(Fact::Unknown.into());
                    return false;
                }
            }
        }
        match block.exit {
            Exit::Return { value: Some(value) } => {
                for mut choice in self.choices(scopes, value, path) {
                    choice.conditional |= *conditional;
                    found.push(choice);
                }
                false
            }
            Exit::Return { value: None } | Exit::Fault { .. } | Exit::InvalidValue => false,
            Exit::Yield { .. } => true,
            Exit::Branch { .. } | Exit::BranchIf { .. } => {
                found.push(Fact::Unknown.into());
                false
            }
        }
    }

    fn results(&mut self, scopes: &[Scope], operation: &Operation, path: &[u32]) -> Vec<Choice> {
        let fact = match operation {
            Operation::RecordGet { record, field } => {
                return self.choices(scopes, *record, &[&[*field], path].concat());
            }
            Operation::RecordNew { fields } if !path.is_empty() => {
                match fields.iter().find(|entry| entry.field == path[0]) {
                    Some(entry) => return self.choices(scopes, entry.value, &path[1..]),
                    None => Fact::Unknown,
                }
            }
            Operation::OptionalSome { value } => return self.choices(scopes, *value, path),
            Operation::OptionalGet { value } => {
                let mut found = self.choices(scopes, *value, path);
                found.retain(|choice| choice.fact != Fact::Scalar(UNDEFINED));
                return found;
            }
            Operation::Block { arm } => return self.yielded(scopes, arm, path),
            Operation::If { condition, yes, no } => {
                if let Some(value) = self.decide(scopes, *condition) {
                    return self.yielded(scopes, if value { yes } else { no }, path);
                }
                let mut found = self.yielded(scopes, yes, path);
                found.extend(self.yielded(scopes, no, path));
                for choice in &mut found {
                    choice.conditional = true;
                }
                return found;
            }
            // The state can rule out a case in a way that is not visible here,
            // so only a known case selects an arm.
            Operation::Switch {
                value,
                arms,
                default,
            } => {
                let mut found = Vec::new();
                for case in self.choices(scopes, *value, &[]) {
                    let arm = match case.fact {
                        Fact::Case(tag) => arms.get(&tag).or(default.as_deref()),
                        _ => None,
                    };
                    let yielded = match arm {
                        Some(arm) => self.yielded(scopes, arm, path),
                        None => vec![Fact::Unknown.into()],
                    };
                    found.extend(yielded.into_iter().map(|choice| Choice {
                        conditional: choice.conditional | case.conditional,
                        ..choice
                    }));
                }
                return found;
            }
            Operation::Call {
                function,
                arguments,
            } => {
                let plan = self.plan;
                let body = &plan.functions[function.0 as usize].body;
                let mut found = Vec::new();
                self.returned(scopes, (arguments, body), path, &mut false, &mut found);
                return found;
            }
            _ if !path.is_empty() => Fact::Unknown,
            Operation::Constant { constant } => match &self.plan.constants[constant.0 as usize] {
                Constant::Value { value, .. } => match value {
                    Literal::String { value } => {
                        Fact::Scalar(Data::Scalar(ScalarValue::String(value.to_utf16().to_vec())))
                    }
                    Literal::Number { value } => {
                        Fact::Scalar(Data::number(f64::from_bits(value.bits())))
                    }
                    Literal::Int { value } => Fact::Scalar(Data::Scalar(ScalarValue::Int(*value))),
                    Literal::Bool { value } => Fact::bool(*value),
                    Literal::Enum { tag } => Fact::Case(*tag),
                    Literal::None => Fact::Scalar(UNDEFINED),
                    _ => Fact::Unknown,
                },
                _ => Fact::Unknown,
            },
            Operation::OptionalNone => Fact::Scalar(UNDEFINED),
            Operation::OptionalIsSome { value } => match self.single(scopes, *value) {
                Fact::Unknown => Fact::Unknown,
                fact => Fact::bool(fact != Fact::Scalar(UNDEFINED)),
            },
            Operation::Not { value } => match self.single(scopes, *value) {
                Fact::Scalar(Data::Scalar(ScalarValue::Bool(value))) => Fact::bool(!value),
                _ => Fact::Unknown,
            },
            Operation::BoolEq { left, right } | Operation::EnumEq { left, right } => {
                let sides = [*left, *right].map(|side| self.single(scopes, side));
                match &sides {
                    [Fact::Unknown, _] | [_, Fact::Unknown] => Fact::Unknown,
                    [left, right] => Fact::bool(left == right),
                }
            }
            Operation::NumberCompare { op, left, right } => {
                let sides = [*left, *right].map(|side| self.single(scopes, side).scalar());
                match sides {
                    [
                        Some(Data::Scalar(ScalarValue::Number(left))),
                        Some(Data::Scalar(ScalarValue::Number(right))),
                    ] => {
                        let (left, right) = (f64::from_bits(left), f64::from_bits(right));
                        Fact::bool(match op {
                            Comparison::Equal => left == right,
                            Comparison::NotEqual => left != right,
                            Comparison::Less => left < right,
                            Comparison::LessEqual => left <= right,
                            Comparison::Greater => left > right,
                            Comparison::GreaterEqual => left >= right,
                        })
                    }
                    _ => Fact::Unknown,
                }
            }
            Operation::Library { op, arguments, .. } if op.0 == Op::StringConcat as u32 => {
                // A template has its literal text at the even places. That text
                // can be empty, and `+` joins two values.
                let template = arguments.len() % 2 == 1;
                let mut parts = Vec::new();
                for (i, &part) in arguments.iter().enumerate() {
                    let part = self.choices(scopes, part, &[]);
                    let literal = template && i % 2 == 0;
                    if !(literal && matches!(&part[..], [only] if only.fact.text().is_empty())) {
                        parts.push(part);
                    }
                }
                return self.joined(&parts);
            }
            Operation::Library {
                op,
                arguments,
                regex: None,
            } => {
                let arguments = arguments
                    .iter()
                    .map(|&argument| self.single(scopes, argument).scalar())
                    .collect::<Vec<_>>();
                let is_text = |data: &Data| matches!(data, Data::Scalar(ScalarValue::String(_)));
                let from_text = arguments.iter().flatten().any(is_text);
                arguments
                    .into_iter()
                    .collect::<Option<Vec<_>>>()
                    .and_then(|arguments| {
                        let fuel = &mut Fuel::new(4096);
                        let operation = profile::operation(op.0)?;
                        operation.run(arguments, None, fuel).ok()
                    })
                    // Text made from other text no longer shows its parts.
                    .filter(|result| !(from_text && is_text(result)))
                    .map_or(Fact::Unknown, Fact::Scalar)
            }
            _ => Fact::Unknown,
        };
        vec![fact.into()]
    }

    /// Returns the value where constants leave only one.
    fn single(&mut self, scopes: &[Scope], value: ValueId) -> Fact {
        match <[Choice; 1]>::try_from(self.choices(scopes, value, &[])) {
            Ok([choice]) => choice.fact,
            Err(_) => Fact::Unknown,
        }
    }

    /// Puts a text together. An empty part counts as unknown, because a guard
    /// around the style can leave out that value.
    fn joined(&mut self, parts: &[Vec<Choice>]) -> Vec<Choice> {
        let join = |chosen: Option<(usize, &Choice)>| {
            let texts = parts.iter().enumerate().map(|(i, part)| {
                let choice = match (chosen, part.as_slice()) {
                    (Some((index, choice)), _) if index == i => choice,
                    (_, [choice]) => choice,
                    _ => return UNKNOWN.into(),
                };
                match choice.fact.text() {
                    text if text.is_empty() => UNKNOWN.into(),
                    text => text,
                }
            });
            Choice {
                fact: Fact::Text(texts.collect::<Vec<_>>().join(&SEAM.to_string())),
                conditional: chosen.is_some_and(|(_, choice)| choice.conditional),
            }
        };
        let mut found = vec![join(None)];
        for (i, part) in parts.iter().enumerate().filter(|(_, part)| part.len() > 1) {
            for choice in part {
                if self.exhausted {
                    return found;
                }
                let joined = join(Some((i, choice)));
                self.spend(joined.fact.length());
                found.push(joined);
            }
        }
        found
    }
}

fn property(f: &Frame, text: &mut String, key: &str) -> Result<()> {
    if key.is_empty()
        || !key
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err(f.fail("invalid CSS property name"));
    }
    for c in key.chars() {
        if c.is_ascii_uppercase() && !key.starts_with("--") {
            text.push('-');
            text.push(c.to_ascii_lowercase());
        } else {
            text.push(c);
        }
    }
    text.push(':');
    Ok(())
}

impl<'a> Lower<'a, '_> {
    /// Says why a drawing does not have the attribute with this literal. The
    /// verifier's refusal has no position.
    pub(super) fn refused_drawing(
        &self,
        f: &Frame,
        span: Span,
        (tag, key): (&str, &str),
        value: &Literal,
    ) -> Error {
        let message = if drawing_attribute(&key.into(), value).is_some() {
            format!("`{key}` on `{tag}` does not accept this value")
        } else {
            format!("A drawing has no attribute `{key}`. Put it on an element around the drawing.")
        };
        self.graph.error(&f.file, span, "PLAN-7", message)
    }

    /// Reports a child that a drawing cannot hold.
    pub(super) fn only_shapes(&self, f: &Frame, span: Span) -> Error {
        self.graph.error(
            &f.file,
            span,
            "PLAN-7",
            "A drawing holds only the shapes `g`, `path`, `circle`, `ellipse`, `rect`, `line`, \
             `polyline` and `polygon`. Put anything else beside the `svg`.",
        )
    }

    /// Checks the name of a computed attribute of a drawing, and each literal
    /// that `e` chooses from. The browser checks every other value.
    pub(super) fn check_drawn(
        &self,
        f: &Frame,
        target: (&str, &str),
        e: &Expression<'_>,
    ) -> Result<()> {
        let key = target.1.into();
        match e.get_inner_expression() {
            Expression::ConditionalExpression(c) => {
                self.check_drawn(f, target, &c.consequent)?;
                self.check_drawn(f, target, &c.alternate)
            }
            Expression::LogicalExpression(l) => {
                // The left side of `&&` is a condition.
                if !l.operator.is_and() {
                    self.check_drawn(f, target, &l.left)?;
                }
                self.check_drawn(f, target, &l.right)
            }
            _ => match drawn(e) {
                Some((_, value)) if drawing_attribute(&key, &value) != Some(true) => {
                    Err(self.refused_drawing(f, e.span(), target, &value))
                }
                None if !computed_drawing_attribute(&key) => {
                    let any = Literal::Bool { value: true };
                    Err(self.refused_drawing(f, e.span(), target, &any))
                }
                _ => Ok(()),
            },
        }
    }

    /// Reports the first literal declaration in `text` that no style can hold.
    /// The names in `var()` are not checked here. The renderer knows which
    /// variables the theme and the surrounding elements define.
    pub(super) fn check_style(&self, f: &Frame, span: Span, text: &str) -> Result<()> {
        let Some(declaration) = refused_declaration(text) else {
            return Ok(());
        };
        let mut message = format!("a style cannot hold the declaration `{declaration}`");
        if declaration.contains("var(") {
            message.push_str(
                "; write `var(--name)` without a fallback, in a property that accepts variables",
            );
        }
        Err(self.plan_error(&f.file, span, message))
    }

    /// Checks each literal that `e` can evaluate to, as the text after `prefix`.
    /// `prefix` names a property, or is empty where `e` is a whole style. A
    /// whole style with substitutions has the declarations its text completes
    /// checked. One that a substitution completes is checked where it renders.
    fn check_literals(&self, f: &Frame, prefix: &str, e: &Expression<'_>) -> Result<()> {
        let check = |span, value: &str| self.check_style(f, span, &format!("{prefix}{value}"));
        match e.get_inner_expression() {
            Expression::StringLiteral(s) => check(
                s.span,
                &String::from_utf16_lossy(&crate::frontend::literal(s).to_utf16()),
            ),
            Expression::NumericLiteral(n) => check(n.span, &n.value.to_string()),
            Expression::TemplateLiteral(t) if prefix.is_empty() || t.expressions.is_empty() => {
                for (i, part) in t.quasis.iter().enumerate() {
                    // Lowering the template reports an invalid escape.
                    let Some(text) = &part.value.cooked else {
                        return Ok(());
                    };
                    let start = if i == 0 { Some(0) } else { text.find(';') };
                    let end = if part.tail {
                        Some(text.len())
                    } else {
                        text.rfind(';')
                    };
                    if let (Some(start), Some(end)) = (start, end) {
                        check(t.span, &text[start..end])?;
                    }
                }
                Ok(())
            }
            Expression::LogicalExpression(l) => self.check_literals(f, prefix, &l.right),
            Expression::ConditionalExpression(c) => {
                self.check_literals(f, prefix, &c.consequent)?;
                self.check_literals(f, prefix, &c.alternate)
            }
            _ => Ok(()),
        }
    }

    /// Checks the declarations that constants decide in the text `value` adds
    /// to `prefix`, wherever the source holds them. The rest is checked where it
    /// renders: a declaration with an unknown part, and one that is put together
    /// from several parts under a condition, which can exclude that combination.
    fn check_constants(
        &mut self,
        f: &Frame,
        prefix: &str,
        span: Span,
        value: ValueId,
    ) -> Result<()> {
        let work = self.style_work.min(Constants::WORK);
        let mut constants = Constants {
            plan: &self.plan,
            f,
            work,
            depth: 0,
            exhausted: false,
        };
        let mut parts = vec![constants.choices(&[], value, &[])];
        if !prefix.is_empty() {
            let prefix = Fact::Scalar(Data::text(prefix));
            parts.insert(0, vec![prefix.into()]);
        }
        let choices = constants.joined(&parts);
        self.style_work -= work - constants.work;
        for choice in choices {
            let text = choice.fact.text();
            let known = text
                .split(';')
                .map(|part| part.trim_matches(|c: char| c == SEAM || c.is_whitespace()))
                .filter(|part| !part.contains(UNKNOWN))
                // A guard around the style can leave out a word such as `none`
                // in place of a whole style, or a property with no value.
                .filter(|part| {
                    let value = part.split_once(':').map(|(_, value)| value);
                    value.is_some_and(|value| !value.replace(SEAM, "").trim().is_empty())
                })
                .filter(|part| !choice.conditional || !part.contains(SEAM))
                .collect::<Vec<_>>()
                .join(";")
                .replace(SEAM, "");
            self.check_style(f, span, &known)?;
        }
        Ok(())
    }

    pub(super) fn style(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        e: &'a Expression<'a>,
    ) -> Result<Attribute> {
        let mut parts = Vec::new();
        let mut text = String::new();
        if let Expression::ObjectExpression(obj) = e.get_inner_expression() {
            for prop in &obj.properties {
                let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                    return Err(f.fail("name each style property"));
                };
                let key = prop
                    .key
                    .static_name()
                    .filter(|_| !prop.computed)
                    .ok_or_else(|| f.fail("name each CSS property"))?;
                let start = text.len();
                property(f, &mut text, &key)?;
                self.check_literals(f, &text[start..], &prop.value)?;
                match prop.value.get_inner_expression() {
                    Expression::StringLiteral(s) => text.push_str(
                        &String::from_utf16(&crate::frontend::literal(s).to_utf16())
                            .map_err(|_| f.fail("invalid CSS text"))?,
                    ),
                    Expression::NumericLiteral(n) => text.push_str(&n.value.to_string()),
                    value => {
                        let prefix = text[start..].to_owned();
                        parts.push(self.literal(
                            f,
                            TypeDef::String,
                            Literal::String {
                                value: text.as_str().into(),
                            },
                        ));
                        text.clear();
                        let v = self.expr(f, value)?;
                        let v = self.stringify(f, v)?;
                        self.check_constants(f, &prefix, value.span(), v.id)?;
                        parts.push(v);
                    }
                }
                text.push(';');
            }
            if parts.is_empty() {
                let ty = self.ty(TypeDef::String);
                return Ok(Attribute::Constant {
                    value: self.constant(
                        ty,
                        Literal::String {
                            value: text.as_str().into(),
                        },
                    ),
                });
            }
            parts.push(self.literal(
                f,
                TypeDef::String,
                Literal::String {
                    value: text.as_str().into(),
                },
            ));
        }
        let v = if parts.is_empty() {
            self.check_literals(f, "", e)?;
            let value = self.expr(f, e)?;
            let v = if let Some(names) = self.names.get(&value.ty).cloned() {
                for name in names {
                    text.clear();
                    property(f, &mut text, &name)?;
                    parts.push(self.literal(
                        f,
                        TypeDef::String,
                        Literal::String {
                            value: text.as_str().into(),
                        },
                    ));
                    let v = self.member(f, value.clone(), &name, e.span())?;
                    parts.push(self.stringify(f, v)?);
                    parts.push(self.literal(
                        f,
                        TypeDef::String,
                        Literal::String { value: ";".into() },
                    ));
                }
                if parts.is_empty() {
                    self.literal(f, TypeDef::String, Literal::String { value: "".into() })
                } else {
                    self.library(f, Op::StringConcat, TypeDef::String, parts)
                }
            } else {
                value
            };
            self.check_constants(f, "", e.span(), v.id)?;
            v
        } else {
            self.library(f, Op::StringConcat, TypeDef::String, parts)
        };
        if !matches!(
            self.plan.types[v.ty.0 as usize],
            TypeDef::String | TypeDef::Optional { .. }
        ) {
            return Err(f.fail("use an inline style object or CSS string"));
        }
        Ok(Attribute::Hole {
            hole: p.hole(v, SinkClass::Style),
        })
    }
}
