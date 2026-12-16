//! Reads windows from a single durable position, merging approved class streams.

use crate::Refusal;
use commonfabric_core_store::{
    image::{Cursor, RelationImage, Row},
    schema::{Index, RelationKey, Value},
};
use std::{
    cmp::Reverse,
    collections::{BTreeSet, BinaryHeap},
};

pub enum Source<'a> {
    Loaded(&'a RelationImage),
    #[cfg(not(target_arch = "wasm32"))]
    Sqlite(
        &'a commonfabric_core_store::binding::Snapshot<'a>,
        RelationKey,
    ),
}

impl Source<'_> {
    fn relation(&self) -> RelationKey {
        match self {
            Source::Loaded(image) => image.relation_key(),
            #[cfg(not(target_arch = "wasm32"))]
            Source::Sqlite(_, key) => *key,
        }
    }
}

pub struct WindowRead<'a> {
    pub index: Index,
    pub count: usize,
    pub prefix: &'a [Option<Value>],
    pub after: Option<&'a Cursor>,
    pub offset: usize,
    pub reverse: bool,
    pub now: i64,
}

type Page = Vec<(Vec<u8>, Cursor, Row)>;

impl WindowRead<'_> {
    pub fn new(index: Index, count: usize) -> Self {
        Self {
            index,
            count,
            prefix: &[],
            after: None,
            offset: 0,
            reverse: false,
            now: 0,
        }
    }

    fn page(
        &self,
        source: &Source<'_>,
        class: u32,
        limit: u32,
        after: Option<&Cursor>,
    ) -> Result<Page, Refusal> {
        let Self {
            index,
            reverse,
            prefix,
            ..
        } = *self;
        match source {
            Source::Loaded(relation) => relation
                .ordered_page(
                    commonfabric_core_store::image::Window {
                        index,
                        class,
                        prefix,
                        reverse,
                        limit,
                    },
                    after,
                )
                .map_err(|_| Refusal::InvalidInput),
            #[cfg(not(target_arch = "wasm32"))]
            Source::Sqlite(snapshot, relation) => snapshot
                .ordered_page(
                    *relation,
                    commonfabric_core_store::binding::Window {
                        index,
                        class,
                        prefix,
                        reverse,
                        limit,
                    },
                    after,
                )
                .map_err(|_| Refusal::InvalidInput)
                .map(|rows| {
                    rows.into_iter()
                        .map(|(key, cursor, row)| (key, cursor, row.into()))
                        .collect()
                }),
        }
    }

    /// Classes come from the authenticated visibility decision for this index.
    pub fn read(&self, source: Source<'_>, classes: &[u32]) -> Result<Vec<Row>, Refusal> {
        self.seek(source, classes).map(|(rows, _)| rows)
    }

    pub fn seek(
        &self,
        source: Source<'_>,
        classes: &[u32],
    ) -> Result<(Vec<Row>, Option<Cursor>), Refusal> {
        let page = self.merge(source, classes)?;
        Ok((page.rows, page.cursor))
    }

    fn merge(&self, source: Source<'_>, classes: &[u32]) -> Result<Selection, Refusal> {
        let mut heap = BinaryHeap::new();
        let mut streams = Vec::new();
        if self.count == 0 {
            return Ok(Selection::default());
        }
        let needed = self.count.checked_add(self.offset).ok_or(Refusal::Limit)?;
        let classes = classes.iter().copied().collect::<BTreeSet<_>>();
        // A single stream needs no merge. Otherwise only advance the winning
        // stream, so a large number of classes costs one head apiece.
        let batch = if classes.len() == 1 {
            u32::try_from(needed).map_err(|_| Refusal::Limit)?
        } else {
            1
        };
        for class in classes {
            let page = self.page(&source, class, batch, self.after)?;
            if let Some((key, ..)) = page.first() {
                heap.push(Reverse((key.clone(), streams.len())));
                streams.push((class, page.into_iter()));
            }
        }
        let mut result = Vec::new();
        let mut last = None;
        let mut end = None;
        let mut skipped = 0;
        while let Some(Reverse((_, i))) = heap.pop() {
            let (class, stream) = &mut streams[i];
            let (key, cursor, row) = stream.next().expect("heap holds stream heads");
            if row.expiry.is_none_or(|t| t > self.now) {
                if skipped < self.offset {
                    skipped += 1;
                } else {
                    result.push(row);
                    last = Some(cursor.clone());
                    if result.len() == self.count {
                        end = Some(key);
                        break;
                    }
                }
            }
            if stream.len() == 0 {
                *stream = self.page(&source, *class, 1, Some(&cursor))?.into_iter();
            }
            if let Some((key, ..)) = stream.as_slice().first() {
                heap.push(Reverse((key.clone(), i)));
            }
        }
        Ok(Selection {
            rows: result,
            cursor: last,
            end,
        })
    }
}

#[derive(Default)]
struct Selection {
    rows: Vec<Row>,
    cursor: Option<Cursor>,
    end: Option<Vec<u8>>,
}

/// A forward window's output and the corresponding initial and parked seeks.
pub struct Tracked {
    pub rows: Vec<Row>,
    pub cursor: Option<Cursor>,
    pub interests: Vec<super::invalidation::Interest>,
    pub ranges: Vec<super::invalidation::Range>,
}

impl WindowRead<'_> {
    /// Registers all approved classes, including those currently empty. The
    /// last returned key bounds each class only when the page is full.
    pub fn tracked(
        &self,
        source: Source<'_>,
        classes: &[u32],
        partition: u32,
    ) -> Result<Tracked, Refusal> {
        use super::invalidation::{Interest, Range, Stream};
        if self.reverse || self.after.is_some() || !self.prefix.is_empty() {
            return Err(Refusal::InvalidInput);
        }
        let relation = source.relation();
        let input = commonfabric_core_ir::plan::ViewInput::Relation {
            relation: relation.relation,
        };
        let Selection { rows, cursor, end } = self.merge(source, classes)?;
        if rows.iter().any(|row| row.partition != partition) {
            return Err(Refusal::Refused);
        }
        let mut interests = vec![];
        let mut ranges = vec![];
        let upper = end
            .as_ref()
            .and(cursor.as_ref())
            .map(|cursor| cursor.values.clone())
            .unwrap_or_default();
        let end = end.map(|mut key| {
            key.push(0);
            key
        });
        for class in classes.iter().copied().collect::<BTreeSet<_>>() {
            let stream = Stream {
                relation,
                index: self.index,
                partition,
                class,
            };
            interests.push(Interest::Keys {
                stream,
                start: vec![],
                end: end.clone(),
            });
            ranges.push(Range {
                stream,
                input: input.clone(),
                lower: vec![],
                upper: upper.clone(),
            });
        }
        Ok(Tracked {
            rows,
            cursor,
            interests,
            ranges,
        })
    }
}

use super::{EvalCounters, Evaluator, QueryOutput};
use commonfabric_core_ir::plan::{
    Comparison, Direction, ExecutablePlan, Exit, FieldId, IndexDef, Operation, Operator,
    OrderColumn, ParameterSource, QueryArgument, QueryId, RelationId, RelationSource, RowSetMode,
    Scope, TypeDef, ValueId, WindowAnchor,
};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use std::collections::BTreeMap;

/// A declared index whose first column is fixed by an equality. The host
/// supplies approved classes and keeps the original predicate as a residual
/// check. It must account for observations and skip audits outside the range.
pub struct EqualitySeek {
    relation: RelationKey,
    index: Index,
}

impl EqualitySeek {
    /// Recognizes a scan followed by a pure field-to-caller equality. Only
    /// consumers of the filtered edge can use this restricted input.
    pub fn parameter(plan: &ExecutablePlan, id: QueryId) -> Option<Self> {
        let query = plan.queries.get(&id)?;
        let [parameter] = query.parameters.as_slice() else {
            return None;
        };
        let [scan, filter, ..] = query.nodes.as_slice() else {
            return None;
        };
        let Operator::Scan { relation } = scan.operator else {
            return None;
        };
        let Operator::Project {
            from,
            sources,
            arguments,
            function,
            filter: true,
            ..
        } = &filter.operator
        else {
            return None;
        };
        if from.node.0 != 0
            || !sources.is_empty()
            || parameter.source != ParameterSource::Caller
            || !query.guards.is_empty()
            || !matches!(arguments.as_slice(), [QueryArgument::Parameter { id }] if *id == parameter.id)
        {
            return None;
        }
        let body = &plan.functions.get(function.0 as usize)?.body;
        let [get, compare] = body.instructions.as_slice() else {
            return None;
        };
        let Operation::RowGet {
            row: ValueId(1),
            field,
        } = get.operation
        else {
            return None;
        };
        let (Operation::IntCompare {
            op: Comparison::Equal,
            left,
            right,
        }
        | Operation::RefEq { left, right }) = compare.operation
        else {
            return None;
        };
        if !matches!((left.0, right.0), (2, 0) | (0, 2))
            || !matches!(
                body.exit,
                Exit::Return {
                    value: Some(ValueId(3))
                }
            )
        {
            return None;
        }
        Self::column(plan, relation, field)
    }

    /// Finds an ordered prefix or inverse index for a bound column.
    pub fn column(plan: &ExecutablePlan, relation: RelationId, field: FieldId) -> Option<Self> {
        let def = plan.relations.get(&relation)?;
        if def.scope != Scope::PerSpace {
            return None;
        }
        let index = def.indexes.iter().find_map(|(id, index)| {
            let matches = match index {
                IndexDef::Ordered { keys } => keys
                    .first()
                    .is_some_and(|k| k.column == OrderColumn::Field { field }),
                IndexDef::Inverse { reference } => *reference == field,
                _ => false,
            };
            matches.then_some(Index::Declared(id.0))
        })?;
        Some(Self {
            relation: RelationKey {
                lineage: plan.header.lineage,
                relation,
            },
            index,
        })
    }

    pub fn relation(&self) -> RelationKey {
        self.relation
    }

    /// Reads the entire equal range, including ties beyond a window boundary.
    pub fn read(
        &self,
        source: Source<'_>,
        classes: &[u32],
        value: Value,
        now: i64,
    ) -> Result<Vec<Row>, Refusal> {
        if source.relation() != self.relation {
            return Err(Refusal::InvalidInput);
        }
        let prefix = [Some(value)];
        let mut read = WindowRead::new(self.index, u32::MAX as usize);
        read.prefix = &prefix;
        read.now = now;
        read.read(source, classes)
    }
}

/// Snapshot and the host's label dictionary at that same position.
pub struct Access<'a> {
    pub source: Source<'a>,
    pub classes: &'a BTreeMap<u32, TimedLabel>,
}

impl Evaluator<'_> {
    /// Evaluates a stored, per-space window from an index. Returns `None`
    /// when the caller needs the full snapshot and ordinary evaluator.
    pub fn indexed_query(
        &self,
        id: QueryId,
        access: Access<'_>,
        labels: &mut LabelDictionary,
        budget: u64,
        counters: &mut EvalCounters,
    ) -> Result<Option<QueryOutput>, Refusal> {
        let query = self.plan.queries.get(&id).ok_or(Refusal::Missing)?;
        let (scan, window) = match query.nodes.as_slice() {
            [scan, window] => (scan, window),
            #[cfg(not(target_arch = "wasm32"))]
            [scan, _, window] => (scan, window),
            _ => return Ok(None),
        };
        let (Operator::Scan { relation }, Operator::Window { spec, from }) =
            (&scan.operator, &window.operator)
        else {
            return Ok(None);
        };
        let definition = &self.plan.relations[relation];
        let QueryArgument::Constant { id: count } = spec.count else {
            return Ok(None);
        };
        if from.node.0 + 1 != query.output.node.0
            || query.output.node.0 as usize + 1 != query.nodes.len()
            || !query.parameters.is_empty()
            || definition.scope != Scope::PerSpace
            || query.row_set_mode != RowSetMode::Strict
            || spec.offset.is_some()
            || spec.anchor != WindowAnchor::Start
            || spec.direction != Direction::Ascending
            || definition.fields.values().any(|f| {
                f.ty.requires_integrity.is_some()
                    || f.nested_path.is_some()
                    || !matches!(
                        self.plan.types[f.ty.ty.0 as usize],
                        TypeDef::Int
                            | TypeDef::Unit
                            | TypeDef::Decimal { .. }
                            | TypeDef::Number
                            | TypeDef::Bool
                            | TypeDef::Time
                            | TypeDef::Date
                            | TypeDef::String
                            | TypeDef::Bytes
                            | TypeDef::Enum { .. }
                            | TypeDef::Opaque
                            | TypeDef::Principal
                    )
            })
        {
            return Ok(None);
        }
        let key = access.source.relation();
        if key.lineage != self.plan.header.lineage || key.relation != *relation {
            return Err(Refusal::InvalidInput);
        }
        let direct = definition.indexes.iter().find_map(|(&id, i)| {
            matches!(i, IndexDef::Ordered { keys } if *keys == spec.order
                && keys.iter().any(|k| matches!(k.column,
                    commonfabric_core_ir::plan::OrderColumn::InputOrder |
                    commonfabric_core_ir::plan::OrderColumn::RowIdentity)))
            .then_some(id)
        });
        #[cfg(not(target_arch = "wasm32"))]
        let (index, aggregate) = if let [_, group, _] = query.nodes.as_slice() {
            let Source::Sqlite(snapshot, _) = access.source else {
                return Ok(None);
            };
            let Some((index, field)) =
                super::derived::count_index(self.plan, *relation, group, &spec.order)
            else {
                return Ok(None);
            };
            let Some(target) = snapshot.grouped_count(key, index.0, field.0) else {
                return Ok(None);
            };
            if snapshot
                .aggregate_has_expiries(target)
                .map_err(|_| Refusal::Missing)?
            {
                return Ok(None);
            }
            (index, Some((snapshot, target)))
        } else if let Some(index) = direct {
            (index, None)
        } else {
            return Ok(None);
        };
        #[cfg(target_arch = "wasm32")]
        let Some(index) = direct else { return Ok(None) };
        let mut observation = crate::cfc::membership(self.world, *relation, labels)?;
        let now = self.session.event_time();
        let nonempty = match access.source {
            Source::Loaded(image) => image
                .live_classes(Index::Declared(index.0), now)
                .map_err(|_| Refusal::InvalidInput)?,
            #[cfg(not(target_arch = "wasm32"))]
            Source::Sqlite(snapshot, key) => snapshot
                .live_classes(key, Index::Declared(index.0), now)
                .map_err(|_| Refusal::InvalidInput)?,
        };
        for class in &nonempty {
            let label = access.classes.get(class).ok_or(Refusal::Refused)?;
            if !labels
                .can_access_id(self.session.clearance(), label)
                .map_err(|_| Refusal::Refused)?
            {
                return Err(Refusal::Refused);
            }
            observation = labels
                .join_ids(&observation, label)
                .map_err(|_| Refusal::Refused)?;
        }
        let mut read = WindowRead::new(
            Index::Declared(index.0),
            super::query::size(&self.constant(count, labels)?)?,
        );
        read.now = self.session.event_time();
        #[cfg(not(target_arch = "wasm32"))]
        let (rows, counts) = if let Some((snapshot, target)) = aggregate {
            let groups = super::derived::representatives(
                snapshot, key, target, read.index, &nonempty, read.count,
            )?;
            (groups.rows, Some(groups.counts))
        } else {
            (read.read(access.source, &nonempty)?, None)
        };
        #[cfg(target_arch = "wasm32")]
        let rows = read.read(access.source, &nonempty)?;
        let mut world = crate::World {
            existence: [(*relation, observation)].into(),
            field_labels: self.world.field_labels.clone(),
            ..Default::default()
        };
        crate::client::update_rows(
            &mut world,
            &crate::client::BrowserPolicy {
                time: read.now.max(0) as u64,
                ..Default::default()
            },
            self.plan,
            rows.into_iter()
                .map(|row| crate::client::ConfirmedRow {
                    row,
                    relation: *relation,
                })
                .collect(),
            access.classes,
            &labels.public(),
            &Default::default(),
        )?;
        super::query::evaluate(
            &Evaluator {
                world: &world,
                ..*self
            },
            (id, &[], None),
            labels.public(),
            labels,
            budget,
            counters,
            #[cfg(not(target_arch = "wasm32"))]
            counts,
        )
        .map(Some)
    }
}

/// The most rows a window read from an index gives its reader. A window
/// that ends further in is answered by a pass.
const SORTED_WINDOW_ROWS: usize = 1024;

/// A query whose rows an index of the store selects: a window over a sort
/// of a stored relation's rows by one number field.
pub struct SortedWindow {
    /// The relation the query reads.
    pub relation: RelationId,
    /// The index the plan declares for the sort (PLAN-101).
    pub index: Index,
    /// How many rows from the start of the index hold the window.
    pub rows: usize,
}

/// Recognizes a query that reads a relation only as a window over a sort by
/// one number field, with an index declared for it (PLAN-101, STORE-38).
/// Evaluated on the first `rows` rows of the index, in every class, the
/// query gives what it gives on the whole relation, unless a row's field is
/// NaN, which the comparison and the index order differently.
pub fn sorted_window(plan: &ExecutablePlan, id: QueryId) -> Option<SortedWindow> {
    let query = plan.queries.get(&id)?;
    let (scan, sort, window, tail) = match query.nodes.as_slice() {
        [scan, sort, window] => (scan, sort, window, None),
        [scan, sort, window, tail] => (scan, sort, window, Some(tail)),
        _ => return None,
    };
    let (
        Operator::Scan { relation },
        Operator::Sort {
            from: sorted,
            compare,
        },
        Operator::Window { spec, from },
    ) = (&scan.operator, &sort.operator, &window.operator)
    else {
        return None;
    };
    // The one node that may follow reads the window's rows and nothing
    // else of the space.
    if let Some(tail) = tail {
        let Operator::Map {
            from,
            function,
            sub_key: None,
        } = &tail.operator
        else {
            return None;
        };
        let reads = &plan.functions.get(function.0 as usize)?.effects.reads;
        if from.node.0 != 2
            || reads.relations.iter().any(|read| read != relation)
            || reads.fields.iter().any(|read| read.relation != *relation)
            || !reads.queries.is_empty()
            || !reads.inputs.is_empty()
        {
            return None;
        }
    }
    let definition = plan.relations.get(relation)?;
    // A slice's bounds are its start and its end, as whole numbers from
    // zero up.
    let bound = |argument: &QueryArgument| {
        let QueryArgument::Constant { id } = argument else {
            return None;
        };
        match plan.constants.get(id.0 as usize)? {
            commonfabric_core_ir::plan::Constant::Value {
                value: commonfabric_core_ir::plan::Literal::Number { value },
                ..
            } => {
                let value = f64::from_bits(value.bits());
                (value >= 0.0 && value.fract() == 0.0 && value <= SORTED_WINDOW_ROWS as f64)
                    .then_some(value as usize)
            }
            _ => None,
        }
    };
    let rows = bound(&spec.count)?;
    if let Some(start) = &spec.offset {
        bound(start)?;
    }
    if sorted.node.0 != 0
        || from.node.0 != 1
        || query.output.node.0 as usize + 1 != query.nodes.len()
        || !query.parameters.is_empty()
        || definition.scope != Scope::PerSpace
        || !matches!(definition.source, RelationSource::Stored)
        || query.row_set_mode != RowSetMode::Strict
        || !matches!(spec.anchor, WindowAnchor::Slice)
        || spec.direction != Direction::Ascending
        || spec.order.len() != 2
        || spec.order[0].column != OrderColumn::InputOrder
        || spec.order[1].column != OrderColumn::RowIdentity
        || spec
            .order
            .iter()
            .any(|key| key.direction != Direction::Ascending)
        || !plain_columns(plan, definition)
    {
        return None;
    }
    let (sorted, field, direction) = commonfabric_core_verify::row_field_sort(plan, *compare)?;
    let keys = commonfabric_core_verify::sorted_window_key(field, direction);
    let index = definition.indexes.iter().find_map(|(&id, index)| {
        matches!(index, IndexDef::Ordered { keys: declared } if *declared == keys)
            .then_some(Index::Declared(id.0))
    })?;
    (sorted == *relation).then_some(SortedWindow {
        relation: *relation,
        index,
        rows,
    })
}

/// Whether every field of the relation is a scalar the index's reader
/// materializes as the loader does.
fn plain_columns(
    plan: &ExecutablePlan,
    definition: &commonfabric_core_ir::plan::RelationDef,
) -> bool {
    definition.fields.values().all(|f| {
        f.ty.requires_integrity.is_none()
            && f.nested_path.is_none()
            && f.storage != commonfabric_core_ir::plan::StorageClass::CollaborativeText
            && matches!(
                plan.types[f.ty.ty.0 as usize],
                TypeDef::Int
                    | TypeDef::Unit
                    | TypeDef::Decimal { .. }
                    | TypeDef::Number
                    | TypeDef::Bool
                    | TypeDef::Time
                    | TypeDef::Date
                    | TypeDef::String
                    | TypeDef::Bytes
                    | TypeDef::Enum { .. }
                    | TypeDef::Opaque
                    | TypeDef::Principal
            )
    })
}

impl Evaluator<'_> {
    /// Reads a verified view at the caller's snapshot. Unsupported compositions
    /// use the complete world supplied to the evaluator.
    pub fn read_view(
        &self,
        view: commonfabric_core_ir::plan::ViewId,
        args: &[crate::Datum],
        access: Option<Access<'_>>,
        labels: &mut LabelDictionary,
        budget: u64,
        counters: &mut EvalCounters,
    ) -> Result<QueryOutput, Refusal> {
        let id = self.plan.views.get(&view).ok_or(Refusal::Missing)?.query;
        if args.is_empty()
            && let Some(source) = access
            && let Some(output) = self.indexed_query(id, source, labels, budget, counters)?
        {
            return Ok(output);
        }
        self.query(id, args, labels, budget, counters)
    }
}
