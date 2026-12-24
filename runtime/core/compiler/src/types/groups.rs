//! Finds the first row of a group that always has one (LANG-128).

use super::*;
use crate::resolve::Body;

impl<'a> Checker<'a, '_> {
    /// The position of `rows.filter((r) => r.f === group).toSorted(order)[0]`
    /// where the callback of `groups.map(callback)` returns it and `groups` is
    /// `[...new Set(rows.map((r) => r.f))]`. Each group is the value of some
    /// row, so it has a first row, unless the rows changed after `groups` was
    /// made.
    pub(super) fn first_of_each_group(
        &self,
        call: &'a CallExpression<'a>,
        callback: &'a Expression<'a>,
    ) -> Option<u32> {
        let Expression::ArrayExpression(groups) =
            self.constant_value(call.callee.as_member_expression()?.object())
        else {
            return None;
        };
        let [ArrayExpressionElement::SpreadElement(values)] = groups.elements.as_slice() else {
            return None;
        };
        let Expression::NewExpression(set) = values.argument.get_inner_expression() else {
            return None;
        };
        if !matches!(&set.callee, Expression::Identifier(id)
            if id.name == "Set" && self.symbol(id).is_none())
        {
            return None;
        }
        let [values] = set.arguments.as_slice() else {
            return None;
        };
        let (rows, read) = called(values.as_expression()?, "map")?;
        let (row, field) = one_expression(read)?;
        // `NaN` is a group, and no row passes the filter for it.
        let place = field.get_inner_expression().span();
        let place = (self.file.clone(), place.start, place.end);
        if self.facts.expressions.get(&place)?.has_number() {
            return None;
        }
        let field = self.field_of(field, row)?;

        let (group, first) = one_expression(callback)?;
        let Expression::ComputedMemberExpression(first) = first else {
            return None;
        };
        if !matches!(first.expression.get_inner_expression(), Expression::NumericLiteral(n) if n.value == 0.)
        {
            return None;
        }
        let (members, _) = called(&first.object, "toSorted")?;
        let (all, test) = called(members, "filter")?;
        let (row, Expression::BinaryExpression(test)) = one_expression(test)? else {
            return None;
        };
        let compares = |value: &'a Expression<'a>, other: &'a Expression<'a>| {
            self.field_of(value, row) == Some(field) && self.names(other, group)
        };
        let same_rows = {
            let (rows, all) = (self.constant_value(rows), self.constant_value(all));
            self.path(rows)
                .is_some_and(|rows| self.path(all) == Some(rows))
        };
        (same_rows
            && test.operator.as_str() == "==="
            && (compares(&test.left, &test.right) || compares(&test.right, &test.left)))
        .then_some(first.span.start)
    }

    /// The expression that a `const` stands for.
    fn constant_value(&self, mut e: &'a Expression<'a>) -> &'a Expression<'a> {
        for _ in 0..64 {
            let Expression::Identifier(id) = e.get_inner_expression() else {
                break;
            };
            let source = self.source();
            let Some((_, symbol)) = self.symbol(id) else {
                break;
            };
            let Some(AstKind::VariableDeclarator(v)) = source.decls.get(&symbol) else {
                break;
            };
            match &v.init {
                Some(value)
                    if source.constant.contains(&symbol) && v.id.is_binding_identifier() =>
                {
                    e = value
                }
                _ => break,
            }
        }
        e.get_inner_expression()
    }

    fn names(&self, e: &Expression, symbol: SymbolId) -> bool {
        matches!(e.get_inner_expression(), Expression::Identifier(id)
            if self.symbol(id).is_some_and(|(_, found)| found == symbol))
    }

    /// The name of the field of `row` that `e` reads.
    fn field_of(&self, e: &'a Expression<'a>, row: SymbolId) -> Option<&'a str> {
        let Expression::StaticMemberExpression(m) = e.get_inner_expression() else {
            return None;
        };
        (!m.optional && self.names(&m.object, row)).then_some(m.property.name.as_str())
    }
}

/// The receiver and the only argument of a call of the method `name`.
fn called<'a>(
    e: &'a Expression<'a>,
    name: &str,
) -> Option<(&'a Expression<'a>, &'a Expression<'a>)> {
    let Expression::CallExpression(call) = e.get_inner_expression() else {
        return None;
    };
    let Expression::StaticMemberExpression(method) = call.callee.get_inner_expression() else {
        return None;
    };
    let [argument] = call.arguments.as_slice() else {
        return None;
    };
    (method.property.name == name).then_some((&method.object, argument.as_expression()?))
}

/// The parameter of an arrow function and the one expression that it returns.
fn one_expression<'a>(e: &'a Expression<'a>) -> Option<(SymbolId, &'a Expression<'a>)> {
    let Expression::ArrowFunctionExpression(arrow) = e.get_inner_expression() else {
        return None;
    };
    let [parameter] = arrow.params.items.as_slice() else {
        return None;
    };
    let [_] = arrow.body.statements.as_slice() else {
        return None;
    };
    let returned = Body::arrow(arrow).returned()?.get_inner_expression();
    let symbol = parameter
        .pattern
        .get_binding_identifier()?
        .symbol_id
        .get()?;
    Some((symbol, returned))
}
