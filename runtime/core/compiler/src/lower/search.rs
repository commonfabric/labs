//! Projects search keys, invokes the profile ranker and joins positions to
//! their original rows. Query operators also need the position for identity.
use super::*;

fn options<'a>(f: &Frame, e: &'a Expression<'a>) -> Result<Map<String, &'a Expression<'a>>> {
    let Expression::ObjectExpression(o) = e.get_inner_expression() else {
        return Err(f.fail("use literal search options"));
    };
    let mut options = Map::new();
    for p in &o.properties {
        let ObjectPropertyKind::ObjectProperty(p) = p else {
            return Err(f.fail("name the search option"));
        };
        let key = p
            .key
            .static_name()
            .filter(|_| !p.computed)
            .ok_or_else(|| f.fail("expected a named option"))?;
        if options
            .insert(key.into_owned(), p.value.get_inner_expression())
            .is_some()
        {
            return Err(f.fail("duplicate search option"));
        }
    }
    Ok(options)
}

impl<'a> Lower<'a, '_> {
    pub(super) fn layout(&mut self, fields: &[TypeId]) -> TypeId {
        self.ty(TypeDef::Record {
            fields: fields
                .iter()
                .enumerate()
                .map(|(i, &ty)| (i as u32, field_type(ty)))
                .collect(),
        })
    }

    pub(super) fn value_record(&self, f: &mut Frame, ty: TypeId, values: &[Value]) -> Value {
        let fields = values
            .iter()
            .enumerate()
            .map(|(i, v)| RecordEntry {
                field: i as u32,
                value: v.id,
            })
            .collect();
        let trace = values
            .iter()
            .flat_map(|v| v.trace.iter().cloned())
            .collect();
        f.push(ty, Operation::RecordNew { fields }, trace)
    }

    pub(super) fn map_values(
        &mut self,
        f: &mut Frame,
        source: Value,
        element: TypeId,
        mut map: impl FnMut(&mut Self, &mut Frame, Value) -> Result<Value>,
    ) -> Result<Value> {
        let array = self.ty(TypeDef::Array { element });
        let out = f.push(
            array,
            Operation::ArrayNew { elements: vec![] },
            Trace::new(),
        );
        Ok(self
            .iterate(f, source, Some(out.clone()), |this, inner, item| {
                let v = map(this, inner, item)?;
                inner.push(
                    this.ty(TypeDef::Int),
                    Operation::ArrayPush {
                        array: out.id,
                        value: v.id,
                    },
                    v.trace.clone(),
                );
                Ok(v.trace)
            })?
            .unwrap())
    }

    pub(super) fn search(
        &mut self,
        f: &mut Frame,
        c: &'a CallExpression<'a>,
        args: &[&'a Expression<'a>],
        name: &str,
    ) -> Result<Value> {
        if name == "embed" {
            let opts = options(f, args[0])?;
            let Some(Expression::StringLiteral(s)) = opts.get("sink") else {
                return Err(f.fail("use a literal embedding sink"));
            };
            let text = self.expr(f, opts.get("text").ok_or_else(|| f.fail("missing text"))?)?;
            let ty = self.scalar(&self.graph.checked(&f.file, c.span)?.clone())?;
            return Ok(f.push(
                ty,
                Operation::Embedding {
                    sink: crate::frontend::literal(s),
                    text: text.id,
                },
                text.trace,
            ));
        }
        if !matches!(name, "searchText" | "nearest") {
            return Err(f.fail("unsupported authoring call"));
        }
        let rows = self.expr(f, args[0])?;
        let target = self.expr(f, args[if name == "searchText" { 1 } else { 2 }])?;
        self.rank(f, c, rows, target, false)
    }

    pub(super) fn rank(
        &mut self,
        f: &mut Frame,
        c: &'a CallExpression<'a>,
        rows: Value,
        target: Value,
        indexed: bool,
    ) -> Result<Value> {
        let text = matches!(self.graph.operation(&f.file,c)?,Ty::Author(n) if n=="searchText");
        let arg = |i: usize| c.arguments.get(i).and_then(Argument::as_expression);
        let (key, key_ty, spec) = if text {
            let opts = options(f, arg(2).ok_or_else(|| f.fail("missing search options"))?)?;
            let key = *opts.get("fields").ok_or_else(|| f.fail("missing fields"))?;
            let weights = match opts.get("weights") {
                None => None,
                Some(Expression::ArrayExpression(a)) => Some(
                    a.elements
                        .iter()
                        .map(|el| match el.as_expression() {
                            Some(Expression::NumericLiteral(n)) => Ok(Number::new(n.value)),
                            _ => Err(f.fail("use numeric search weights")),
                        })
                        .collect::<Result<Vec<_>>>()?,
                ),
                _ => return Err(f.fail("use literal weights")),
            };
            let prefix = match opts.get("prefix") {
                None => false,
                Some(Expression::BooleanLiteral(b)) => b.value,
                _ => return Err(f.fail("use a literal prefix flag")),
            };
            let any = match opts.get("match") {
                None => false,
                Some(Expression::StringLiteral(l)) => l.value == "any",
                _ => return Err(f.fail("use a literal match mode")),
            };
            let element = self.ty(TypeDef::String);
            (
                key,
                self.ty(TypeDef::Array { element }),
                SearchSpec::Text {
                    weights,
                    prefix,
                    any,
                },
            )
        } else {
            let opts = arg(3)
                .map(|e| options(f, e))
                .transpose()?
                .unwrap_or_default();
            let metric = match opts.get("metric") {
                Some(Expression::StringLiteral(l)) if l.value == "euclidean" => Metric::Euclidean,
                None | Some(Expression::StringLiteral(_)) => Metric::Cosine,
                _ => return Err(f.fail("use a literal metric")),
            };
            let key = arg(1).ok_or_else(|| f.fail("missing vector projection"))?;
            let Expression::ArrowFunctionExpression(a) = key else {
                return Err(f.fail("expected a vector callback"));
            };
            let span = Body::arrow(a)
                .returned()
                .ok_or_else(|| f.fail("expected vector"))?
                .span();
            (
                key,
                self.scalar(&self.graph.checked(&f.file, span)?.clone())?,
                SearchSpec::Vector { metric },
            )
        };
        let keys = self.map_values(f, rows.clone(), key_ty, |this, inner, v| {
            this.callback_value(inner, key, v)
        })?;
        let int = self.ty(TypeDef::Int);
        let number = self.ty(TypeDef::Number);
        let span = self.layout(&[number; 3]);
        let spans = self.ty(TypeDef::Array { element: span });
        let rank = if text {
            self.layout(&[int, number, spans])
        } else {
            self.layout(&[int, number])
        };
        let mut trace = keys.trace;
        trace.extend(target.trace);
        let ranks = f.push(
            self.ty(TypeDef::Array { element: rank }),
            Operation::SearchRanks {
                keys: keys.id,
                target: target.id,
                spec,
            },
            trace,
        );
        let result = self.scalar(&self.graph.checked(&f.file, c.span)?.clone())?;
        let TypeDef::Array { element: hit } = self.plan.types[result.0 as usize] else {
            return Err(f.fail("invalid search result"));
        };
        let TypeDef::Array { element: row } = self.plan.types[rows.ty.0 as usize] else {
            return Err(f.fail("invalid search source"));
        };
        let entry = if indexed {
            self.layout(&[int, hit, number])
        } else {
            hit
        };
        self.map_values(f, ranks, entry, |this, inner, item| {
            let pos = inner.column(&item, 0, int);
            let score = inner.column(&item, 1, number);
            let source = inner.push(
                row,
                Operation::ArrayGet {
                    array: rows.id,
                    index: pos.id,
                    out_of_range: OutOfRange::Fault,
                },
                rows.trace.clone(),
            );
            let value = if text {
                let raw = inner.column(&item, 2, spans);
                let actual = this.record_type(
                    vec!["end".into(), "field".into(), "start".into()],
                    (0..3).map(|i| (i, field_type(number))).collect(),
                );
                let coords = this.map_values(inner, raw, actual, |this, body, v| {
                    let fields = [2, 0, 1].map(|i| body.column(&v, i, number));
                    Ok(this.value_record(body, actual, &fields))
                })?;
                this.value_record(inner, hit, &[source, score.clone(), coords])
            } else {
                this.value_record(inner, hit, &[score.clone(), source])
            };
            Ok(if indexed {
                this.value_record(inner, entry, &[pos, value, score])
            } else {
                value
            })
        })
    }
}

impl Frame {
    pub(super) fn column(&mut self, v: &Value, field: u32, ty: TypeId) -> Value {
        self.push(
            ty,
            Operation::RecordGet {
                record: v.id,
                field,
            },
            v.trace.clone(),
        )
    }
}
