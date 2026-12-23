//! Converts declaration objects in author order and keeps the complete CSS
//! value on the renderer's style channel.
use super::*;
use commonfabric_core_oplib::profile::BootstrapLibraryOp as Op;
use commonfabric_core_verify::{drawing_attribute, refused_declaration};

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
    /// Says why a drawing does not have the attribute with this literal, or
    /// with a value that is none. The verifier's refusal has no position.
    pub(super) fn refused_drawing(
        &self,
        f: &Frame,
        span: Span,
        (tag, key): (&str, &str),
        value: Option<&Literal>,
    ) -> Error {
        let any = Literal::Bool { value: true };
        let known = drawing_attribute(&key.into(), value.unwrap_or(&any)).is_some();
        let message = if !known {
            format!("A drawing has no attribute `{key}`. Put it on an element around the drawing.")
        } else if value.is_some() {
            format!("`{key}` on `{tag}` does not accept this value")
        } else {
            format!(
                "`{key}` on `{tag}` takes only a literal, because a drawing cannot change. Choose \
                 between two drawings instead."
            )
        };
        self.graph.error(&f.file, span, "PLAN-7", message)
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
                        parts.push(self.literal(
                            f,
                            TypeDef::String,
                            Literal::String {
                                value: text.as_str().into(),
                            },
                        ));
                        text.clear();
                        let v = self.expr(f, value)?;
                        parts.push(self.stringify(f, v)?);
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
            if let Some(names) = self.names.get(&value.ty).cloned() {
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
            }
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
