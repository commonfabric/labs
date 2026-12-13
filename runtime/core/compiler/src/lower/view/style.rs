//! Converts declaration objects in author order and keeps the complete CSS
//! value on the renderer's style channel.
use super::*;
use commonfabric_core_oplib::profile::BootstrapLibraryOp as Op;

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
                property(f, &mut text, &key)?;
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
