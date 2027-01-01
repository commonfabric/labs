//! A closed presence test controls a zero-or-one row list. The browser
//! evaluates it against the room while the enclosing view keeps its
//! delivered columns, including values unavailable to local evaluation.

use super::*;

fn static_content(node: &TemplateNode) -> bool {
    match node {
        TemplateNode::Text { .. } => true,
        TemplateNode::Element {
            attributes,
            events,
            children,
            ..
        } => {
            events.is_empty()
                && attributes
                    .values()
                    .all(|a| matches!(a, Attribute::Constant { .. }))
                && children.iter().all(static_content)
        }
        TemplateNode::Fragment { children } => children.iter().all(static_content),
        _ => false,
    }
}

impl Lower<'_, '_> {
    pub(super) fn presence_region(
        &mut self,
        f: &Frame,
        p: &mut Projection,
        test: &Expression,
        [empty, item]: [TemplateId; 2],
        selector: HoleId,
    ) -> Result<Option<TemplateNode>> {
        let condition = &p.values[p.holes[&selector].field.0 as usize].1;
        // The lock reserves IDs across namespaces. Reuse the empty arm's
        // reservation for the internal view. Keep the populated template.
        let query = QueryId(empty.0);
        let view = ViewId(empty.0);
        if self.plan.queries.contains_key(&query)
            || self.plan.views.contains_key(&view)
            || p.item
            || f.has_writes()
            || condition.trace.is_empty()
            || !condition.trace.iter().all(|read| {
                self.state.get(&read.read).is_some_and(|s| {
                    s.field.is_some_and(|id| {
                        self.plan.relations[&s.relation].fields[&id].storage
                            == StorageClass::Presence
                    })
                })
            })
            || !static_content(&self.plan.templates[&item].root)
        {
            return Ok(None);
        }

        self.graph.budget.charge(
            &f.file,
            64 * (1 + f.types.len() + f.env.len() + f.block.instructions.len()),
        )?;
        let mut local = f.clone_with_budget(self.graph.budget)?;
        let mut predicate = condition.id;
        if !f.path.is_empty() {
            // An enclosing region forwards the root slots unchanged. Keep
            // its guard in the parent. A test that needs anything computed
            // inside that guard cannot be evaluated independently.
            let Some(snapshot) = &self.projection else {
                return Ok(None);
            };
            let mut arm = local.arm(condition.ty, Some(predicate));
            compact_helper(&self.plan.functions, &mut arm.body, &mut arm.arguments)?;
            if arm
                .arguments
                .iter()
                .any(|v| v.0 as usize >= snapshot.base.types.len())
            {
                return Ok(None);
            }
            local = snapshot.base.clone_with_budget(self.graph.budget)?;
            predicate = local
                .push(
                    condition.ty,
                    Operation::Block { arm: Box::new(arm) },
                    condition.trace.clone(),
                )
                .id;
        }
        // Check the actual dependencies after compaction. The source
        // trace alone cannot rule out a captured parameter or an effect.
        local.block.exit = Exit::Return {
            value: Some(predicate),
        };
        let live = compact_block(&self.plan.functions, &mut local.block, None)?;
        let (mut effects, _) = flow::derive(&self.plan, &local.block)?;
        let queries = std::mem::take(&mut effects.reads.queries);
        if !local.block.parameters.is_empty()
            || effects != EffectSummary::default()
            || queries.is_empty()
            || queries.iter().any(|q| {
                !matches!(
                    self.plan.queries.get(q).map(|q| q.nodes.as_slice()),
                    Some([QueryNode {
                        operator: Operator::Present { .. },
                        ..
                    }])
                )
            })
        {
            return Ok(None);
        }

        // Only the selected edge contributes a row. No column, event or
        // application crosses the ownership boundary.
        prune(&mut local.types, &live);
        let predicate = live[&predicate];
        let row_type = self.ty(TypeDef::Row { fields: Map::new() });
        let rows = TypeDef::Array { element: row_type };
        let mut arm = |i, elements| -> Result<_> {
            let mut branch = self.branch_frame(&local, i)?;
            let result = self.literal(&mut branch, rows.clone(), Literal::Array { elements });
            Ok(Box::new(branch.arm(result.ty, Some(result.id))))
        };
        let yes = arm(0, vec![Literal::Record { fields: vec![] }])?;
        let no = arm(1, vec![])?;
        let result = local.push(
            self.ty(rows),
            Operation::If {
                condition: predicate,
                yes,
                no,
            },
            condition.trace.clone(),
        );
        local.block.exit = Exit::Return {
            value: Some(result.id),
        };
        compact_block(&self.plan.functions, &mut local.block, None)?;
        self.fork_projection(&mut local);
        let site = local.site();
        let function = self.finish(local, result.ty, false)?;
        self.sinks.push(Sink {
            write: false,
            membership: false,
            observes_replaced: false,
            direct: None,
            destination: Trace::new(),
            site: InstructionSite {
                instruction: site.instruction - 1,
                ..site
            },
            at: self.graph.error(&f.file, test.span(), "D18", "list"),
            name: format!("list {}", empty.0),
            value: condition.trace.clone(),
            branch: f.branch.clone(),
            earlier: f.earlier.clone(),
            ceiling: vec![],
            writers: None,
            dynamic: true,
        });
        let inputs: Set<_> = queries
            .iter()
            .flat_map(|q| self.plan.queries[q].inputs.iter().cloned())
            .collect();
        self.closed_query(query, row_type, function, inputs.clone());
        self.plan.views.insert(
            view,
            ViewDef {
                query,
                row_type,
                demand: Demand::Maintained,
                inputs,
                template: None,
                kept: None,
                label: LabelExpr::Dynamic,
            },
        );
        self.plan.templates.get_mut(&item).unwrap().view = view;
        p.holes.remove(&selector);
        p.values.pop();
        Ok(Some(TemplateNode::List {
            view,
            window: self.window(None, None),
            item,
            key: ElementIdentity::Input { from: NodeId(0) },
        }))
    }
}
