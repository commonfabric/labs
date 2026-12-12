//! Adapts a verified text search over stored columns to the native posting index.

mod rank;
use super::*;
use commonfabric_core_oplib::search::Options;
use commonfabric_core_store::{binding, schema::Value as Stored, search as fts};
use std::collections::BTreeSet;

/// A search fed exclusively by one stored scan. The ordinal is scoped to
/// the installed executable and query, independent of the row numbers.
#[derive(Clone)]
pub struct Site {
    pub relation: RelationId,
    pub fields: Vec<FieldId>,
    pub index: fts::Index,
    spec: SearchSpec,
    target: QueryArgument,
    ranked: bool,
}

pub struct Postings<'a> {
    pub expired: &'a BTreeSet<RelationId>,
    pub snapshot: &'a binding::Snapshot<'a>,
    pub sites: &'a BTreeMap<QueryId, Site>,
    pub classes: &'a BTreeMap<u32, TimedLabel>,
}

fn columns(plan: &ExecutablePlan, key: FunctionId, relation: RelationId) -> Option<Vec<FieldId>> {
    let body = &plan.functions.get(key.0 as usize)?.body;
    let (last, reads) = body.instructions.split_last()?;
    let Operation::ArrayNew { elements } = &last.operation else {
        return None;
    };
    if body.parameters.len() != 1
        || reads.len() != elements.len() * 2
        || body.exit
            != (Exit::Return {
                value: Some(ValueId(body.instructions.len() as u32)),
            })
    {
        return None;
    }
    reads
        .chunks_exact(2)
        .zip(elements)
        .enumerate()
        .map(|(i, (pair, slot))| {
            let Operation::RowResolve {
                relation: r,
                row: ValueId(0),
            } = pair[0].operation
            else {
                return None;
            };
            let Operation::RowGet { row, field } = pair[1].operation else {
                return None;
            };
            (r == relation && row.0 as usize == 2 * i + 1 && slot.0 == row.0 + 1).then_some(field)
        })
        .collect()
}

impl Site {
    pub fn new(plan: &ExecutablePlan, query: &QueryDef, id: u32) -> Option<Self> {
        let [scan, search, ..] = query.nodes.as_slice() else {
            return None;
        };
        let Operator::Scan { relation } = scan.operator else {
            return None;
        };
        let def = &plan.relations[&relation];
        if def.scope != Scope::PerSpace
            || query.row_set_mode != RowSetMode::Strict
            || !query.guards.is_empty()
            || query
                .nodes
                .iter()
                .skip(2)
                .flat_map(|n| inputs(&n.operator))
                .any(|e| e.node.0 == 0)
        {
            return None;
        }
        let (fields, spec, target, ranked) = match &search.operator {
            Operator::TextSearch {
                index,
                text,
                mode,
                prefix,
                ..
            } => {
                let IndexDef::Text {
                    fields,
                    filter: None,
                    ..
                } = &def.indexes[index]
                else {
                    return None;
                };
                (
                    fields.iter().map(|f| f.column).collect(),
                    SearchSpec::Text {
                        weights: Some(fields.iter().map(|f| f.weight).collect()),
                        any: *mode == TextMatch::Any,
                        prefix: *prefix,
                    },
                    text,
                    false,
                )
            }
            Operator::IndexedSearch {
                sources,
                target,
                function,
                ..
            } => {
                let [source] = sources.as_slice() else {
                    return None;
                };
                let IndexDef::Search {
                    key,
                    filter: None,
                    parts,
                    spec,
                    ..
                } = &def.indexes[&source.index]
                else {
                    return None;
                };
                if !parts.is_empty()
                    || source.project.is_some()
                    || rank::canonical(plan, *function, None)? != spec
                {
                    return None;
                }
                (columns(plan, *key, relation)?, spec.clone(), target, true)
            }
            Operator::RecomputedSearch {
                target,
                function,
                direction: Direction::Descending,
                ..
            } => {
                // Row-reference keys can lower to a rank loop. Accept only the
                // direct column extractor over the original scan.
                let f = &plan.functions[function.0 as usize];
                let [key] = f.calls.iter().copied().collect::<Vec<_>>()[..] else {
                    return None;
                };
                let spec = rank::canonical(plan, *function, Some((relation, key)))?;
                (columns(plan, key, relation)?, spec.clone(), target, true)
            }
            _ => return None,
        };
        if !matches!(spec, SearchSpec::Text { .. })
            || fields.is_empty()
            || fields.iter().any(|key| {
                let f = &def.fields[key];
                f.ty.requires_integrity.is_some()
                    || f.ty.optional
                    || !matches!(plan.types[f.ty.ty.0 as usize], TypeDef::String)
            })
        {
            return None;
        }
        let index = fts::Index {
            id,
            fields: fields.len(),
        };
        Some(Self {
            relation,
            fields,
            index,
            spec,
            target: target.clone(),
            ranked,
        })
    }
}

impl Read<'_, '_> {
    pub(super) fn postings(
        &mut self,
        source: &Postings,
        site: &Site,
        query: &QueryDef,
        params: &Params,
    ) -> Result<Rows, Refusal> {
        self.existence(site.relation)?;
        let text = self.argument(&site.target, params)?;
        self.value(&text)?;
        if *text.value == Value::Undefined && site.ranked {
            return Ok(vec![]);
        }
        let Value::Text(text) = &*text.value else {
            return Err(Refusal::InvalidInput);
        };
        let SearchSpec::Text {
            weights,
            any,
            prefix,
        } = &site.spec
        else {
            return Err(Refusal::InvalidInput);
        };
        let options = Options {
            weights: weights
                .as_ref()
                .map(|w| w.iter().map(|n| f64::from_bits(n.bits())).collect()),
            any: *any,
            prefix: *prefix,
        };
        let mut limit = usize::MAX;
        if let Some(QueryNode {
            operator: Operator::Window { spec, .. },
            ..
        }) = query.nodes.get(2)
            && matches!(spec.anchor, WindowAnchor::Start | WindowAnchor::Slice)
            && spec.direction == Direction::Ascending
            && matches!(
                spec.order.first(),
                Some(OrderKey {
                    column: OrderColumn::InputOrder,
                    direction: Direction::Ascending
                })
            )
            && query
                .nodes
                .iter()
                .skip(3)
                .flat_map(|n| inputs(&n.operator))
                .all(|e| e.node.0 != 1)
            && matches!(
                spec.count,
                QueryArgument::Constant { .. } | QueryArgument::Parameter { .. }
            )
            && (spec.offset.is_none()
                || matches!(spec.offset,Some(QueryArgument::Constant{id}) if size(&self.evaluator.constant(id,self.labels)?)==Ok(0)))
        {
            let count = self.argument(&spec.count, params)?;
            if let Ok(n) = size(&count) {
                limit = n;
            }
        }
        let mut readable = BTreeMap::new();
        let mut known = BTreeSet::new();
        for (class, components) in source
            .snapshot
            .text_classes(site.index)
            .map_err(|_| Refusal::Missing)?
        {
            let mut label = self.labels.public();
            for (i, c) in components.into_iter().enumerate() {
                if i == 0 {
                    known.insert(c);
                }
                let next = if c == 0 {
                    self.labels.public()
                } else {
                    source.classes.get(&c).ok_or(Refusal::Refused)?.clone()
                };
                label = self
                    .labels
                    .join_ids(&label, &next)
                    .map_err(|_| Refusal::Refused)?;
            }
            for f in &site.fields {
                let declared = &self.evaluator.world.field_labels[&(site.relation, *f)];
                label = self
                    .labels
                    .join_ids(&label, declared)
                    .map_err(|_| Refusal::Refused)?;
            }
            if self
                .labels
                .can_access_id(self.evaluator.session.clearance(), &label)
                .map_err(|_| Refusal::Refused)?
            {
                readable.insert(class, label);
            }
        }
        let relation = commonfabric_core_store::schema::RelationKey {
            lineage: self.evaluator.plan.header.lineage,
            relation: site.relation,
        };
        let hits = source
            .snapshot
            .search_text(
                &[fts::Source {
                    index: site.index,
                    equality: &[],
                }],
                &mut fts::Access {
                    known_existence: &known,
                    readable: &readable,
                    dictionary: self.labels,
                    mode: fts::RowMode::Strict,
                },
                text,
                &options,
                fts::Window {
                    limit,
                    offset: 0,
                    after: None,
                },
                |snapshot, _, key| {
                    let id = key
                        .id
                        .as_slice()
                        .try_into()
                        .map_err(|_| binding::Error::Format("Invalid search identity"))?;
                    let row = snapshot
                        .get(relation, id)?
                        .ok_or(binding::Error::Format("Missing search row"))?;
                    site.texts(&row)
                },
            )
            .map_err(|e| match e {
                fts::SearchError::Operation(op) => search::fault(op),
                _ => Refusal::Refused,
            })?;
        self.observe(&hits.label)?;
        self.charge(hits.work.candidates_read)?;
        let mut rows = vec![];
        for (i, hit) in hits.hits.into_iter().enumerate() {
            let id = Id::from_bytes(
                hit.cursor
                    .row
                    .id
                    .try_into()
                    .map_err(|_| Refusal::InvalidInput)?,
            );
            let key = RowKey {
                relation: site.relation,
                id,
            };
            let row = self
                .evaluator
                .world
                .rows
                .get(&key)
                .ok_or(Refusal::Refused)?;
            let mut output = self.scan_row(
                &key,
                row,
                matches!(
                    self.evaluator.plan.types[query.nodes[0].row_type.0 as usize],
                    TypeDef::Reference { .. }
                ),
            )?;
            if site.ranked {
                let label = self.observation.clone();
                let number = |n| Datum::new(Value::Number(Number::new(n)), label.clone());
                let spans = hit
                    .spans
                    .iter()
                    .map(|s| {
                        Datum::new(
                            Value::Record(BTreeMap::from([
                                (0, number(s.end as f64)),
                                (1, number(s.field as f64)),
                                (2, number(s.start as f64)),
                            ])),
                            label.clone(),
                        )
                    })
                    .collect();
                let score = number(hit.cursor.score);
                output.record = Datum::new(
                    Value::Record(BTreeMap::from([
                        (0, output.record),
                        (1, score.clone()),
                        (2, Datum::new(Value::Array(spans), label.clone())),
                    ])),
                    label,
                );
                output.order = tuple(
                    vec![
                        Rc::new(QueryOrder::Field {
                            value: score,
                            direction: Direction::Descending,
                        }),
                        output.order,
                        Rc::new(QueryOrder::Identity(id)),
                    ],
                    Direction::Ascending,
                );
            } else {
                output.order = Rc::new(QueryOrder::Ordinal(i as u64));
            }
            rows.push(output);
        }
        Ok(rows)
    }
}

impl Site {
    pub fn texts(&self, row: &binding::Row) -> binding::Result<Vec<Text>> {
        self.fields
            .iter()
            .map(|f| {
                let Some(Stored::Text(bytes)) = row.fields.get(&f.0) else {
                    return Err(binding::Error::Format("Missing text search column"));
                };
                Text::from_index_key(bytes)
                    .map_err(|_| binding::Error::Format("Invalid text search column"))
            })
            .collect()
    }
}
