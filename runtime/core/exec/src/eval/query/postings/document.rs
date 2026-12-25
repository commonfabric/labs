//! What a text index holds of one stored row.
//!
//! A search over a `filter` or a `map` reads the index of the collection
//! beneath it (SEARCH-38, SEARCH-39). It scans the collection if one of its
//! functions reads an optional reference, unless the filter also compares the
//! reference itself with a row that exists. The functions of the search then run
//! when a row is written, on that row alone. A change to the keys or to the
//! classes that this module gives needs a new `search::FORMAT`.

use super::*;
use crate::{World, client};
use commonfabric_core_ir::{identity::key_bytes, plan::ComputedTextSearch};
use commonfabric_core_store::image;

/// All functions of a row together have the budget of one handler. The scan
/// evaluator charges a query for all of its rows from a larger one.
const BUDGET: u64 = 1_048_576;

/// Where the searched text of a row comes from.
#[derive(Clone)]
pub(super) enum Texts {
    Columns(Vec<FieldId>),
    Functions(Arc<Functions>),
}

pub(super) struct Functions {
    pub key: FunctionId,
    pub filter: Option<FunctionId>,
    /// Each comparison of a filter: the row's side and the parameter.
    pub parts: Vec<(FunctionId, QueryArgument)>,
    pub project: Option<FunctionId>,
    /// The comparisons with an optional reference, by position. The reference
    /// is absent once its target is removed (DATA-15), and the index keeps it.
    removable: Vec<usize>,
    /// Every column that decides the document of a row.
    reads: PlanKeys<FieldId>,
}

/// The kinds of keys that follow the owner in `search_parts.vals`.
#[derive(Clone, Copy)]
pub(super) enum Part {
    /// Rows for which the filter is true, by the values it compares.
    Selected,
    /// Rows that the filter leaves out whatever the parameters are.
    Excluded,
    /// Rows for which a function fails after this number of comparisons, by
    /// the values of those. A search that reaches one must fail as it does
    /// over the filtered collection, so it scans.
    Failed(u8),
    /// Every row that this number of comparisons does not decide, by the
    /// values of those. A strict search tests all of them.
    Tested(u8),
}

impl Part {
    pub fn key(self, owner: &[u8], values: &[Vec<u8>]) -> Vec<u8> {
        let mut key = owner.to_vec();
        match self {
            Self::Selected => key.push(1),
            Self::Excluded => key.push(2),
            Self::Failed(level) => key.extend([3, level]),
            Self::Tested(level) => key.extend([4, level]),
        }
        key.extend(values.iter().flatten());
        key
    }
}

/// A value of a comparison as part of a key. Nothing equals `NaN`.
pub(super) fn part_value(value: &Value) -> Result<Option<Vec<u8>>, Refusal> {
    if matches!(value, Value::Number(n) if f64::from_bits(n.bits()).is_nan()) {
        return Ok(None);
    }
    Ok(Some(order::Key::new(value)?.with(|key| key_bytes(&key))))
}

/// The projection of one row that its index entries are made from. A class
/// is named by the classes of the labels that it joins.
pub struct Document {
    pub equality: Vec<u8>,
    pub fields: Vec<Text>,
    pub contribution: Vec<u32>,
    pub tested: Vec<(Vec<u8>, Vec<u32>)>,
}

/// Whether a function of a row returns the value of one column, or the value in
/// an optional one.
fn gives_column(body: &Block) -> bool {
    if !matches!(body.exit, Exit::Return { value: Some(id) } if id.0 as usize == body.instructions.len())
    {
        return false;
    }
    let mut operations = body.instructions.iter().map(|step| &step.operation);
    if !matches!(operations.next(), Some(Operation::RowGet { .. })) {
        return false;
    }
    match (operations.next(), operations.next(), operations.next()) {
        (None, ..) => true,
        (Some(Operation::OptionalIsSome { .. }), Some(Operation::If { yes, no, .. }), None) => {
            let [get] = &yes.body.instructions[..] else {
                return false;
            };
            matches!(get.operation, Operation::OptionalGet { .. })
                && no.body.instructions.is_empty()
                && matches!(no.body.exit, Exit::InvalidValue)
        }
        _ => false,
    }
}

impl Functions {
    pub fn new(plan: &ExecutablePlan, search: ComputedTextSearch<'_>) -> Option<Self> {
        let ComputedTextSearch {
            relation,
            key,
            filter,
            parts,
            project,
            ..
        } = search;
        // A key holds the number of comparisons in one byte.
        if u8::try_from(parts.len()).is_err() {
            return None;
        }
        let mut reads = PlanKeys::new();
        let mut removable = Vec::new();
        // A row that such a comparison selects refers to a row that exists, so
        // everything else that the index has computed from the column is right.
        let mut decided = BTreeSet::new();
        for (function, _) in &parts {
            if gives_column(&plan.functions[function.0 as usize].body) {
                decided.extend(plan.row_fields(*function, relation, |_| true)?);
            }
        }
        let functions = [key].into_iter().chain(filter).chain(project);
        let functions = functions.map(|function| (function, None));
        let compared = parts.iter().enumerate();
        let compared = compared.map(|(at, (function, _))| (*function, Some(at)));
        for (function, comparison) in functions.chain(compared) {
            let body = &plan.functions[function.0 as usize].body;
            let [parameter] = body.parameters[..] else {
                return None;
            };
            if !matches!(
                plan.types[parameter.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::RowRef { .. }
                }
            ) {
                return None;
            }
            let fields = plan.row_fields(function, relation, |_| true)?;
            let columns = &plan.relations[&relation].fields;
            // Removing the target writes no row here, so what a function
            // computes from the reference can be out of date. A comparison of
            // the reference itself with a row that exists cannot.
            let mut optional = fields.iter().filter(|id| {
                let references = client::optional_references(plan, &columns[*id].ty);
                !references.is_empty()
            });
            if let Some(at) = comparison
                && gives_column(body)
            {
                removable.extend(optional.next().map(|_| at));
            } else if !optional.all(|id| decided.contains(id)) {
                return None;
            }
            reads.extend(fields);
        }
        Some(Self {
            key,
            filter,
            parts: parts.into_iter().map(|(f, p)| (f, p.clone())).collect(),
            project,
            removable,
            reads,
        })
    }

    /// Whether a comparison selects rows whose reference is absent, or names a
    /// row that is gone. The index still has the references to that row.
    pub fn selects_absent(&self, parts: &[(FunctionId, Datum)], world: &World) -> bool {
        let mut removable = self.removable.iter();
        removable.any(|&at| match &*parts[at].1.value {
            Value::Undefined => true,
            Value::Reference(Reference::Row(key)) => world.tombstones.contains_key(key),
            _ => false,
        })
    }

    fn document(
        &self,
        plan: &VerifiedPlan,
        relation: RelationId,
        width: usize,
        owner: &[u8],
        row: &binding::Row,
    ) -> Document {
        let mut tested = Vec::new();
        let mut values = Vec::with_capacity(self.parts.len());
        let found = RowRun::new(plan, self, relation, row).and_then(|mut run| {
            if !self.select(&mut run, owner, &mut values, &mut tested)? {
                return Ok(None);
            }
            let fields = search_texts(&run.call(self.key)?.value, width)?;
            // The search over the mapped collection fails with any of its
            // rows, so it also depends on what the map reads. A mapped value
            // itself is computed for the hits alone.
            if let Some(project) = self.project {
                run.call(project)?;
            }
            Ok(Some((fields, run.classes())))
        });
        let (part, (fields, contribution)) = match found {
            Ok(Some(found)) => (Part::Selected, found),
            // A row that no search ranks needs no words in the index.
            left_out => {
                let part = if left_out.is_ok() {
                    values.clear();
                    Part::Excluded
                } else {
                    Part::Failed(values.len() as u8)
                };
                let blank = vec![Text::from(""); width];
                (part, (blank, vec![row.labels.existence]))
            }
        };
        let equality = part.key(owner, &values);
        Document {
            equality,
            fields,
            contribution,
            tested,
        }
    }

    /// Tests the filter in the order of the scan evaluator, and collects the
    /// values of its comparisons. Returns false if no search selects the row.
    fn select(
        &self,
        run: &mut RowRun,
        owner: &[u8],
        values: &mut Vec<Vec<u8>>,
        tested: &mut Vec<(Vec<u8>, Vec<u32>)>,
    ) -> Result<bool, Refusal> {
        if let Some(filter) = self.filter {
            let Value::Bool(admitted) = *run.call(filter)?.value else {
                return Err(Refusal::InvalidInput);
            };
            if !admitted || self.parts.is_empty() {
                tested.push((Part::Tested(0).key(owner, &[]), run.classes()));
            }
            if !admitted {
                return Ok(false);
            }
        }
        for (level, (function, argument)) in self.parts.iter().enumerate() {
            let value = part_value(&run.call(*function)?.value)?;
            let key = Part::Tested(level as u8).key(owner, values);
            tested.push((key, run.classes()));
            let Some(value) = value else {
                return Ok(false);
            };
            if let QueryArgument::Constant { id } = argument
                && Some(&value) != part_value(&run.constant(*id)?)?.as_ref()
            {
                return Ok(false);
            }
            values.push(value);
        }
        Ok(true)
    }
}

/// The texts that a key function gives for a row, one for each field.
pub(super) fn search_texts(value: &Value, width: usize) -> Result<Vec<Text>, Refusal> {
    match value {
        Value::Array(texts) if texts.len() == width => try_map(texts, |text| match &*text.value {
            Value::Text(text) => Ok(text.clone()),
            _ => Err(Refusal::InvalidInput),
        }),
        _ => Err(Refusal::InvalidInput),
    }
}

/// Runs functions on one stored row. The row carries public labels here.
/// A document records the classes of the columns that the functions read.
struct RowRun<'a> {
    plan: &'a VerifiedPlan<'a>,
    row: &'a binding::Row,
    key: RowKey,
    world: World,
    labels: LabelDictionary,
    session: cfc::Session,
    reads: PlanKeys<FieldId>,
    /// What is left of the row's budget.
    budget: u64,
}

impl<'a> RowRun<'a> {
    fn new(
        plan: &'a VerifiedPlan<'a>,
        functions: &Functions,
        relation: RelationId,
        row: &'a binding::Row,
    ) -> Result<Self, Refusal> {
        let labels = LabelDictionary::new();
        let public = labels.public();
        let definition = &plan.relations[&relation];
        let mut references = PlanTable::new();
        references.insert(row.id, relation);
        let mut fields = BTreeMap::new();
        for id in &functions.reads {
            if let Some(value) = row.fields.get(&id.0) {
                targets(plan, definition.fields[id].ty.ty, value, &mut references);
                fields.insert(id.0, value.clone());
            }
        }
        let mut world = World::default();
        client::update_rows(
            &mut world,
            &Default::default(),
            plan,
            vec![client::ConfirmedRow {
                relation,
                row: image::Row {
                    id: row.id,
                    fields: fields.into_iter().collect(),
                    ..Default::default()
                },
            }],
            &Default::default(),
            &public,
            &references,
        )?;
        world.existence.insert(relation, public.clone());
        for &id in definition.fields.keys() {
            world.field_labels.insert((relation, id), public.clone());
        }
        let session = cfc::Session::authenticated(
            "".into(),
            public,
            cfc::Access::default().clearances(0, Default::default()).0,
            vec![],
            vec![],
            0,
        );
        Ok(Self {
            plan,
            row,
            key: RowKey {
                relation,
                id: Id::from_bytes(row.id),
            },
            world,
            labels,
            session,
            reads: PlanKeys::new(),
            budget: BUDGET,
        })
    }

    fn call(&mut self, function: FunctionId) -> Result<Datum, Refusal> {
        let row = Value::Reference(Reference::Row(self.key.clone()));
        let run = Evaluator::new(
            self.plan,
            &self.world,
            &self.session,
            &SpaceIdentity::new(&[0; 32]),
            &Default::default(),
            &Default::default(),
        )
        .function(
            function,
            vec![Datum::new(row, self.labels.public())],
            &mut self.labels,
            self.budget,
        )?;
        self.budget = self.budget.saturating_sub(run.fuel_used);
        self.reads
            .extend(run.observations.fields.keys().map(|(_, field)| *field));
        run.result.map_err(|_| Refusal::Refused)
    }

    fn constant(&self, id: ConstantId) -> Result<Value, Refusal> {
        let Some(Constant::Value { value, .. }) = self.plan.constants.get(id.0 as usize) else {
            return Err(Refusal::InvalidInput);
        };
        Ok(Value::literal(value, &self.labels.public()))
    }

    /// The classes of the row's existence and of the columns read so far,
    /// each column after its number.
    fn classes(&self) -> Vec<u32> {
        let mut classes = vec![self.row.labels.existence];
        for field in &self.reads {
            classes.extend([field.0, field_class(self.row, *field)]);
        }
        classes
    }
}

/// Finds the relations of the rows that a stored value names. The functions
/// can compare such a reference and cannot follow it.
fn targets(
    plan: &ExecutablePlan,
    ty: TypeId,
    value: &Stored,
    references: &mut PlanTable<[u8; 32], RelationId>,
) {
    match (&plan.types[ty.0 as usize], value) {
        (
            TypeDef::Reference {
                kind:
                    RefKind::RowRef { row_type }
                    | RefKind::FieldRef { row_type, .. }
                    | RefKind::Writable { row_type, .. },
            },
            Stored::Ref(id),
        ) if !references.contains_key(id) => {
            let mut relations = plan.relations.iter();
            if let Some((relation, _)) = relations.find(|(_, def)| def.row_type == *row_type) {
                references.insert(*id, *relation);
            }
        }
        (TypeDef::Optional { value: inner }, value) => targets(plan, *inner, value, references),
        (TypeDef::Union { cases }, Stored::Union(tag, Some(value))) => {
            if let Some(case) = cases.get(tag) {
                targets(plan, *case, value, references);
            }
        }
        (TypeDef::Array { element }, Stored::Array(items)) => {
            for item in items.iter().flatten() {
                targets(plan, *element, item, references);
            }
        }
        (TypeDef::Record { fields }, Stored::Record(values)) => {
            for (id, value) in values {
                if let Some(field) = fields.get(id) {
                    targets(plan, field.ty, value, references);
                }
            }
        }
        _ => {}
    }
}

/// The class that a loaded row gives to a column. A column without a value and
/// without a class of its own has the declared label alone.
fn field_class(row: &binding::Row, field: FieldId) -> u32 {
    let class = row.field_labels.get(&field.0).copied();
    let stored = row.fields.contains_key(&field.0);
    class.unwrap_or(if stored { row.labels.derived } else { 0 })
}

impl Site {
    /// True if both versions of a row give the same document.
    pub fn unchanged(&self, a: &binding::Row, b: &binding::Row) -> bool {
        let same = |f: &FieldId| {
            a.fields.get(&f.0) == b.fields.get(&f.0) && field_class(a, *f) == field_class(b, *f)
        };
        match &self.texts {
            Texts::Columns(fields) => fields.iter().all(same),
            Texts::Functions(functions) => functions.reads.iter().all(same),
        }
    }

    /// Projects a stored row whose entries follow `owner` in the index.
    pub fn document(&self, owner: &[u8], row: &binding::Row) -> binding::Result<Document> {
        match &self.texts {
            Texts::Columns(fields) => {
                let mut classes = vec![row.labels.existence];
                classes.extend(fields.iter().map(|&f| field_class(row, f)));
                Ok(Document {
                    equality: owner.to_vec(),
                    fields: columns(fields, row)?,
                    contribution: classes,
                    tested: vec![],
                })
            }
            Texts::Functions(functions) => {
                let plan = self.plan.as_ref().ok_or(binding::Error::Format(
                    "Missing plan for the functions of a search",
                ))?;
                Ok(functions.document(
                    &plan.verified(),
                    self.relation,
                    self.index.fields,
                    owner,
                    row,
                ))
            }
        }
    }

    /// The searched texts of a row that the index gave as a hit.
    pub(super) fn texts(
        &self,
        plan: &VerifiedPlan,
        row: &binding::Row,
    ) -> binding::Result<Vec<Text>> {
        match &self.texts {
            Texts::Columns(fields) => columns(fields, row),
            Texts::Functions(functions) => Ok(functions
                .document(plan, self.relation, self.index.fields, &[], row)
                .fields),
        }
    }

    /// Splits the components of a class into labels of the row and labels
    /// of its columns.
    pub(super) fn components(&self, classes: &[u32]) -> Vec<(Option<FieldId>, u32)> {
        let Some((existence, rest)) = classes.split_first() else {
            return vec![];
        };
        let mut components = vec![(None, *existence)];
        match &self.texts {
            Texts::Columns(fields) => {
                components.extend(fields.iter().map(|f| Some(*f)).zip(rest.iter().copied()))
            }
            Texts::Functions(_) => components.extend(
                rest.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&[field, text]| (Some(FieldId(field)), text)),
            ),
        }
        components
    }
}

fn columns(fields: &[FieldId], row: &binding::Row) -> binding::Result<Vec<Text>> {
    let text = |f: &FieldId| {
        let Some(Stored::Text(bytes)) = row.fields.get(&f.0) else {
            return Err(binding::Error::Format("Missing text search column"));
        };
        Text::from_index_key(bytes)
            .map_err(|_| binding::Error::Format("Invalid text search column"))
    };
    fields.iter().map(text).collect()
}
