//! Records that stand for a type with further optional fields.
//!
//! In TypeScript a record of the type `{ size: number }` can hold a `note` that
//! its type does not name. A record here has exactly the fields of its type, so
//! such a `note` can be lost. The compiler takes a field to be absent only where
//! it sees what the record holds: in an object literal, also through a choice, a
//! list literal, or a constant without a declared type.
use super::*;

/// A step from a value to a part of it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Step {
    Field(String),
    /// Any item of a list.
    Item,
    /// The item of a tuple at this place.
    Place(usize),
}

/// The optional fields that `wanted` names and `given` does not, at any depth.
fn missing(
    budget: &mut Budget,
    file: &str,
    given: &Ty,
    wanted: &Ty,
    path: &mut Vec<Step>,
    found: &mut Vec<Vec<Step>>,
) -> Result<()> {
    if given == wanted {
        return Ok(());
    }
    match (given.present(), wanted.present()) {
        (T::Array(given, _), T::Array(wanted, _)) => {
            path.push(Step::Item);
            missing(budget, file, &given, &wanted, path, found)?;
            path.pop();
        }
        (T::Tuple(given), T::Tuple(wanted)) => {
            for (place, (given, wanted)) in given.iter().zip(wanted.iter()).enumerate() {
                budget.charge(file, 1)?;
                path.push(Step::Place(place));
                missing(budget, file, given, wanted, path, found)?;
                path.pop();
            }
        }
        (given, T::Record(wanted)) => {
            let Some(given) = given.fields() else {
                return Ok(());
            };
            budget.charge(file, 1 + wanted.len())?;
            for (name, field) in wanted.iter() {
                path.push(Step::Field(name.clone()));
                match given.get(name) {
                    Some(own) => missing(budget, file, &own.ty, &field.ty, path, found)?,
                    None if matches!(field.ty, T::Optional(_)) => found.push(path.clone()),
                    None => {}
                }
                path.pop();
            }
        }
        _ => {}
    }
    Ok(())
}

/// Says which records the compiler sees.
pub(crate) struct Sight<'s, 'a> {
    pub sources: &'s Map<&'a str, Source<'a>>,
    /// The names that stand where a type is declared (`Facts::declared`).
    pub declared: &'s Set<(String, u32)>,
}

impl<'a> Sight<'_, 'a> {
    /// The optional fields of `wanted` that `given` leaves out and that the values
    /// of `from`, which have the type `given`, do not have. Also gives whether
    /// these are all that `given` leaves out.
    pub fn absent(
        &self,
        budget: &mut Budget,
        file: &str,
        from: &[&Expression<'a>],
        (given, wanted): (&Ty, &Ty),
    ) -> Result<(Vec<Vec<Step>>, bool)> {
        let mut paths = vec![];
        missing(budget, file, given, wanted, &mut vec![], &mut paths)?;
        let count = paths.len();
        let mut found = vec![];
        for path in paths {
            let mut seen = !from.is_empty();
            for e in from {
                seen = seen && self.complete(budget, file, e, &path)?;
            }
            if seen {
                found.push(path);
            }
        }
        let all = found.len() == count;
        Ok((found, all))
    }

    /// Whether the compiler sees what the value of `e` has at `path`. An empty
    /// path asks for the value itself. A constant counts only where a type is
    /// declared. TypeScript otherwise reads it with the fields of its own type.
    pub fn complete(
        &self,
        budget: &mut Budget,
        file: &str,
        e: &Expression<'a>,
        path: &[Step],
    ) -> Result<bool> {
        let mut visited = Set::new();
        let mut open = vec![(file.to_owned(), e, path, false)];
        while let Some((file, e, path, constants)) = open.pop() {
            budget.charge(&file, 32)?;
            match e.get_inner_expression() {
                Expression::NullLiteral(_) => {}
                Expression::ConditionalExpression(c) => {
                    open.push((file.clone(), &c.consequent, path, constants));
                    open.push((file, &c.alternate, path, constants));
                }
                Expression::LogicalExpression(l) => {
                    // A record is never false, so `&&` gives only that on its
                    // right.
                    if l.operator.as_str() != "&&" {
                        open.push((file.clone(), &l.left, path, constants));
                    }
                    open.push((file, &l.right, path, constants));
                }
                Expression::ArrayExpression(list) => {
                    let (place, rest) = match path.split_first() {
                        Some((Step::Item, rest)) => (None, rest),
                        Some((Step::Place(place), rest)) => (Some(*place), rest),
                        _ => return Ok(false),
                    };
                    for (n, item) in list.elements.iter().enumerate() {
                        budget.charge(&file, 1)?;
                        if place.is_some_and(|place| place != n) {
                            continue;
                        }
                        if let ArrayExpressionElement::SpreadElement(spread) = item {
                            open.push((file.clone(), &spread.argument, path, constants));
                        } else if let Some(item) = item.as_expression() {
                            open.push((file.clone(), item, rest, constants));
                        } else {
                            return Ok(false);
                        }
                    }
                }
                Expression::ObjectExpression(record) => {
                    let field = match path.split_first() {
                        Some((Step::Field(name), rest)) => Some((name, rest)),
                        Some(_) => return Ok(false),
                        None => None,
                    };
                    // The last property that sets the field decides. A spread
                    // can leave the field as it was. The literal takes only the
                    // fields that the type of a spread constant names.
                    for property in record.properties.iter().rev() {
                        budget.charge(&file, 1)?;
                        match property {
                            ObjectPropertyKind::SpreadProperty(spread) => {
                                let constants = constants || path.len() <= 1;
                                open.push((file.clone(), &spread.argument, path, constants));
                            }
                            ObjectPropertyKind::ObjectProperty(property) => {
                                if let Some((name, rest)) = field
                                    && let Some(key) = property.key.static_name()
                                    && key == name.as_str()
                                {
                                    if !rest.is_empty() {
                                        open.push((file.clone(), &property.value, rest, constants));
                                    }
                                    break;
                                }
                            }
                        }
                    }
                }
                Expression::Identifier(id) => {
                    let source = &self.sources[file.as_str()];
                    let Some((_, symbol)) = source.symbol(&file, id) else {
                        if id.name == "undefined" {
                            continue;
                        }
                        return Ok(false);
                    };
                    // Later code can add an item to the list of a constant, and
                    // cannot change its record.
                    if path.iter().any(|step| !matches!(step, Step::Field(_)))
                        || !constants && !self.declared.contains(&(file.clone(), id.span.start))
                    {
                        return Ok(false);
                    }
                    let (file, symbol) = match source.origins.get(&symbol) {
                        Some(Origin::Local(file, symbol)) => (file.clone(), *symbol),
                        _ => (file, symbol),
                    };
                    let Some(source) = self.sources.get(file.as_str()) else {
                        return Ok(false);
                    };
                    let Some(AstKind::VariableDeclarator(v)) = source.decls.get(&symbol) else {
                        return Ok(false);
                    };
                    let known = source.constant.contains(&symbol)
                        && v.type_annotation.is_none()
                        && v.id.get_binding_identifier().is_some();
                    let Some(init) = v.init.as_ref().filter(|_| known) else {
                        return Ok(false);
                    };
                    if visited.insert((file.clone(), symbol, path)) {
                        open.push((file, init, path, true));
                    }
                }
                _ => return Ok(false),
            }
        }
        Ok(true)
    }
}

impl<'a> Checker<'a, '_> {
    /// Whether `some` leaves out optional fields of `all`, and the records of
    /// `from` do not have them.
    fn completes(&mut self, from: &[&Expression<'a>], some: &Ty, all: &Ty) -> Result<bool> {
        let sight = Sight {
            sources: self.sources,
            declared: &self.facts.declared,
        };
        let (absent, all) = sight.absent(self.budget, &self.file, from, (some, all))?;
        Ok(all && !absent.is_empty())
    }

    /// The type of a value that one of the expressions `from_a` or `from_b`
    /// gives. TypeScript knows that a record written in place lacks the optional
    /// fields that only the other type names, and takes the other type.
    pub(super) fn join_of(
        &mut self,
        (a, from_a): (Ty, &[&Expression<'a>]),
        (b, from_b): (Ty, &[&Expression<'a>]),
        s: Span,
    ) -> Result<Ty> {
        let (x, y) = (a.present(), b.present());
        for (some, all, from) in [(&x, &y, from_a), (&y, &x, from_b)] {
            let mut lost = vec![];
            missing(self.budget, &self.file, all, some, &mut vec![], &mut lost)?;
            if lost.is_empty() && self.completes(from, some, all)? && self.assignable(some, all)? {
                let mut ty = all.clone();
                if a.admits_null() || b.admits_null() {
                    ty = T::Nullable(ty.into());
                }
                let absent = [&a, &b].iter().any(|ty| matches!(ty, T::Optional(_)));
                return Ok(if absent { ty.optional() } else { ty });
            }
        }
        self.join(a, b, s)
    }
}
