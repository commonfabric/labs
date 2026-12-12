//! Search operator adapters for the deterministic operation library.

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

fn fault(error: Fault) -> Refusal {
    match error {
        Fault::Fuel => Refusal::Limit,
        _ => Refusal::InvalidInput,
    }
}

impl Read<'_, '_> {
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
