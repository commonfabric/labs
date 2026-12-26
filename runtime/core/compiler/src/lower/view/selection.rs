//! Moves a guarded find or filter ahead of a scalar projection. A source
//! with another consumer must still supply the complete snapshot.
use super::*;

// The predicate also runs on the narrowed input in the final projection.
// Limit pushdown to comparisons without calls, mutation or index arguments.
fn comparison(expr: &Expression) -> bool {
    match expr.get_inner_expression() {
        Expression::LogicalExpression(e) => comparison(&e.left) && comparison(&e.right),
        Expression::BinaryExpression(e) if matches!(e.operator.as_str(), "===" | "!==") => {
            [&e.left, &e.right]
                .iter()
                .all(|operand| match operand.get_inner_expression() {
                    Expression::Identifier(_)
                    | Expression::BooleanLiteral(_)
                    | Expression::StringLiteral(_)
                    | Expression::NumericLiteral(_) => true,
                    Expression::StaticMemberExpression(field) => matches!(
                        field.object.get_inner_expression(),
                        Expression::Identifier(_)
                    ),
                    _ => false,
                })
        }
        _ => false,
    }
}

impl<'a> Lower<'a, '_> {
    pub(super) fn select_sources(
        &mut self,
        base: &Frame,
        output: Option<(ValueId, &'a Expression<'a>)>,
        live: &Map<ValueId, ValueId>,
        block: &mut Block,
        graph: (&mut Vec<QueryNode>, &mut [QueryEdge], QueryId),
    ) -> Result<()> {
        let (nodes, sources, query) = graph;
        if sources.is_empty() || !self.plan.functions[base.id.0 as usize].locals.is_empty() {
            return Ok(());
        }
        // Only lift an expression that owns every use of its collection.
        let mut uses = vec![0; sources.len()];
        for ins in &mut block.instructions {
            operands(&mut ins.operation, |v| {
                if let Some(n) = uses.get_mut(v.0 as usize) {
                    *n += 1;
                }
            })?;
        }
        let mut singles = Set::new();
        let mut candidates = Map::new();
        for (key, binding) in &base.env {
            if let Binding::Local(v) = binding
                && live.contains_key(&v.id)
                && let Some(expr) = self.graph.initializer(key)
                && matches!(
                    expr.get_inner_expression(),
                    Expression::ConditionalExpression(_)
                )
            {
                candidates.insert(v.id, expr);
            }
        }
        if let Some((id, expr)) = output {
            candidates.entry(id).or_insert(expr);
        }
        for (result, expr) in candidates {
            let Expression::ConditionalExpression(branch) = expr.get_inner_expression() else {
                continue;
            };
            let Expression::CallExpression(call) = branch.alternate.get_inner_expression() else {
                continue;
            };
            let first = match self.graph.operation(&base.file, call)? {
                Ty::Method(_, m) if m == "find" && self.undefined(base, &branch.consequent) => true,
                Ty::Method(_, m)
                    if m == "filter"
                        && matches!(branch.consequent.get_inner_expression(),Expression::ArrayExpression(a) if a.elements.is_empty()) =>
                {
                    false
                }
                _ => continue,
            };
            let Some(member) = call.callee.as_member_expression() else {
                continue;
            };
            let Some(Binding::Field(name)) = self.binding(base, member.object()) else {
                continue;
            };
            let Some(&slot) = base.slots.get(&name).and_then(|v| live.get(&v.id)) else {
                continue;
            };
            let index = slot.0 as usize;
            if uses.get(index) != Some(&1) {
                continue;
            }
            let Some(result) = live.get(&result) else {
                continue;
            };
            let Some(pc) = (result.0 as usize).checked_sub(block.parameters.len()) else {
                continue;
            };
            let Some(Operation::If { no, .. }) = block.instructions.get(pc).map(|i| &i.operation)
            else {
                continue;
            };
            if !no.arguments.contains(&slot) {
                continue;
            }
            let [arg] = call.arguments.as_slice() else {
                continue;
            };
            let Some(callback) = arg.as_expression() else {
                continue;
            };
            let Ok(body) = self.graph.callback(&base.file, call) else {
                continue;
            };
            if body.params.items.len() != 1
                || body.body.statements.len() != 1
                || !body.returned().is_some_and(comparison)
                || !comparison(&branch.test)
            {
                continue;
            }
            let from = sources[index].clone();
            let row_type = from.row_type;
            self.graph
                .budget
                .charge(&base.file, 64 * (1 + base.types.len() + base.env.len()))?;
            let mut f = base.clone_with_budget(self.graph.budget)?;
            let item = f.item_parameter(row_type)?;
            let predicate = f.block.instructions.len();
            let guard = self.expr(&mut f, &branch.test)?;
            let mut skip = self.branch_frame(&f, 0)?;
            let empty = self.literal(&mut skip, TypeDef::Bool, Literal::Bool { value: false });
            let mut test = self.branch_frame(&f, 1)?;
            let matched = self.callback_value(&mut test, callback, item.clone())?;
            let check = f.push(
                empty.ty,
                Operation::If {
                    condition: guard.id,
                    yes: Box::new(skip.arm(empty.ty, Some(empty.id))),
                    no: Box::new(test.arm(empty.ty, Some(matched.id))),
                },
                Trace::new(),
            );
            f.block.exit = Exit::Return {
                value: Some(check.id),
            };
            let (params, predicate) =
                compact_callback(&self.plan.functions, &mut f.block, item.id, predicate)?;
            let mut inputs = vec![];
            let mut arguments = vec![];
            let mut eligible = true;
            for key in params.keys().filter(|k| k.0 < item.id.0) {
                let Some(param) = live.get(key) else {
                    eligible = false;
                    break;
                };
                if let Some(source) = sources.get(param.0 as usize) {
                    // A dependent predicate may read a previous find's single result.
                    if !singles.contains(&source.node) {
                        eligible = false;
                        break;
                    }
                    inputs.push(source.clone());
                } else {
                    arguments.push(QueryArgument::Parameter {
                        id: ParameterId(param.0),
                    });
                }
            }
            if !eligible {
                continue;
            }
            self.fork_projection(&mut f);
            self.share_row_work(
                &mut f,
                callback.span(),
                predicate,
                &mut arguments,
                &Set::new(),
            )?;
            let function = self
                .finish(f, empty.ty, false)
                .map_err(|error| self.locate(&base.file, callback.span(), error))?;
            let spec = self.window(None, None);
            let mut append = |operator| {
                let node = NodeId(nodes.len() as u32);
                nodes.push(QueryNode { row_type, operator });
                self.plan.labels.insert(
                    LabelTarget::ElementOrder { query, node },
                    LabelExpr::Dynamic,
                );
                self.plan.labels.insert(
                    LabelTarget::ElementExistence { query, node },
                    LabelExpr::Dynamic,
                );
                QueryEdge { node, row_type }
            };
            let from = append(Operator::Project {
                from,
                sources: inputs,
                arguments,
                function,
                filter: true,
                first,
            });
            // Materialize the matched rows in input order. An open end preserves
            // all matches and lets the usual array bound apply to the result.
            sources[index] = append(Operator::Window { from, spec });
            if first {
                singles.insert(sources[index].node);
            }
        }
        Ok(())
    }
}
