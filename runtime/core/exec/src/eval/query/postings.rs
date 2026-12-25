//! Adapts a verified text search over the stored, filtered or mapped rows of a
//! collection to the native posting index.

mod document;
mod scan;
use super::*;
use commonfabric_core_oplib::search::Options;
use commonfabric_core_store::{binding, schema::Value as Stored, search as fts};
use commonfabric_core_verify::{InstalledPlan, VerifiedPlan};
pub use document::Document;
use document::{Functions, Part, Texts, part_value};
use std::{collections::BTreeSet, sync::Arc};

/// A search fed exclusively by one stored scan. The ordinal is scoped to
/// the installed executable and query, independent of the row numbers.
#[derive(Clone)]
pub struct Site {
    pub relation: RelationId,
    pub index: fts::Index,
    /// Retirement preserves the scan definition and durable row numbers.
    pub scan_only: bool,
    texts: Texts,
    plan: Option<Arc<InstalledPlan>>,
    spec: SearchSpec,
    target: QueryArgument,
    ranked: bool,
    owners: BTreeSet<[u8; 32]>,
}

pub struct Postings<'a> {
    pub expired: &'a BTreeSet<RelationId>,
    pub snapshot: &'a binding::Snapshot<'a>,
    pub sites: &'a BTreeMap<QueryId, Site>,
    pub classes: &'a dyn Classes,
}

/// Gives the label of a stored label class to a search.
pub trait Classes {
    fn label(&self, class: u32, labels: &mut LabelDictionary) -> Option<TimedLabel>;
}

impl Classes for BTreeMap<u32, TimedLabel> {
    fn label(&self, class: u32, _: &mut LabelDictionary) -> Option<TimedLabel> {
        self.get(&class).cloned()
    }
}

impl Site {
    /// A mounted directory collection can contain rows from several
    /// authors. Search only the owner partitions in the projection.
    pub fn for_owners(mut self, owners: BTreeSet<[u8; 32]>) -> Self {
        self.owners = owners;
        self
    }

    /// True if a row's entries come from functions of the plan. Writing them
    /// needs the plan that [`Site::with_plan`] sets.
    pub fn runs_functions(&self) -> bool {
        matches!(self.texts, Texts::Functions(_))
    }

    /// Sets the checked plan that this site was made from.
    pub fn with_plan(mut self, plan: Option<&Arc<InstalledPlan>>) -> Self {
        self.plan = plan.filter(|_| self.runs_functions()).cloned();
        self
    }

    /// The columns that are searched as they are stored.
    pub fn columns(&self) -> &[FieldId] {
        match &self.texts {
            Texts::Columns(columns) => columns,
            Texts::Functions(_) => &[],
        }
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
        let (relation, texts, fields, spec, target, ranked);
        if let Some(search) = plan.stored_text_search(query) {
            (relation, fields) = (search.relation, search.fields.len());
            (spec, target, ranked) = (search.spec, search.target, search.ranked);
            texts = Texts::Columns(search.fields);
        } else {
            let search = plan.computed_text_search(query)?;
            (relation, fields) = (search.relation, plan.literal_length(search.key)?);
            (spec, target, ranked) = (search.spec.clone(), search.target, true);
            texts = Texts::Functions(Arc::new(Functions::new(plan, search)?));
        }
        Some(Self {
            relation,
            index: fts::Index { id, fields },
            scan_only: false,
            texts,
            plan: None,
            spec,
            target: target.clone(),
            ranked,
            owners: BTreeSet::new(),
        })
        .filter(|site| site.index.fields != 0)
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
    /// evaluation before requesting the directory's winning rows. Returns
    /// None when ranking requires a complete projection at this snapshot.
    pub fn prepare_search(
        &self,
        source: &Postings,
        id: QueryId,
        arguments: &[Datum],
        page: Page,
        labels: &mut LabelDictionary,
    ) -> Result<Option<Prepared>, Refusal> {
        let site = source.sites.get(&id).ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Missing
        })?;
        let query = &self.plan.queries[&id];
        let budget = 16_777_216;
        let mut read = Read {
            evaluator: self,
            observation: labels.public(),
            shared: labels.public(),
            labels,
            counts: &mut EvalCounters::default(),
            fuel: Fuel::new(budget),
            budget,
            queries: vec![id],
            grouped_counts: None,
            omitted_fuel: 0,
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
        && !query
            .nodes
            .iter()
            .skip(3)
            .any(|n| n.operator.reads(NodeId(1)))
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
    ) -> Result<Option<Prepared>, Refusal> {
        let query = &self.evaluator.plan.queries[&id];
        self.existence(site.relation)?;
        let text = self.argument(&site.target, params)?;
        self.value(&text)?;
        if *text.value == Value::Undefined && site.ranked {
            if let Some(spec) = slice(query) {
                self.window_bounds(spec, params, 0)?;
            }
            return Ok(Some(Prepared {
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
            }));
        }
        let Value::Text(text) = &*text.value else {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        };
        let SearchSpec::Text {
            weights,
            any,
            prefix,
        } = &site.spec
        else {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        };
        let options = Options {
            weights: weights
                .as_ref()
                .map(|w| w.iter().map(|n| f64::from_bits(n.bits())).collect()),
            any: *any,
            prefix: *prefix,
        };
        let functions = match &site.texts {
            Texts::Functions(functions) => Some(&**functions),
            Texts::Columns(_) => None,
        };
        let compared = functions.map_or(&[][..], |f| &f.parts);
        let parts = try_map(compared, |(function, argument)| {
            Ok((*function, self.argument(argument, params)?))
        })?;
        let scan = |read: &mut Self| {
            let terms =
                commonfabric_core_oplib::search::query_terms(text, options.prefix, &mut read.fuel)
                    .map_err(search::fault)?;
            let mut hits = read.scan_search(
                source,
                site,
                &parts,
                &terms,
                &options,
                site.ranked && !counts(read.evaluator.plan, query),
            )?;
            if let Some(spec) = slice(query) {
                let (offset, count) = read.window_bounds(spec, params, hits.hits.len())?;
                hits.hits.drain(..offset.min(hits.hits.len()));
                hits.hits.truncate(count);
            }
            Ok(Some(Prepared {
                query: id,
                site: site.clone(),
                cursor_applied: false,
                observation: read.observation.clone(),
                rows: vec![],
                hits,
            }))
        };
        if site.scan_only {
            return scan(self);
        }
        if let Some(page) = &page
            && page.reference
        {
            let numbers = source
                .snapshot
                .text_numbers(site.index, page.owner)
                .map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Missing
                })?;
            let input = self.scan(site.relation, false, true)?;
            let mut documents = Vec::with_capacity(input.len());
            let mut order = Vec::with_capacity(input.len());
            let mut ids = Vec::with_capacity(input.len());
            for item in &input {
                if let Some(fields) = self.row_texts(site, item, &parts)? {
                    order.push(*numbers.get(item.id.as_bytes()).ok_or_else(|| {
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Missing
                    })?);
                    ids.push(item.id);
                    documents.push(fields);
                }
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
                        id: ids[hit.position].as_bytes().to_vec(),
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
            return Ok(Some(Prepared {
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
            }));
        }
        let owners: Vec<&[u8]> = match &page {
            Some(page) => vec![page.owner],
            None if site.owners.is_empty() => vec![&[]],
            None => site.owners.iter().map(|owner| &owner[..]).collect(),
        };
        // A row is tested by the comparisons in order. The keys end with
        // the first comparison that no row can satisfy.
        let mut selected = Vec::new();
        let mut tested = Vec::new();
        let mut failed = Vec::new();
        for &owner in &owners {
            let Some(functions) = functions else {
                selected.push(owner.to_vec());
                continue;
            };
            let mut values = Vec::new();
            if functions.filter.is_some() && parts.is_empty() {
                tested.push((Part::Tested(0).key(owner, &[]), None));
            }
            for (level, (_, value)) in parts.iter().enumerate() {
                let key = Part::Tested(level as u8).key(owner, &values);
                tested.push((key, Some(value)));
                values.extend(part_value(&value.value)?);
                if values.len() == level {
                    break;
                }
            }
            if values.len() == parts.len() {
                selected.push(Part::Selected.key(owner, &values));
            }
            let levels = 0..=values.len();
            failed.extend(levels.map(|n| Part::Failed(n as u8).key(owner, &values[..n])));
        }
        // The tested keys hold no postings. As sources they make a strict
        // search refuse where the filter would read a withheld column.
        let sources = selected
            .iter()
            .chain(tested.iter().map(|(key, _)| key))
            .map(|equality| fts::Source {
                index: site.index,
                equality,
            })
            .collect::<Vec<_>>();
        let mut readable = BTreeMap::new();
        let mut known = BTreeSet::new();
        let mut classes = BTreeMap::new();
        for (at, part) in sources.iter().enumerate() {
            let held = if at < selected.len() {
                source.snapshot.text_classes_for(site.index, part.equality)
            } else {
                source.snapshot.text_presence(site.index, part.equality)
            };
            classes.extend(held.map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            })?);
        }
        for (class, components) in classes {
            known.extend(components.first());
            let mut label = self.labels.public();
            for (field, class) in site.components(&components) {
                let stored = match class {
                    0 => None,
                    class => {
                        let next = source.classes.label(class, self.labels);
                        Some(next.ok_or_else(|| {
                            eprintln!("REF {}:{}", file!(), line!());
                            Refusal::Refused
                        })?)
                    }
                };
                let declared = field.map(|field| {
                    let labels = &self.evaluator.world.field_labels;
                    labels[&(site.relation, field)].clone()
                });
                for next in stored.iter().chain(&declared) {
                    let joined = self.labels.join_ids(&label, next);
                    label = joined.map_err(|_| {
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    })?;
                }
            }
            if self
                .labels
                .can_access_id(self.evaluator.session.clearance(), &label)
                .map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })?
            {
                readable.insert(class, label);
            }
        }
        let relation = commonfabric_core_store::schema::RelationKey {
            lineage: self.evaluator.plan.header.lineage,
            relation: site.relation,
        };
        let mut ranked = match source.snapshot.rank_partitions(
            &sources,
            &mut fts::Access {
                known_existence: &known,
                readable: &readable,
                dictionary: self.labels,
                mode: fts::RowMode::Strict,
            },
            text,
            &options,
        ) {
            Ok(ranked) => ranked,
            Err(fts::SearchError::NeedsRebuild) if page.is_some() => return Ok(None),
            Err(fts::SearchError::NeedsRebuild) => return scan(self),
            Err(fts::SearchError::Operation(op)) => return Err(search::fault(op)),
            Err(_) => {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
        };
        for key in &failed {
            let held = source.snapshot.text_presence(site.index, key);
            if !held
                .map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Missing
                })?
                .is_empty()
            {
                return match page {
                    Some(_) => Ok(None),
                    None => scan(self),
                };
            }
        }
        // Whether a row is in the filtered collection depends on every
        // value that the filter compared, also for the rows left out.
        for (key, parameter) in &tested {
            let held = source.snapshot.text_presence(site.index, key);
            let held = held.map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            })?;
            for (class, _) in &held {
                self.observe(readable.get(class).ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })?)?;
            }
            if let Some(parameter) = parameter.filter(|_| !held.is_empty()) {
                self.observe(&parameter.label)?;
            }
        }
        if counts(self.evaluator.plan, query) {
            return Ok(Some(Prepared {
                query: id,
                site: site.clone(),
                cursor_applied: false,
                observation: self.observation.clone(),
                hits: ranked.output,
                rows: vec![],
            }));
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
                    .ok_or_else(|| {
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Missing
                    })?;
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
                let texts = site.texts(self.evaluator.plan, &row)?;
                if let Some(page) = &page {
                    if row.owner != *page.owner || row.partition != 0 {
                        return Err(binding::Error::Format("Search owner mismatch"));
                    }
                    rows.push(row);
                }
                Ok(texts)
            })
            .map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
        Ok(Some(Prepared {
            query: id,
            site: site.clone(),
            cursor_applied,
            hits,
            rows,
            observation: self.observation.clone(),
        }))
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
            let id = Id::from_bytes(hit.cursor.row.id.as_slice().try_into().map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            })?);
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
                let row = self.evaluator.world.rows.get(&key).ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })?;
                self.scan_row(
                    &key,
                    row,
                    matches!(
                        self.evaluator.plan.types[query.nodes[0].row_type.0 as usize],
                        TypeDef::Reference { .. }
                    ),
                )?
            };
            if let Texts::Functions(functions) = &site.texts
                && let Some(project) = functions.project.filter(|_| !count)
            {
                output.record = self.unary(project, &output.record)?;
            }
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
