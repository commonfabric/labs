//! Search operator adapters for the deterministic operation library.

use std::collections::BTreeSet;

use commonfabric_core_oplib::{Fault, search, vector};

use super::*;

pub(super) fn index<'a>(
    query: &QueryDef,
    from: &QueryEdge,
    index: SearchIndexId,
    plan: &'a ExecutablePlan,
) -> Result<&'a IndexDef, Refusal> {
    let Operator::Scan { relation } = query.nodes[from.node.0 as usize].operator else {
        return Err(Refusal::InvalidInput);
    };
    plan.relations[&relation]
        .indexes
        .get(&index)
        .ok_or(Refusal::InvalidInput)
}

pub(super) fn fault(error: Fault) -> Refusal {
    match error {
        Fault::Fuel => Refusal::Limit,
        _ => Refusal::InvalidInput,
    }
}

impl Read<'_, '_> {
    /// Gathers the index branches in declaration order and evaluates their shared ranker.
    pub(super) fn indexed_search(
        &mut self,
        query: &QueryDef,
        graph: &[Rows],
        params: &Params<'_>,
        sources: &[IndexedSearchSource],
        target: &QueryArgument,
        function: FunctionId,
    ) -> Result<Rows, Refusal> {
        let target = self.argument(target, params)?;
        self.observe(&target.label)?;
        if *target.value == Value::Undefined {
            return Ok(Vec::new());
        }
        let mut selected = Vec::new();
        let mut keys = Vec::new();
        let mut origins = Vec::new();
        let mut direction = Direction::Ascending;
        for (branch, source) in sources.iter().enumerate() {
            let IndexDef::Search {
                key,
                filter,
                parts,
                spec,
                ..
            } = index(query, &source.from, source.index, self.evaluator.plan())?
            else {
                return Err(Refusal::InvalidInput);
            };
            if matches!(spec, SearchSpec::Text { .. }) {
                direction = Direction::Descending;
            }
            let branch = Rc::new(QueryOrder::Ordinal(branch as u64));
            self.charge(parts.len())?;
            let parts = parts
                .iter()
                .zip(&source.parts)
                .map(|(&key, argument)| self.argument(argument, params).map(|value| (key, value)))
                .collect::<Result<Vec<_>, _>>()?;
            for row in &graph[source.from.node.0 as usize] {
                self.charge(1)?;
                if let Some(filter) = filter
                    && !self.predicate(*filter, row)?
                {
                    continue;
                }
                if !self.matches_parts(row, &parts)? {
                    continue;
                }
                if origins.len() == MAX_ELEMENTS {
                    return Err(Refusal::Limit);
                }
                let order = tuple(
                    vec![branch.clone(), row.order.clone()],
                    Direction::Ascending,
                );
                origins.push((row.id, order));
                keys.push(self.function(*key, vec![row.record.clone()])?);
                selected.push(match source.project {
                    Some(project) => self.function(project, vec![row.record.clone()])?,
                    None => row.record.clone(),
                });
            }
        }
        let label = self.observation.clone();
        let result = self.function(
            function,
            vec![
                Datum::new(Value::Array(selected), label.clone()),
                Datum::new(Value::Array(keys), label),
                target,
            ],
        )?;
        self.ranked_search_rows(&result, &origins, &direction)
    }

    fn matches_parts(
        &mut self,
        row: &OutputRow,
        parts: &[(FunctionId, Datum)],
    ) -> Result<bool, Refusal> {
        for (key, expected) in parts {
            let actual = self.function(*key, vec![row.record.clone()])?;
            self.observe(&actual.label)?;
            self.observe(&expected.label)?;
            if !order::values(&actual.value, &expected.value, &mut self.fuel)?.is_eq()
                || matches!(*actual.value, Value::Number(n) if f64::from_bits(n.bits()).is_nan())
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Evaluates the ranker over the authorized upstream result.
    pub(super) fn recomputed_search(
        &mut self,
        graph: &[Rows],
        params: &Params<'_>,
        from: &QueryEdge,
        target: &QueryArgument,
        function: FunctionId,
        direction: &Direction,
    ) -> Result<Rows, Refusal> {
        let target = self.argument(target, params)?;
        self.observe(&target.label)?;
        if *target.value == Value::Undefined {
            return Ok(Vec::new());
        }
        let mut args = self.query_arrays(std::slice::from_ref(from), graph)?;
        args.push(target);
        let result = self.function(function, args)?;
        let origins = graph[from.node.0 as usize]
            .iter()
            .map(|row| (row.id, row.order.clone()))
            .collect::<Vec<_>>();
        self.ranked_search_rows(&result, &origins, direction)
    }

    /// Keeps the ranker's hit order and attaches an order key for downstream windows.
    fn ranked_search_rows(
        &mut self,
        result: &Datum,
        origins: &[(Id, Rc<QueryOrder>)],
        direction: &Direction,
    ) -> Result<Rows, Refusal> {
        self.observe(&result.label)?;
        let Value::Array(hits) = &*result.value else {
            return Err(Refusal::InvalidInput);
        };
        self.charge(hits.len())?;
        let mut seen = BTreeSet::new();
        let mut output = Vec::with_capacity(hits.len());
        for hit in hits {
            self.observe(&hit.label)?;
            let fields = record(hit)?;
            let position = fields.get(&0).ok_or(Refusal::InvalidInput)?;
            self.observe(&position.label)?;
            let Value::Int(position) = *position.value else {
                return Err(Refusal::InvalidInput);
            };
            let position = usize::try_from(position).map_err(|_| Refusal::InvalidInput)?;
            let (id, input_order) = origins.get(position).ok_or(Refusal::InvalidInput)?;
            if !seen.insert(position) {
                return Err(Refusal::InvalidInput);
            }
            let record = fields.get(&1).ok_or(Refusal::InvalidInput)?.clone();
            let score = fields.get(&2).ok_or(Refusal::InvalidInput)?.clone();
            self.value(&score)?;
            let order = tuple(
                vec![
                    Rc::new(QueryOrder::Field {
                        value: score,
                        direction: direction.clone(),
                    }),
                    input_order.clone(),
                    Rc::new(QueryOrder::Identity(*id)),
                ],
                Direction::Ascending,
            );
            output.push(OutputRow {
                id: *id,
                record,
                order,
            });
        }
        Ok(output)
    }

    pub(super) fn text_search(
        &mut self,
        rows: &[OutputRow],
        index: &IndexDef,
        text: &Datum,
        mode: &TextMatch,
        prefix: bool,
    ) -> Result<Rows, Refusal> {
        let IndexDef::Text { fields, filter, .. } = index else {
            return Err(Refusal::InvalidInput);
        };
        self.value(text)?;
        let Value::Text(text) = &*text.value else {
            return Err(Refusal::InvalidInput);
        };
        let mut readable_rows = Vec::new();
        let mut documents = Vec::new();
        for row in rows {
            if let Some(filter) = filter
                && !self.predicate(*filter, row)?
            {
                continue;
            }
            let mut document = Vec::with_capacity(fields.len());
            for field in fields {
                let value = row.field(field.column)?;
                self.value(value)?;
                let text = match &*value.value {
                    Value::Text(text) => text.clone(),
                    Value::Undefined => Text::from_utf16(&[]),
                    _ => return Err(Refusal::InvalidInput),
                };
                document.push(text);
            }
            documents.push(document);
            readable_rows.push(row);
        }
        let options = search::Options {
            weights: Some(
                fields
                    .iter()
                    .map(|field| f64::from_bits(field.weight.bits()))
                    .collect(),
            ),
            any: *mode == TextMatch::Any,
            prefix,
        };
        let hits =
            search::search_text(&documents, text, &options, &mut self.fuel).map_err(fault)?;
        Ok(hits
            .into_iter()
            .enumerate()
            .map(|(index, hit)| OutputRow {
                order: Rc::new(QueryOrder::Ordinal(index as u64)),
                ..readable_rows[hit.position].clone()
            })
            .collect())
    }

    pub(super) fn nearest(
        &mut self,
        rows: &[OutputRow],
        index: &IndexDef,
        target: &Datum,
    ) -> Result<Rows, Refusal> {
        let IndexDef::Vector {
            key,
            metric,
            filter,
            ..
        } = index
        else {
            return Err(Refusal::InvalidInput);
        };
        self.value(target)?;
        let Value::Vector { origin, components } = &*target.value else {
            return Err(Refusal::InvalidInput);
        };
        let target_values: Vec<_> = components
            .iter()
            .map(|c| f64::from(f32::from_bits(c.bits())))
            .collect();
        let goal = vector::Vector::new("source", &target_values, &mut self.fuel).map_err(fault)?;
        let metric = match metric {
            Metric::Cosine => vector::Metric::Cosine,
            Metric::Euclidean => vector::Metric::Euclidean,
        };
        let prepared = vector::Prepared::new(&goal, metric, &mut self.fuel).map_err(fault)?;
        let mut matches = Vec::new();
        for (ordinal, row) in rows.iter().enumerate() {
            if let Some(filter) = filter
                && !self.predicate(*filter, row)?
            {
                continue;
            }
            let value = row.field(*key)?;
            self.value(value)?;
            if let Value::Vector {
                origin: source,
                components,
            } = &*value.value
                && source == origin
                && let Some(distance) = prepared
                    .distance(
                        "source",
                        components.iter().map(|c| f32::from_bits(c.bits())),
                        &mut self.fuel,
                    )
                    .map_err(fault)?
            {
                matches.push((distance, ordinal, row));
            }
        }
        if !matches.is_empty() {
            self.charge(
                matches
                    .len()
                    .saturating_mul(matches.len().ilog2() as usize + 1),
            )?;
        }
        matches.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        Ok(matches
            .into_iter()
            .enumerate()
            .map(|(index, (_, _, row))| OutputRow {
                order: Rc::new(QueryOrder::Ordinal(index as u64)),
                ..row.clone()
            })
            .collect())
    }
}
