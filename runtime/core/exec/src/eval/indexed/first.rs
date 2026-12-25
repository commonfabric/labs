//! First-row selection on the portable ordered-page interface.

use super::*;

fn position(row: &Row) -> (bool, &[u8], [u8; 32]) {
    (
        row.occurrence.is_none(),
        row.occurrence.as_deref().unwrap_or_default(),
        row.id,
    )
}

impl Source<'_> {
    pub(in crate::eval) fn classes(&self, index: Index, now: i64) -> Result<Vec<u32>, Refusal> {
        match self {
            Source::Loaded(image) => image.live_classes(index, now).map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            }),
            #[cfg(not(target_arch = "wasm32"))]
            Source::Sqlite(snapshot, relation) => {
                snapshot.live_classes(*relation, index, now).map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                })
            }
        }
    }
}

impl Evaluator<'_> {
    pub(super) fn indexed_first(
        &self,
        id: QueryId,
        access: Access<'_>,
        labels: &mut LabelDictionary,
        budget: u64,
        counters: &mut EvalCounters,
    ) -> Result<Option<QueryOutput>, Refusal> {
        let Some(window) = sorted_window(self.plan, id) else {
            return Ok(None);
        };
        let Some(first) = window.first else {
            return Ok(None);
        };
        let Some(count) = window.rows else {
            return Ok(None);
        };
        let relation = window.relation;
        let key = access.source.relation();
        if key.lineage != self.plan.header.lineage || key.relation != relation {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        }
        let Index::Declared(grouped) = first.grouped else {
            return Ok(None);
        };
        let IndexDef::Ordered { keys } = &self.plan.relations[&relation].indexes
            [&commonfabric_core_ir::plan::SearchIndexId(grouped)]
        else {
            return Ok(None);
        };
        let (OrderColumn::Field { field: group }, OrderColumn::Field { field: rank }) =
            (&keys[0].column, &keys[1].column)
        else {
            return Ok(None);
        };
        let now = self.session.event_time();
        let classes = access.source.classes(first.grouped, now)?;
        let order_classes = access.source.classes(window.index, now)?;
        let mut observation = crate::cfc::membership(self.world, relation, labels)?;
        for class in classes.iter().chain(&order_classes) {
            let label = access.classes.get(class).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            if !labels
                .can_access_id(self.session.clearance(), label)
                .map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })?
            {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
            observation = labels.join_ids(&observation, label).map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
        }
        let count = count as usize;
        let mut order = WindowRead::new(window.index, 1);
        order.now = now;
        let nan = [Some(Value::Number(f64::NAN.to_bits()))];
        order.prefix = &nan;
        if !order.merge(access.source, &order_classes)?.rows.is_empty() {
            return Ok(None);
        }

        let mut selected = vec![];
        let mut cursor = None;
        let mut left = count.saturating_mul(8).saturating_mul(order_classes.len());
        let mut boundary = None;
        let mut kept = Vec::new();
        loop {
            if count == 0 {
                break;
            }
            let mut order = WindowRead::new(window.index, 1);
            order.now = now;
            order.after = cursor.as_ref();
            let page = order.merge(access.source, &order_classes)?;
            let Some(candidate) = page.rows.into_iter().next() else {
                break;
            };
            cursor = page.cursor;
            let Some(Value::Number(bits)) = candidate.fields.get(&rank.0) else {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                });
            };
            let score = f64::from_bits(*bits);
            if kept.len() >= count && boundary != Some(score) {
                break;
            }
            if left == 0 {
                return Ok(None);
            }
            left -= 1;
            let prefix = [Some(
                candidate
                    .fields
                    .get(&group.0)
                    .ok_or_else(|| {
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::InvalidInput
                    })?
                    .clone(),
            )];
            let mut seek = WindowRead::new(first.grouped, 1);
            seek.prefix = &prefix;
            seek.now = now;
            if seek
                .merge(access.source, &classes)?
                .rows
                .first()
                .is_some_and(|r| r.id == candidate.id)
            {
                boundary = Some(score);
                kept.push((score, candidate));
            }
            if cursor.is_none() {
                break;
            }
        }
        for run in kept.chunk_by(|a, b| a.0 == b.0) {
            let mut tied = vec![];
            for (_, row) in run {
                let mut earliest = row.clone();
                if run.len() > 1 {
                    let prefix = [row.fields.get(&group.0).cloned()];
                    let mut seek = WindowRead::new(first.grouped, left.saturating_add(1));
                    seek.now = now;
                    seek.prefix = &prefix;
                    let entries = seek.merge(access.source, &classes)?.rows;
                    if entries.len() > left {
                        return Ok(None);
                    }
                    left -= entries.len();
                    if let Some(min) = entries
                        .into_iter()
                        .min_by(|a, b| position(a).cmp(&position(b)))
                    {
                        earliest = min;
                    }
                }
                tied.push((earliest, row));
            }
            tied.sort_by(|a, b| position(&a.0).cmp(&position(&b.0)));
            selected.extend(tied.into_iter().map(|(_, row)| row.clone()));
            if selected.len() >= count {
                break;
            }
        }
        let mut world = crate::World {
            existence: [(relation, observation)].into(),
            field_labels: self.world.field_labels.clone(),
            ..Default::default()
        };
        let rows = selected
            .into_iter()
            .take(count)
            .enumerate()
            .map(|(i, mut row)| {
                row.occurrence = Some((i as u64).to_be_bytes().to_vec());
                crate::client::ConfirmedRow { row, relation }
            })
            .collect();
        crate::client::update_rows(
            &mut world,
            &crate::client::BrowserPolicy {
                time: now.max(0) as u64,
                ..Default::default()
            },
            self.plan,
            rows,
            access.classes,
            &labels.public(),
            &Default::default(),
        )?;
        super::super::query::evaluate(
            &Evaluator {
                world: &world,
                ..*self
            },
            (id, &[], None),
            labels.public(),
            labels,
            budget,
            counters,
            None,
        )
        .map(Some)
    }
}
