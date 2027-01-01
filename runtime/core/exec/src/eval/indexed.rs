//! Reads windows from a single durable position, merging approved class streams.

#[cfg(not(target_arch = "wasm32"))]
mod first;
#[cfg(not(target_arch = "wasm32"))]
pub mod groups;

use crate::Refusal;
#[cfg(not(target_arch = "wasm32"))]
use commonfabric_core_store::binding::RowScope;
use commonfabric_core_store::{
    image::{Cursor, RelationImage, Row},
    schema::{Index, RelationKey, Value},
};
use std::{
    cmp::Reverse,
    collections::{BTreeSet, BinaryHeap},
};

#[derive(Clone, Copy)]
pub enum Source<'a> {
    Loaded(&'a RelationImage),
    #[cfg(not(target_arch = "wasm32"))]
    Sqlite(
        &'a commonfabric_core_store::binding::Snapshot<'a>,
        RelationKey,
    ),
}

impl Source<'_> {
    pub(super) fn relation(&self) -> RelationKey {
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

    /// A single public stream already has the final order. An expired
    /// loaded slot requires a longer seek, so defer to the full evaluator.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn public_ids(&self, mount: Mount<'_>) -> Option<Vec<[u8; 32]>> {
        let source = mount.access.source;
        let limit = self.count.try_into().ok()?;
        let index = self.index;
        let prefix = self.prefix;
        match source {
            Source::Loaded(image) => image
                .window(commonfabric_core_store::image::Window {
                    index,
                    class: 0,
                    prefix,
                    reverse: false,
                    limit,
                })
                .ok()?
                .into_iter()
                .map(|slot| {
                    let row = image.row_header(slot)?;
                    (row.partition == 0 && row.expiry.is_none_or(|t| t >= self.now))
                        .then_some(row.id)
                })
                .collect(),
            Source::Sqlite(snapshot, relation) => snapshot
                .scoped_window_ids(
                    relation,
                    commonfabric_core_store::binding::Window {
                        index,
                        class: 0,
                        prefix,
                        reverse: false,
                        limit,
                    },
                    self.now,
                    mount.scope,
                )
                .ok()?
                .into_iter()
                .map(|(id, part)| {
                    (part == mount.scope.map_or(0, |scope| scope.partition)).then_some(id)
                })
                .collect(),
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
            if row.visibility.get(&self.index) != Some(class) {
                return Err(Refusal::Refused);
            }
            if row.expiry.is_none_or(|t| t >= self.now) {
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
    Comparison, Direction, ExecutablePlan, Exit, FieldId, FunctionId, IndexDef, Operation,
    Operator, OrderColumn, ParameterSource, QueryArgument, QueryId, RelationId, RowSetMode, Scope,
    TypeDef, ValueId, WindowAnchor,
};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_verify::Operand;
pub use commonfabric_core_verify::{plain_columns, plain_type};
use std::collections::BTreeMap;

/// A declared index whose first column is fixed by an equality. The host
/// supplies approved classes and keeps the original predicate as a residual
/// check. It must account for observations and skip audits outside the range.
pub struct EqualitySeek {
    relation: RelationKey,
    pub(super) index: Index,
}

impl EqualitySeek {
    /// Recognizes a scan followed by a pure field-to-caller equality. Only
    /// consumers of the filtered edge can use this restricted input.
    pub fn parameter(plan: &ExecutablePlan, id: QueryId) -> Option<Self> {
        let query = plan.queries.get(&id)?;
        let [parameter] = query.parameters.as_slice() else {
            return None;
        };
        if parameter.source == ParameterSource::Caller
            && let Some(read) = commonfabric_core_verify::row_lookup(plan, id)
            && let [test] = read.filter.tests.as_slice()
            && !read.filter.conditional
            && matches!(&test.value, Operand::Argument {
                argument: QueryArgument::Parameter { id },
                member: None,
            } if *id == parameter.id)
            && let Some(declaration) = plan.interface.index_reads.get(&id)
            && plan.relations[&read.relation].scope == Scope::PerSpace
        {
            return Some(Self {
                relation: RelationKey {
                    lineage: plan.header.lineage,
                    relation: read.relation,
                },
                index: Index::Declared(declaration.index.0),
            });
        }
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

#[derive(Clone, Copy)]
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
        #[cfg(not(target_arch = "wasm32"))]
        if self.instance_scoped {
            return Ok(None);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if query
            .nodes
            .get(1)
            .is_some_and(|n| matches!(n.operator, Operator::FirstRows { .. }))
        {
            return self.indexed_first(id, access, labels, budget, counters);
        }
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
            (index, Some((snapshot, target, field)))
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
                // A class covers the whole row. Only the scan can tell a view
                // which of the fields its reader may not read.
                if self.isolated {
                    return Ok(None);
                }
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
        let (rows, counts) = if let Some((snapshot, target, field)) = aggregate {
            let groups = super::derived::representatives(
                snapshot, key, target, read.index, &nonempty, read.count,
            )?;
            // A representative with evidence cannot speak for the other
            // equal keys. Let the evaluator intersect their evidence.
            for row in &groups.rows {
                let class = row
                    .field_labels
                    .get(&field.0)
                    .unwrap_or(&row.labels.derived);
                let key = access.classes.get(class).ok_or(Refusal::Refused)?;
                if !labels
                    .resolve(key)
                    .map_err(|_| Refusal::Refused)?
                    .integrity()
                    .is_empty()
                {
                    return Ok(None);
                }
            }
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
            labels.observed_public(),
            labels,
            budget,
            counters,
            #[cfg(not(target_arch = "wasm32"))]
            counts,
        )
        .map(Some)
    }
}

/// A verified selection of stored rows. An unbounded equality reads just
/// the equal range and leaves input order to the ordinary evaluator.
#[derive(Clone)]
pub struct SortedWindow {
    #[cfg(not(target_arch = "wasm32"))]
    pub first: Option<groups::FirstRows>,
    pub relation: RelationId,
    pub index: Index,
    pub rows: Option<u32>,
    pub sorted: bool,
    /// The first columns of the index with what each has to be.
    pub tests: Vec<(FieldId, Bound)>,
    /// How many of `tests` the evaluator runs on every row in their range.
    pub unconditional: usize,
    /// A condition that reads no row can keep the evaluator from the later
    /// tests and from the sort.
    pub conditional: bool,
}

#[derive(Clone)]
pub enum Bound {
    Value(Value),
    Absent,
    Input(commonfabric_core_ir::plan::InputId),
}

#[cfg(not(target_arch = "wasm32"))]
impl SortedWindow {
    /// Finds a row that reaches the last test any row in this class reaches.
    /// An arbitrary nonmatch could skip a confidential argument of a later
    /// test and lose its label when the result is empty.
    pub fn nonmatch(
        prefix: &[Option<Value>],
        mut first: impl FnMut(
            &[Option<Value>],
        ) -> commonfabric_core_store::binding::Result<
            Vec<commonfabric_core_store::binding::Row>,
        >,
    ) -> commonfabric_core_store::binding::Result<Vec<commonfabric_core_store::binding::Row>> {
        for length in (0..prefix.len()).rev() {
            let rows = first(&prefix[..length])?;
            if !rows.is_empty() {
                return Ok(rows);
            }
        }
        Ok(Vec::new())
    }

    /// Returns candidates for the ordinary evaluator from one pinned
    /// projection snapshot. The host checks both clearance and read bounds
    /// with the label dictionary at that position. A withheld contributor
    /// or an ambiguous observation requires the strict evaluation path.
    pub fn seek(
        &self,
        snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
        key: RelationKey,
        scope: RowScope,
        time: i64,
        prefix: &[Option<Value>],
        allows: impl Fn(u32) -> bool,
    ) -> commonfabric_core_store::binding::Result<Option<Vec<commonfabric_core_store::binding::Row>>>
    {
        use commonfabric_core_ir::plan::Number;
        use commonfabric_core_store::binding::Window;
        if key.relation != self.relation || prefix.len() != self.tests.len() {
            return Ok(None);
        }
        let classes = snapshot.projection_classes(key, self.index, time, scope)?;
        if classes.iter().any(|&class| !allows(class)) {
            return Ok(None);
        }
        if let Some(first) = &self.first {
            let indexes = commonfabric_core_store::binding::groups::Groups {
                relation: key,
                ordered: self.index,
                grouped: first.grouped,
                scope,
                time,
            };
            // Subtraction ties NaN with every rank even without an outer sort.
            if !indexes.ordered_ranks(snapshot, &allows)? {
                return Ok(None);
            }
            return first.rows(
                snapshot,
                indexes,
                &classes,
                self.rows.unwrap_or(u32::MAX) as usize,
                allows,
            );
        }
        let page = |class, prefix: &[Option<Value>], limit| {
            snapshot.scoped_window(
                key,
                Window {
                    index: self.index,
                    class,
                    prefix,
                    reverse: false,
                    limit,
                },
                Some((scope, time)),
            )
        };
        // The comparator observes the order labels even for a one-row slice.
        let mut limit = self
            .rows
            .unwrap_or(u32::MAX)
            .max(if self.sorted { 2 } else { 1 });
        if self.sorted && limit != u32::MAX {
            // Subtraction treats NaN as tied with every value. In this case
            // let the comparator see the whole equal range in input order.
            let mut unordered = prefix.to_vec();
            unordered.push(Some(Value::Number(Number::new(f64::NAN).bits())));
            for &class in &classes {
                if !page(class, &unordered, 1)?.is_empty() {
                    if prefix.is_empty() {
                        return Ok(None);
                    }
                    limit = u32::MAX;
                    break;
                }
            }
        }
        let mut batches = vec![Vec::new(); classes.len()];
        if classes.len() <= 1 || limit == u32::MAX {
            for (batch, &class) in batches.iter_mut().zip(&classes) {
                *batch = page(class, prefix, limit)?;
            }
        } else {
            // Each class contributes its head to strict observations.
            // Advance only the winning stream, keeping at most one extra
            // head per other class beyond the global window.
            let next = |i: usize, after: Option<&Cursor>| {
                snapshot
                    .scoped_ordered_page(
                        key,
                        Window {
                            index: self.index,
                            class: classes[i],
                            prefix,
                            reverse: false,
                            limit: 1,
                        },
                        after,
                        Some((scope, time)),
                    )
                    .map(|mut rows| rows.pop())
            };
            let mut heap = BinaryHeap::new();
            let mut cursors = vec![None; classes.len()];
            for (i, batch) in batches.iter_mut().enumerate() {
                if let Some((order, cursor, row)) = next(i, None)? {
                    cursors[i] = Some(cursor);
                    batch.push(row);
                    heap.push(Reverse((order, i)));
                }
            }
            for _ in 1..limit {
                let Some(Reverse((_, i))) = heap.pop() else {
                    break;
                };
                if let Some((order, cursor, row)) = next(i, cursors[i].as_ref())? {
                    cursors[i] = Some(cursor);
                    batches[i].push(row);
                    heap.push(Reverse((order, i)));
                }
            }
        }
        let mut rows = Vec::new();
        let mut matches = 0;
        let mut needs_comparison = false;
        for (class, mut batch) in classes.into_iter().zip(batches) {
            let matched = !batch.is_empty();
            matches += batch.len();
            if !matched {
                // Strict membership observes existence and evaluates the
                // predicate even when no row passes it. Carry one nonmatch
                // through the evaluator to retain those observations.
                batch = Self::nonmatch(prefix, |key| page(class, key, 1))?;
            }
            // The filter ends at the first test that a row fails, so only the
            // first one certainly reads its field of a nonmatch.
            let read = if matched {
                self.unconditional
            } else {
                self.unconditional.min(1)
            };
            if class != 0
                && !batch.iter().any(|row| {
                    row.labels.existence == class
                        || self.tests[..read].iter().any(|(field, _)| {
                            row.field_labels
                                .get(&field.0)
                                .copied()
                                .unwrap_or(row.labels.derived)
                                == class
                        })
                })
            {
                // The visibility label also includes the sort key. It covers
                // the whole class only if the evaluator actually compares it.
                if !matched || !self.sorted || self.conditional {
                    return Ok(None);
                }
                needs_comparison = true;
            }
            for row in batch {
                if row.visibility.get(&self.index) != Some(&class)
                    || row.owner != scope.owner
                    || row.partition != scope.partition
                    || row.expiry.is_some_and(|t| t.0 < time)
                    || !allows(row.labels.existence)
                    || !allows(row.labels.derived)
                    || row.field_labels.values().any(|&label| !allows(label))
                {
                    return Ok(None);
                }
                rows.push(row);
            }
        }
        Ok((!needs_comparison || matches >= 2).then_some(rows))
    }
}

/// Selects the physical index for a verified row expression. Parameters
/// supplied by a singleton are bound by the host at the read snapshot.
pub fn sorted_window(plan: &ExecutablePlan, id: QueryId) -> Option<SortedWindow> {
    sorted_window_for(plan, id, &[])
}

pub fn sorted_window_for(
    plan: &ExecutablePlan,
    id: QueryId,
    caller: &[commonfabric_core_ir::plan::Literal],
) -> Option<SortedWindow> {
    use commonfabric_core_ir::plan::{Constant, Literal};
    let query = plan.queries.get(&id)?;
    // Directory readers materialize only the selected rows. A mounted
    // projection may capture other sources and needs a complete world.
    if matches!(
        query.nodes.last()?.operator,
        Operator::Project { filter: false, .. }
    ) {
        return None;
    }
    let read = commonfabric_core_verify::row_lookup(plan, id)?;
    // Without a rank the result is the common key. Selecting one winner
    // would omit the evidence of other occurrences (LABEL-116).
    if query
        .nodes
        .iter()
        .any(|node| matches!(node.operator, Operator::FirstRows { compare: None, .. }))
    {
        return None;
    }
    #[cfg(target_arch = "wasm32")]
    if read.grouped.is_some() {
        return None;
    }
    let relation = read.relation;
    let definition = plan.relations.get(&relation)?;
    if !matches!(definition.scope, Scope::PerSpace | Scope::PerUser)
        || query.row_set_mode != RowSetMode::Strict
        || !plain_columns(plan, definition)
    {
        return None;
    }
    let index = if let Some(declared) = plan.interface.index_reads.get(&id) {
        (declared.relation == relation).then_some(declared.index)?
    } else {
        definition.indexes.iter().find_map(|(&id, index)| {
            matches!(index,IndexDef::Ordered{keys} if read.accepts(definition,keys)).then_some(id)
        })?
    };
    let literal = |id: commonfabric_core_ir::plan::ConstantId| {
        let Constant::Value { value, .. } = plan.constants.get(id.0 as usize)? else {
            return None;
        };
        Some(value)
    };
    let bound = |arg: &QueryArgument| {
        let QueryArgument::Constant { id } = arg else {
            return None;
        };
        let Literal::Number { value } = literal(*id)? else {
            return None;
        };
        let value = f64::from_bits(value.bits());
        (value >= 0. && value.fract() == 0. && value <= u32::MAX as f64).then_some(value as u32)
    };
    let rows = if let Some(window) = read.window {
        if let Some(start) = window.offset {
            bound(&start)?;
        }
        Some(bound(&window.count)?)
    } else {
        None
    };
    let mut selection = SortedWindow {
        #[cfg(not(target_arch = "wasm32"))]
        first: read.grouped.map(|index| groups::FirstRows {
            grouped: Index::Declared(index.0),
            demand: Default::default(),
        }),
        relation,
        index: Index::Declared(index.0),
        rows,
        sorted: read.sort.is_some(),
        tests: Vec::new(),
        unconditional: read.filter.unconditional,
        conditional: read.filter.conditional,
    };
    for test in read.filter.tests {
        let (argument, member) = match test.value {
            Operand::Argument { argument, member } => (argument, member),
            Operand::NegatedZero => {
                selection
                    .tests
                    .push((test.field, Bound::Value(Value::number(0.))));
                continue;
            }
            Operand::Flag(value) => {
                let value = Bound::Value(Value::Bool(value));
                selection.tests.push((test.field, value));
                continue;
            }
            Operand::Absent => {
                selection.tests.push((test.field, Bound::Absent));
                continue;
            }
        };
        let value = match argument {
            QueryArgument::Constant { id } => literal(id)?,
            QueryArgument::Parameter { id } => {
                let position = query.parameters.iter().position(|p| p.id == id)?;
                match query.parameters[position].source {
                    ParameterSource::Caller => {
                        let before = query.parameters[..position].iter();
                        let before = before.filter(|p| p.source == ParameterSource::Caller);
                        caller.get(before.count())?
                    }
                    ParameterSource::Input { input }
                        if member.is_none() && plan.inputs.get(&input)?.wish.is_none() =>
                    {
                        selection.tests.push((test.field, Bound::Input(input)));
                        continue;
                    }
                    _ => return None,
                }
            }
            _ => return None,
        };
        let value = if let Some(member) = member {
            let Literal::Record { fields } = value else {
                return None;
            };
            &fields.iter().find(|f| f.field == member)?.value
        } else {
            value
        };
        let datum = super::constant_datum(value, &LabelDictionary::new().public());
        let ty = definition.fields[&test.field].ty.ty;
        let value = crate::client::encode_field(plan, ty, &datum).ok()?;
        selection.tests.push((test.field, Bound::Value(value)));
    }
    Some(selection)
}

/// One instance's index in a single snapshot. Hydration and evaluation can
/// share the public prefix only while both read this same collection.
#[cfg(not(target_arch = "wasm32"))]
pub struct InstanceIndex<'a> {
    snapshot: &'a commonfabric_core_store::binding::Snapshot<'a>,
    relation: RelationKey,
    scope: RowScope,
    prefix: std::cell::OnceCell<PublicPrefix>,
}

#[cfg(not(target_arch = "wasm32"))]
impl<'a> InstanceIndex<'a> {
    pub fn new(
        snapshot: &'a commonfabric_core_store::binding::Snapshot<'a>,
        relation: RelationKey,
        scope: RowScope,
    ) -> Self {
        Self {
            snapshot,
            relation,
            scope,
            prefix: Default::default(),
        }
    }
}

/// Ordered IDs of a short, unfiltered window with just the public key class.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub struct InstancePrefix {
    relation: RelationKey,
    scope: RowScope,
    index: Index,
    count: usize,
    ids: Vec<commonfabric_core_ir::identity::Id>,
}

#[cfg(not(target_arch = "wasm32"))]
impl InstancePrefix {
    pub fn index(&self) -> Index {
        self.index
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Evaluator<'_> {
    /// Returns the physical seek made by `instance_window_ids()`. Parameter
    /// filters and comparison functions must run against the live index.
    pub fn instance_prefix(&self) -> Option<InstancePrefix> {
        let mount = self.mounted?;
        let prefix = mount.prefix?.get()?;
        (prefix.prefix.is_empty() && !prefix.sorted && prefix.count <= 64).then_some(())?;
        Some(InstancePrefix {
            relation: mount.access.source.relation(),
            scope: mount.scope?,
            index: prefix.index,
            count: prefix.count,
            ids: prefix.ids.clone(),
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl InstanceIndex<'_> {
    /// Supplies a seek whose order, classes and live membership the host
    /// has established for this snapshot. The evaluator checks the query,
    /// membership label and arguments for each reader.
    pub fn use_prefix(&self, prefix: &InstancePrefix, now: i64) {
        if self.relation == prefix.relation && self.scope == prefix.scope {
            let _ = self.prefix.set(PublicPrefix {
                index: prefix.index,
                now,
                count: prefix.count,
                prefix: Vec::new(),
                sorted: false,
                ids: prefix.ids.clone(),
            });
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) struct PublicPrefix {
    pub index: Index,
    pub now: i64,
    pub count: usize,
    pub prefix: Vec<Option<Value>>,
    pub sorted: bool,
    pub ids: Vec<commonfabric_core_ir::identity::Id>,
}

/// A directory instance may narrow the mounted scan, but must never pass a
/// shared relation to whole-relation shortcuts such as grouped counts.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
pub(crate) struct Mount<'a> {
    pub(super) query: QueryId,
    pub(super) access: Access<'a>,
    scope: Option<RowScope>,
    // A page cannot fall back to an in-memory scan. Charge for the full
    // source even when only its selected candidates are resident.
    pub(super) page_bound: Option<usize>,
    pub(super) prefix: Option<&'a std::cell::OnceCell<PublicPrefix>>,
    pub(super) target: Option<(commonfabric_core_verify::ReferenceLookup, RowScope)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Mount<'_> {
    // A loaded image and an unscoped index can contain many principals.
    pub(super) fn supports(&self, scope: Scope) -> bool {
        match scope {
            Scope::PerSpace => self.scope.is_none_or(|s| s.partition == 0),
            Scope::PerUser => {
                matches!(self.access.source, Source::Sqlite(..))
                    && self.scope.is_some_and(|s| s.partition != 0)
            }
            _ => false,
        }
    }

    pub(super) fn target(self) -> Option<(commonfabric_core_verify::ReferenceLookup, Self)> {
        let (lookup, scope) = self.target?;
        let Source::Sqlite(snapshot, mut key) = self.access.source else {
            return None;
        };
        key.relation = lookup.target;
        let mut target = self;
        target.access.source = Source::Sqlite(snapshot, key);
        target.scope = Some(scope);
        target.target = None;
        Some((lookup, target))
    }

    pub(super) fn classes(&self, index: Index, now: i64) -> Option<Vec<u32>> {
        match (self.access.source, self.scope) {
            (Source::Sqlite(snapshot, relation), Some(scope)) => snapshot
                .projection_classes(relation, index, now, scope)
                .ok(),
            (source, None) => source.classes(index, now).ok(),
            _ => None,
        }
    }
}

impl Evaluator<'_> {
    /// Restrict this evaluator to the mounted query. A failed seek or a
    /// full-scan retry requires the host to supply the entire collection.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_instance_page<'a>(
        &'a self,
        world: &'a crate::World,
        bound: usize,
    ) -> Option<Evaluator<'a>> {
        let mut mounted = self.mounted?;
        mounted.scope?;
        mounted.page_bound = Some(bound);
        Some(Evaluator {
            world,
            mounted: Some(mounted),
            ..*self
        })
    }

    /// The host must supply the same scope and snapshot used to project
    /// this collection. Only the verified prefix can use the index.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_instance_prefix<'a>(
        &'a self,
        query: QueryId,
        index: &'a InstanceIndex<'a>,
        classes: &'a BTreeMap<u32, TimedLabel>,
    ) -> Evaluator<'a> {
        Evaluator {
            instance_scoped: true,
            mounted: Some(Mount {
                query,
                access: Access {
                    source: Source::Sqlite(index.snapshot, index.relation),
                    classes,
                },
                prefix: Some(&index.prefix),
                scope: Some(index.scope),
                page_bound: None,
                target: None,
            }),
            ..*self
        }
    }

    /// The evaluator's world must already be scoped to one instance.
    /// Mounts both sides of a reference filter from the same snapshot when
    /// possible. Otherwise the query reads that same scoped world.
    /// The class table must cover every label on the hydrated rows.
    /// Supply a scope only for complete per-space or per-user collections
    /// whose decoded references all resolve to live rows. A borrowed
    /// collection uses its supplier's scope.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_instance_lookup<'a>(
        &'a self,
        query: QueryId,
        snapshot: &'a commonfabric_core_store::binding::Snapshot<'a>,
        classes: &'a BTreeMap<u32, TimedLabel>,
        scope: impl Fn(RelationId) -> Option<RowScope>,
    ) -> Evaluator<'a> {
        let plan = self.plan();
        let mounted = commonfabric_core_verify::reference_lookup(plan, query).and_then(|lookup| {
            let key = RelationKey {
                lineage: plan.header.lineage,
                relation: lookup.relation,
            };
            Some(Mount {
                query,
                access: Access {
                    source: Source::Sqlite(snapshot, key),
                    classes,
                },
                prefix: None,
                scope: Some(scope(lookup.relation)?),
                page_bound: None,
                target: Some((lookup, scope(lookup.target)?)),
            })
        });
        Evaluator {
            mounted,
            instance_scoped: true,
            ..*self
        }
    }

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
        let reader = self.as_view();
        // A directory world contains just the instance's rows. Even when no
        // index qualified, global access would broaden that selection.
        #[cfg(not(target_arch = "wasm32"))]
        if self.instance_scoped {
            return reader.query(id, args, labels, budget, counters);
        }
        if args.is_empty()
            && let Some(source) = access
            && let Some(output) = reader.indexed_query(id, source, labels, budget, counters)?
        {
            return Ok(output);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(access) = access {
            return Evaluator {
                mounted: Some(Mount {
                    query: id,
                    access,
                    scope: None,
                    prefix: None,
                    page_bound: None,
                    target: None,
                }),
                ..reader
            }
            .query(id, args, labels, budget, counters);
        }
        reader.query(id, args, labels, budget, counters)
    }
}

/// How a handler reaches the rows that it reads. It has a reference to every
/// other row.
pub struct HandlerReads {
    /// The equality indexes that it reads, without those of `scans`.
    pub seeks: BTreeSet<(RelationId, commonfabric_core_ir::plan::SearchIndexId)>,
    /// The relations that it scans, or moves rows of.
    pub scans: BTreeSet<RelationId>,
}

/// Returns the equality indexes and the scans of the handler. Nested arms and
/// called helpers count.
pub fn handler_reads(
    plan: &ExecutablePlan,
    handler: &commonfabric_core_ir::plan::HandlerDef,
) -> Option<HandlerReads> {
    function_reads(plan, vec![handler.function], Some(handler))
}

/// Whether the functions of a scalar query can read rows only through
/// references. A nested query can have its own collection sources.
pub fn reads_by_reference(
    plan: &ExecutablePlan,
    query: &commonfabric_core_ir::plan::QueryDef,
) -> bool {
    let functions = query.dependencies(plan).functions;
    functions.iter().all(|id| {
        plan.functions[id.0 as usize]
            .effects
            .reads
            .queries
            .is_empty()
    }) && function_reads(plan, functions.into_iter().collect(), None)
        .is_some_and(|r| r.scans.is_empty() && r.seeks.is_empty())
}

/// Collects index lookups and scans across calls. In a scalar view a probe
/// checks one field through its row reference. A handler also has to account
/// for unavailable rows and moves in its write set.
fn function_reads(
    plan: &ExecutablePlan,
    mut functions: Vec<FunctionId>,
    handler: Option<&commonfabric_core_ir::plan::HandlerDef>,
) -> Option<HandlerReads> {
    let mut seeks = BTreeSet::new();
    let mut mandatory = BTreeSet::new();
    let mut visited = BTreeSet::new();
    while let Some(id) = functions.pop() {
        if !visited.insert(id) {
            continue;
        }
        let function = plan.functions.get(id.0 as usize)?;
        functions.extend(function.calls.iter().copied());
        let mut blocks = vec![&function.body];
        while let Some(block) = blocks.pop() {
            for ins in &block.instructions {
                match &ins.operation {
                    Operation::RowSeek {
                        relation, index, ..
                    } => {
                        seeks.insert((*relation, *index));
                    }
                    Operation::RowProbe { .. } if handler.is_none() => {}
                    Operation::RowScan { relation } | Operation::RowProbe { relation, .. } => {
                        mandatory.insert(*relation);
                    }
                    Operation::RowMoveAfter { .. } => mandatory.extend(&handler?.effects.removes),
                    Operation::Block { arm } => blocks.push(&arm.body),
                    Operation::If { yes, no, .. } => blocks.extend([&yes.body, &no.body]),
                    Operation::Loop { body, .. } => blocks.push(body),
                    Operation::Switch { arms, default, .. } => {
                        blocks.extend(arms.values().chain(default.as_deref()).map(|a| &a.body))
                    }
                    _ => {}
                }
            }
        }
    }
    seeks.retain(|(r, _)| !mandatory.contains(r));
    Some(HandlerReads {
        seeks,
        scans: mandatory,
    })
}
