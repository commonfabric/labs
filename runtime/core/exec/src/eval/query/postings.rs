//! Adapts a verified text search over stored columns to the native posting index.

mod rank;
mod scan;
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
    /// Retirement preserves the scan definition and durable row numbers.
    pub scan_only: bool,
    spec: SearchSpec,
    target: QueryArgument,
    ranked: bool,
    owners: BTreeSet<[u8; 32]>,
}

pub struct Postings<'a> {
    pub expired: &'a BTreeSet<RelationId>,
    pub snapshot: &'a binding::Snapshot<'a>,
    pub sites: &'a BTreeMap<QueryId, Site>,
    pub classes: &'a BTreeMap<u32, TimedLabel>,
}

impl Site {
    /// A mounted directory collection can contain rows from several
    /// authors. Search only the owner partitions in the projection.
    pub fn for_owners(mut self, owners: BTreeSet<[u8; 32]>) -> Self {
        self.owners = owners;
        self
    }

    /// A directory view can load just the winning rows if later operators
    /// cannot inspect other rows or change which hits belong to the page.
    pub fn windowed(plan: &ExecutablePlan, query: &QueryDef) -> Option<Self> {
        Self::new(plan, query, 0).filter(|site| {
            crate::eval::indexed::plain_columns(plan, &plan.relations[&site.relation])
                && matches!(
                    plan.relations[&site.relation].source,
                    RelationSource::Stored
                )
                && query
                    .nodes
                    .iter()
                    .enumerate()
                    .skip(2)
                    .all(|(i, node)| match &node.operator {
                        Operator::Window { .. } => i == 2 && slice(query).is_some(),
                        Operator::Map {
                            function,
                            sub_key: None,
                            ..
                        } => {
                            let reads = &plan.functions[function.0 as usize].effects.reads;
                            reads.queries.is_empty()
                                && reads.relations.is_empty()
                                && reads.inputs.is_empty()
                                && reads.fields.is_empty()
                        }
                        Operator::Apply { .. } => counts(plan, query),
                        _ => false,
                    })
        })
    }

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
                (
                    plan.text_columns(*key, relation)?,
                    spec.clone(),
                    target,
                    true,
                )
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
                let columns = plan.text_columns(key, relation)?;
                let SearchSpec::Text { weights, .. } = spec else {
                    return None;
                };
                if !def.indexes.values().any(|index| matches!(index,
                    IndexDef::Text {fields,filter:None,..} if fields.len() == columns.len()
                        && fields.iter().enumerate().all(|(i,field)| field.column == columns[i]
                        && Some(&field.weight) == weights.as_ref().map_or(Some(&Number::new(1.0)), |w| w.get(i))))) {
                    return None;
                }
                (columns, spec.clone(), target, true)
            }
            _ => return None,
        };
        if !matches!(spec, SearchSpec::Text { .. }) || !plan.can_index_text(relation, &fields) {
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
            scan_only: false,
            owners: BTreeSet::new(),
        })
    }
}

/// A scalar length projection consumes the capped cardinality. No later
/// instruction can read the array, an element, or the source relation.
fn counts(plan: &ExecutablePlan, query: &QueryDef) -> bool {
    let [_, _, last] = query.nodes.as_slice() else {
        return false;
    };
    let Operator::Apply { sources, function } = &last.operator else {
        return false;
    };
    if !matches!(
        plan.types[query.nodes[0].row_type.0 as usize],
        TypeDef::Reference { .. }
    ) || sources.len() != 1
        || sources[0].node != NodeId(1)
        || query.output.node != NodeId(2)
    {
        return false;
    }
    let body = &plan.functions[function.0 as usize].body;
    let Some((first, rest)) = body.instructions.split_first() else {
        return false;
    };
    matches!(first.operation, Operation::ArrayLen { array: ValueId(0) })
        && rest.iter().all(|step| match &step.operation {
            Operation::Convert { value, .. } => value.0 != 0,
            Operation::RecordNew { fields } => fields.iter().all(|f| f.value.0 != 0),
            Operation::ArrayNew { elements } => elements.iter().all(|v| v.0 != 0),
            _ => false,
        })
        && matches!(body.exit,Exit::Return{value:Some(id)} if id.0!=0)
}

/// A ranked window for one execution at the pinned read position.
pub struct Prepared {
    pub(super) query: QueryId,
    site: Site,
    observation: TimedLabel,
    hits: fts::Results,
    pub rows: Vec<binding::Row>,
    /// The page cursor has already been applied to the ranked rows.
    pub cursor_applied: bool,
}

pub struct Page<'a> {
    pub owner: &'a [u8; 32],
    pub after: Option<Id>,
    pub count: usize,
    /// Score the full projection independently of the posting lists.
    pub reference: bool,
}

impl Evaluator<'_> {
    /// Resolves the same inputs and observes the same labels as graph
    /// evaluation before requesting the directory's winning rows.
    pub fn prepare_search(
        &self,
        source: &Postings,
        id: QueryId,
        arguments: &[Datum],
        page: Page,
        labels: &mut LabelDictionary,
    ) -> Result<Prepared, Refusal> {
        let site = source.sites.get(&id).ok_or(Refusal::Missing)?;
        let query = &self.plan.queries[&id];
        let budget = 16_777_216;
        let mut read = Read {
            evaluator: self,
            observation: labels.public(),
            labels,
            counts: &mut EvalCounters::default(),
            fuel: Fuel::new(budget),
            budget,
            queries: vec![id],
            grouped_counts: None,
            row_bytes: 0,
            unavailable: vec![],
            display: None,
        };
        let (params, _) = read.parameters(id, query, arguments)?;
        read.select(source, site, id, &params, Some(page))
    }
}

/// A sole consumer ordering by input order can slice identities before
/// payloads are decoded. Extra consumers need the entire search result.
pub fn slice(query: &QueryDef) -> Option<&Window> {
    let Operator::Window { spec, from } = &query.nodes.get(2)?.operator else {
        return None;
    };
    (from.node == NodeId(1)
        && matches!(spec.anchor, WindowAnchor::Start | WindowAnchor::Slice)
        && spec.direction == Direction::Ascending
        && matches!(
            spec.order.first(),
            Some(OrderKey {
                column: OrderColumn::InputOrder,
                direction: Direction::Ascending
            })
        )
        && spec
            .order
            .iter()
            .all(|k| !matches!(k.column, OrderColumn::Field { .. }))
        && query
            .nodes
            .iter()
            .skip(3)
            .flat_map(|n| inputs(&n.operator))
            .all(|e| e.node.0 != 1)
        && query.output.node.0 >= 2)
        .then_some(spec)
}

impl Read<'_, '_> {
    pub(super) fn select(
        &mut self,
        source: &Postings,
        site: &Site,
        id: QueryId,
        params: &Params,
        page: Option<Page>,
    ) -> Result<Prepared, Refusal> {
        let query = &self.evaluator.plan.queries[&id];
        self.existence(site.relation)?;
        let text = self.argument(&site.target, params)?;
        self.value(&text)?;
        if *text.value == Value::Undefined && site.ranked {
            if let Some(spec) = slice(query) {
                self.window_bounds(spec, params, 0)?;
            }
            return Ok(Prepared {
                query: id,
                site: site.clone(),
                cursor_applied: false,
                observation: self.observation.clone(),
                rows: vec![],
                hits: fts::Results {
                    hits: vec![],
                    label: self.labels.public(),
                    work: Default::default(),
                    audit_required: false,
                },
            });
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
        if site.scan_only {
            let terms =
                commonfabric_core_oplib::search::query_terms(text, options.prefix, &mut self.fuel)
                    .map_err(search::fault)?;
            let mut hits = self.scan_search(source, site, &terms, &options)?;
            if let Some(spec) = slice(query) {
                let (offset, count) = self.window_bounds(spec, params, hits.hits.len())?;
                hits.hits.drain(..offset.min(hits.hits.len()));
                hits.hits.truncate(count);
            }
            if site.ranked && !counts(self.evaluator.plan, query) {
                for hit in &mut hits.hits {
                    let id = Id::from_bytes(
                        hit.cursor
                            .row
                            .id
                            .as_slice()
                            .try_into()
                            .map_err(|_| Refusal::InvalidInput)?,
                    );
                    hit.spans = self
                        .search_document(
                            site,
                            &RowKey {
                                relation: site.relation,
                                id,
                            },
                            &terms,
                            true,
                        )?
                        .spans;
                }
            }
            return Ok(Prepared {
                query: id,
                site: site.clone(),
                cursor_applied: false,
                observation: self.observation.clone(),
                rows: vec![],
                hits,
            });
        }
        if let Some(page) = &page
            && page.reference
        {
            let numbers = source
                .snapshot
                .text_numbers(site.index, page.owner)
                .map_err(|_| Refusal::Missing)?;
            let input = self.scan(site.relation, true)?;
            let mut documents = Vec::with_capacity(input.len());
            let mut order = Vec::with_capacity(input.len());
            let world = self.evaluator.world;
            let relation = &self.evaluator.plan.relations[&site.relation];
            for item in &input {
                let row = &world.rows[&RowKey {
                    relation: site.relation,
                    id: item.id,
                }];
                order.push(*numbers.get(item.id.as_bytes()).ok_or(Refusal::Missing)?);
                let mut fields = Vec::with_capacity(site.fields.len());
                for &field in &site.fields {
                    let value = cfc::project_field(
                        world,
                        (site.relation, field),
                        &relation.fields[&field].ty,
                        row.fields.get(&field),
                        self.labels,
                    )?;
                    self.value(&value)?;
                    let Value::Text(t) = &*value.value else {
                        return Err(Refusal::InvalidInput);
                    };
                    fields.push(t.clone());
                }
                documents.push(fields);
            }
            let mut hits = commonfabric_core_oplib::search::search_numbered(
                &documents,
                text,
                &options,
                &order,
                &mut Fuel::new(u64::MAX),
            )
            .map_err(search::fault)?
            .into_iter()
            .map(|hit| fts::Hit {
                cursor: fts::Cursor {
                    score: hit.score,
                    source: 0,
                    position: hit.position as u64,
                    row: fts::RowKey {
                        relation: site.relation.0,
                        id: input[hit.position].id.as_bytes().to_vec(),
                    },
                },
                spans: hit.spans,
            })
            .collect::<Vec<_>>();
            if let Some(spec) = slice(query) {
                let (offset, count) = self.window_bounds(spec, params, hits.len())?;
                hits.drain(..offset.min(hits.len()));
                hits.truncate(count);
            }
            return Ok(Prepared {
                query: id,
                site: site.clone(),
                cursor_applied: false,
                observation: self.observation.clone(),
                rows: vec![],
                hits: fts::Results {
                    hits,
                    label: self.observation.clone(),
                    work: Default::default(),
                    audit_required: false,
                },
            });
        }
        let mut readable = BTreeMap::new();
        let mut known = BTreeSet::new();
        let sources = if let Some(page) = &page {
            vec![fts::Source {
                index: site.index,
                equality: page.owner,
            }]
        } else if site.owners.is_empty() {
            vec![fts::Source {
                index: site.index,
                equality: &[],
            }]
        } else {
            site.owners
                .iter()
                .map(|owner| fts::Source {
                    index: site.index,
                    equality: owner,
                })
                .collect()
        };
        let mut classes = BTreeMap::new();
        for part in &sources {
            classes.extend(
                source
                    .snapshot
                    .text_classes_for(site.index, part.equality)
                    .map_err(|_| Refusal::Missing)?,
            );
        }
        for (class, components) in classes {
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
        let mut ranked = source
            .snapshot
            .rank_partitions(
                &sources,
                &mut fts::Access {
                    known_existence: &known,
                    readable: &readable,
                    dictionary: self.labels,
                    mode: fts::RowMode::Strict,
                },
                text,
                &options,
            )
            .map_err(|e| match e {
                fts::SearchError::Operation(op) => search::fault(op),
                _ => Refusal::Refused,
            })?;
        if counts(self.evaluator.plan, query) {
            return Ok(Prepared {
                query: id,
                site: site.clone(),
                cursor_applied: false,
                observation: self.observation.clone(),
                hits: ranked.output,
                rows: vec![],
            });
        }
        let hits = &mut ranked.output.hits;
        if let Some(spec) = slice(query) {
            let (offset, count) = self.window_bounds(spec, params, hits.len())?;
            hits.drain(..offset.min(hits.len()));
            hits.truncate(count);
        }
        let mut cursor_applied = false;
        if let Some(page) = &page {
            if let Some(after) = page.after {
                let at = hits
                    .iter()
                    .position(|hit| hit.cursor.row.id == after.as_bytes())
                    .ok_or(Refusal::Missing)?;
                hits.drain(..=at);
                cursor_applied = true;
            }
            hits.truncate(page.count);
        }
        let mut rows = Vec::new();
        let hits = ranked
            .spans(|_, key| {
                let id = key
                    .id
                    .as_slice()
                    .try_into()
                    .map_err(|_| binding::Error::Format("Invalid search identity"))?;
                let row = source
                    .snapshot
                    .get(relation, id)?
                    .ok_or(binding::Error::Format("Missing search row"))?;
                let texts = site.texts(&row)?;
                if let Some(page) = &page {
                    if row.owner != *page.owner || row.partition != 0 {
                        return Err(binding::Error::Format("Search owner mismatch"));
                    }
                    rows.push(row);
                }
                Ok(texts)
            })
            .map_err(|_| Refusal::Refused)?;
        Ok(Prepared {
            query: id,
            site: site.clone(),
            cursor_applied,
            hits,
            rows,
            observation: self.observation.clone(),
        })
    }

    pub(super) fn search_hits(
        &mut self,
        prepared: &Prepared,
        query: &QueryDef,
    ) -> Result<Rows, Refusal> {
        let site = &prepared.site;
        let hits = &prepared.hits;
        self.observe(&prepared.observation)?;
        self.counts.index_rows += hits.work.rows_scored as u64;
        self.observe(&hits.label)?;
        self.charge(hits.work.candidates_read)?;
        let count = counts(self.evaluator.plan, query);
        let mut rows = vec![];
        for (i, hit) in hits.hits.iter().enumerate() {
            let id = Id::from_bytes(
                hit.cursor
                    .row
                    .id
                    .as_slice()
                    .try_into()
                    .map_err(|_| Refusal::InvalidInput)?,
            );
            let key = RowKey {
                relation: site.relation,
                id,
            };
            let mut output = if count {
                // Length only consumes the typed hit array. Its references
                // need no payload lookup or span reconstruction.
                OutputRow {
                    id,
                    order: ordinal(i),
                    record: Datum::new(
                        Value::Reference(Reference::Row(key)),
                        self.observation.clone(),
                    ),
                }
            } else {
                let row = self
                    .evaluator
                    .world
                    .rows
                    .get(&key)
                    .ok_or(Refusal::Refused)?;
                self.scan_row(
                    &key,
                    row,
                    matches!(
                        self.evaluator.plan.types[query.nodes[0].row_type.0 as usize],
                        TypeDef::Reference { .. }
                    ),
                )?
            };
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
