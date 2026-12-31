//! Generated states, and pairs of states a viewer cannot tell apart.
//!
//! A state is a neutral description, which each interpreter's test adapter
//! converts to its own types. Labels are indexes into one `Catalog`, so
//! every run of a case shares its label identifiers.

use std::collections::BTreeMap;

use commonfabric_core_ir::{
    identity::{Cause, Id, SiteId, SpaceIdentity, mint},
    plan::*,
};
use commonfabric_core_kernel::{
    Atom, Clearance, ExchangeRule, IntegrityAtom, IntegrityPattern, Label, LabelDictionary,
    MemoPosition, ModulePolicy, Operation as Evidence, PolicyRef, TimedLabel, make_principal,
};

use crate::{
    choices::Choices,
    schema::{self, Schema},
};

/// An index into `Catalog::labels`. Zero is the public label.
pub type LabelIndex = usize;

/// The time of every run, which decides whether a label has expired.
pub const NOW: u64 = 100;
/// The earliest expiry of any label. It has passed.
const EXPIRED: u64 = NOW - 50;
/// The principal who runs the handler.
pub const ACTOR: &str = "a";
/// Every principal a label can name. The actor is the first.
const PEOPLE: [&str; 3] = [ACTOR, "b", "c"];
/// The model of the installed embedding sink, and its dimension.
pub const MODEL: ([u8; 32], usize) = ([8; 32], 2);

/// The rules of the module policy that a case's labels can name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Exchange {
    /// No label names a policy.
    None,
    /// The readers of the space can read.
    Reader,
    /// A named operation removes the restriction.
    Release,
    /// The policy holds both rules, in the given order.
    ReaderThenRelease,
    ReleaseThenReader,
}

impl Exchange {
    fn rules(self) -> Vec<ExchangeRule> {
        let release = ExchangeRule::Transform {
            required: vec![release()],
            to_seal: false,
        };
        match self {
            Self::None => vec![],
            Self::Reader => vec![ExchangeRule::Reader],
            Self::Release => vec![release],
            Self::ReaderThenRelease => vec![ExchangeRule::Reader, release],
            Self::ReleaseThenReader => vec![release, ExchangeRule::Reader],
        }
    }
}

/// The space of the policy and of its readers.
const SPACE: [u8; 32] = [7; 32];

/// The policy that labels name under an exchange rule.
pub fn policy() -> PolicyRef {
    PolicyRef {
        module: [4; 32],
        symbol: "policy".into(),
        digest: [5; 32],
        space: SPACE,
    }
}

/// The operation whose evidence the release rule requires.
pub fn release() -> Evidence {
    Evidence::Verified {
        code_hash: policy().module,
        operation: "release".into(),
    }
}

/// Plan data, with a label on each value it contains.
#[derive(Clone, Debug, PartialEq)]
pub enum Data {
    Undefined,
    Null,
    Some(Box<Cell>),
    Bool(bool),
    Int(i64),
    Number(Number),
    Decimal(i64, u32),
    Text(String),
    Principal(String),
    Time(i64),
    Date(i64),
    Enum(u32),
    Record(BTreeMap<u32, Cell>),
    Union(u32, Box<Cell>),
    Array(Vec<Cell>),
    Vector(VectorOrigin, Vec<Component>),
    Row(RelationId, Id),
    Field {
        relation: RelationId,
        row: Id,
        field: FieldId,
        writable: bool,
    },
    Handle(Id),
    Blob(u8),
}

/// A value and its label.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub data: Data,
    pub label: LabelIndex,
}

/// A stored row, with its place where it differs from identifier order.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredRow {
    pub existence: LabelIndex,
    pub fields: BTreeMap<FieldId, Cell>,
    pub order: Option<(u64, LabelIndex)>,
}

/// The reads that a host answers.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum HostRead {
    Rows,
    OptionalRow,
    Occurrences,
    Occurrence,
    Embedding,
}

impl HostRead {
    /// Whether an operation makes this read.
    pub fn answers(self, operation: &Operation) -> bool {
        let one = |cardinality: &Cardinality| matches!(cardinality, Cardinality::OptionalRow);
        match operation {
            Operation::QueryRef { cardinality, .. } | Operation::OutputRead { cardinality, .. } => {
                self == if one(cardinality) {
                    Self::OptionalRow
                } else {
                    Self::Rows
                }
            }
            Operation::TextSearch { .. } | Operation::Nearest { .. } => self == Self::Rows,
            Operation::CollectionRead { .. } => self == Self::Occurrences,
            Operation::CollectionPointRead { .. } => self == Self::Occurrence,
            Operation::Embedding { .. } => self == Self::Embedding,
            _ => false,
        }
    }
}

/// A host's answer. It depends on neither the request nor staged changes,
/// so its labels name every contributor.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// The value, or the label of a missing row.
    pub value: Result<Cell, LabelIndex>,
    pub work: (u64, LabelIndex),
}

/// The data of one run.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub arguments: Vec<Cell>,
    pub owner: Cell,
    pub rows: BTreeMap<(RelationId, Id), StoredRow>,
    pub tombstones: BTreeMap<(RelationId, Id), LabelIndex>,
    pub answers: BTreeMap<HostRead, Answer>,
}

/// The labels, principals and policies that both states of a pair share.
pub struct Catalog {
    pub dictionary: LabelDictionary,
    pub labels: Vec<TimedLabel>,
    /// Whether the viewer may not read each label.
    pub hidden: Vec<bool>,
    /// Whether some destinations refuse some writes.
    strict: bool,
    /// Whether few values have a label. A viewer who is refused everything
    /// shows no missing join, so these pairs find the most.
    sparse: bool,
    /// The labels the actor can read. A run stops where it reads another.
    readable: Vec<LabelIndex>,
    pub actor: Clearance,
    pub viewer: Clearance,
    /// The label on the actor's own name.
    pub principal: LabelIndex,
    pub origin: EventOrigin,
    pub existence: BTreeMap<RelationId, LabelIndex>,
    /// The bound on the existence label of any row, stored or not.
    pub bounds: BTreeMap<RelationId, LabelIndex>,
    pub fields: BTreeMap<(RelationId, FieldId), LabelIndex>,
    pub ceilings: BTreeMap<Target, Ceiling>,
    pub claim: (LabelIndex, Clearance),
    /// The embedding sink's request ceiling and response label.
    pub embedding: (LabelIndex, LabelIndex),
}

/// A destination of writes.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Target {
    Field(RelationId, FieldId),
    Membership(RelationId),
    Handler(HandlerId),
    Effect(EffectId),
    Space,
    Member(InterfaceId, VerbId),
    Verb(Id),
    Collection(Id),
    Instance(SubPlanUseId),
}

/// The label a destination accepts, and the integrity it requires.
#[derive(Clone, Debug)]
pub struct Ceiling {
    pub label: LabelIndex,
    pub integrity: Option<Clearance>,
}

/// Two states that differ only in data the catalog's viewer cannot read.
pub struct Pair {
    pub catalog: Catalog,
    pub left: State,
    pub right: State,
}

/// The identity service of every run.
pub fn identity() -> SpaceIdentity {
    SpaceIdentity::new(&[7; 32])
}

/// The identifier of a relation's `index`th row, whether or not one is stored.
pub fn row_id(relation: RelationId, index: usize) -> Id {
    mint(
        &identity(),
        &Cause::Created {
            ingress: 1000 + index as u64,
            site: SiteId([100 + relation.0 as u8; 32]),
            ordinal: 0,
        },
    )
}

fn handle(kind: u8, index: usize) -> Id {
    row_id(RelationId(100 + u32::from(kind)), index)
}

fn clearance(facts: &[Atom], required: &[IntegrityPattern]) -> Clearance {
    Clearance::new(
        &make_principal(NOW, facts),
        required,
        MemoPosition::default(),
        None,
    )
}

/// Generates the facts of a viewer who acts for `people`. Under a policy,
/// each of them can also be a reader of its space.
fn facts(choices: &mut Choices, people: &[&str], exchange: Exchange) -> Vec<Atom> {
    let mut facts = vec![];
    for name in people {
        facts.push(Atom::User((*name).into()));
        if exchange != Exchange::None && choices.chance(60) {
            facts.push(Atom::SpaceReader {
                space: SPACE,
                principal: (*name).into(),
            });
        }
    }
    facts
}

fn authored(sender: &str) -> IntegrityPattern {
    IntegrityPattern::AuthoredBy {
        sender: Some(sender.into()),
        message_id: None,
    }
}

impl Catalog {
    fn new(choices: &mut Choices, schema: &Schema, exchange: Exchange) -> Self {
        // Any label that has not expired fits a ceiling at this one.
        let mut top: Vec<_> = PEOPLE
            .iter()
            .map(|name| vec![Atom::User((*name).into())])
            .collect();
        let mut dictionary = LabelDictionary::new();
        if exchange != Exchange::None {
            top.push(vec![Atom::ModulePolicy(Box::new(policy()))]);
            dictionary.install_exchange(vec![ModulePolicy {
                reference: policy(),
                rules: exchange.rules(),
            }]);
        }
        let top = Label {
            confidentiality: top,
            integrity: vec![],
        };
        let mut labels: Vec<_> = [Label::default(), top]
            .into_iter()
            .map(|label| dictionary.intern(label).expect("a well-formed label"))
            .collect();
        for _ in 0..8 {
            let mut id = dictionary
                .intern(label(choices, exchange))
                .expect("a well-formed label");
            // Evidence of the release operation, which its rule requires.
            if exchange != Exchange::None && choices.chance(35) {
                id = dictionary
                    .stamp(&id, std::slice::from_ref(&id), &release())
                    .expect("an interned label");
            }
            labels.push(id);
        }
        // Some pairs ask what the actor learns from its own run. The rest
        // let the actor read everything and watch another viewer.
        let (actor, viewer) = if choices.chance(30) {
            let mut people = vec![ACTOR];
            people.extend(PEOPLE[1..].iter().filter(|_| choices.chance(40)));
            let facts = facts(choices, &people, exchange);
            (facts.clone(), facts)
        } else {
            let viewer: Vec<_> = PEOPLE
                .iter()
                .filter(|_| choices.chance(40))
                .copied()
                .collect();
            (
                facts(choices, &PEOPLE, exchange),
                facts(choices, &viewer, exchange),
            )
        };
        let (actor, viewer) = (clearance(&actor, &[]), clearance(&viewer, &[]));
        let mut access = |viewer, label| {
            dictionary
                .can_access_id(viewer, label)
                .expect("the clearance is current")
        };
        let hidden = labels.iter().map(|label| !access(&viewer, label)).collect();
        let readable = (0..labels.len())
            .filter(|&index| access(&actor, &labels[index]))
            .collect();
        let required = [authored(PEOPLE[choices.below(2)])];
        let floor = clearance(&[], if choices.chance(50) { &required } else { &[] });
        let mut catalog = Self {
            dictionary,
            labels,
            hidden,
            readable,
            strict: choices.chance(35),
            sparse: choices.chance(60),
            actor,
            viewer,
            principal: 0,
            origin: if choices.chance(50) {
                EventOrigin::Session
            } else {
                EventOrigin::Engine
            },
            existence: BTreeMap::new(),
            bounds: BTreeMap::new(),
            fields: BTreeMap::new(),
            ceilings: BTreeMap::new(),
            claim: (0, floor),
            embedding: (0, 0),
        };
        catalog.principal = catalog.label(choices, 80);
        catalog.claim.0 = catalog.label(choices, 70);
        catalog.embedding = (catalog.ceiling(choices).label, catalog.label(choices, 70));
        for (&relation, definition) in &schema.plan.relations {
            let label = catalog.label(choices, 80);
            catalog.existence.insert(relation, label);
            let bound = catalog.label(choices, 40);
            catalog.bounds.insert(relation, bound);
            let ceiling = catalog.ceiling(choices);
            catalog
                .ceilings
                .insert(Target::Membership(relation), ceiling);
            for &field in definition.fields.keys() {
                let label = catalog.label(choices, 80);
                catalog.fields.insert((relation, field), label);
                let ceiling = catalog.ceiling(choices);
                catalog
                    .ceilings
                    .insert(Target::Field(relation, field), ceiling);
            }
        }
        let mut targets = vec![
            Target::Handler(schema::RECEIVE),
            Target::Effect(schema::REQUEST),
            Target::Space,
            Target::Member(schema::BOUND, schema::RECEIVE_VERB),
            Target::Instance(schema::CHILD),
            Target::Instance(schema::CHILD_REF),
        ];
        for index in 0..HANDLES {
            targets.push(Target::Collection(handle(COLLECTION, index)));
            targets.push(Target::Verb(handle(VERB, index)));
        }
        for target in targets {
            let ceiling = catalog.ceiling(choices);
            catalog.ceilings.insert(target, ceiling);
        }
        catalog
    }

    /// Chooses a label, which is public in at least `public` percent.
    fn label(&self, choices: &mut Choices, public: usize) -> LabelIndex {
        if choices.chance(100 - public) && (!self.sparse || choices.chance(20)) {
            if choices.chance(85) {
                *choices.pick(&self.readable)
            } else {
                choices.below(self.labels.len())
            }
        } else {
            0
        }
    }

    /// Chooses what a destination accepts. Most catalogs admit every write,
    /// since a handler that is always refused shows little.
    fn ceiling(&self, choices: &mut Choices) -> Ceiling {
        let label = match choices.below(10) {
            8 if self.strict => 0,
            9 if self.strict => choices.below(self.labels.len()),
            _ => 1,
        };
        let integrity =
            (self.strict && choices.chance(5)).then(|| clearance(&[], &[authored(PEOPLE[0])]));
        Ceiling { label, integrity }
    }

    /// Chooses an existence label that the relation's bound admits.
    fn existence(&mut self, choices: &mut Choices, relation: RelationId) -> LabelIndex {
        let bound = self.labels[self.bounds[&relation]].clone();
        let label = self.label(choices, 50);
        let source = self.labels[label].clone();
        let fits = self
            .dictionary
            .can_write_ids(&source, &bound)
            .expect("interned labels compare");
        if fits { label } else { 0 }
    }
}

/// Generates a conjunction of alternatives over the principals.
fn label(choices: &mut Choices, exchange: Exchange) -> Label {
    let mut confidentiality = vec![];
    for _ in 0..1 + choices.below(2) {
        let clause = if exchange != Exchange::None && choices.chance(50) {
            let mut clause = vec![Atom::ModulePolicy(Box::new(policy()))];
            if choices.chance(50) {
                clause.push(Atom::User((*choices.pick(&PEOPLE)).into()));
            }
            clause
        } else if choices.chance(10) {
            vec![Atom::Expires(*choices.pick(&[EXPIRED, NOW + 50]))]
        } else {
            let first = choices.below(PEOPLE.len());
            let mut clause = vec![Atom::User(PEOPLE[first].into())];
            if choices.chance(35) {
                let second = (first + 1 + choices.below(2)) % PEOPLE.len();
                clause.push(Atom::User(PEOPLE[second].into()));
            }
            clause
        };
        confidentiality.push(clause);
    }
    let integrity = if choices.chance(30) {
        vec![IntegrityAtom::AuthoredBy {
            sender: (*choices.pick(&PEOPLE)).into(),
            message_id: None,
        }]
    } else {
        vec![]
    };
    Label {
        confidentiality,
        integrity,
    }
}

const COLLECTION: u8 = 0;
const QUERY: u8 = 1;
const OUTPUT: u8 = 2;
const INSTANCE: u8 = 3;
const VERB: u8 = 4;
/// Distinct handles of each kind.
const HANDLES: usize = 2;
/// Row identifiers of each relation that a state can store or refer to.
const ROWS: usize = 5;

/// Fills a state with values of the plan's types.
struct Filler<'a> {
    choices: &'a mut Choices,
    schema: &'a Schema,
    catalog: &'a mut Catalog,
}

impl Filler<'_> {
    fn cell(&mut self, ty: TypeId) -> Cell {
        let label = self.catalog.label(self.choices, 65);
        self.labeled(ty, label)
    }

    fn labeled(&mut self, ty: TypeId, label: LabelIndex) -> Cell {
        Cell {
            data: self.data(ty),
            label,
        }
    }

    /// Generates the complete fields of a record or row.
    fn field(&mut self, field: &FieldType) -> Cell {
        if !field.optional {
            return self.cell(field.ty);
        }
        let label = self.catalog.label(self.choices, 65);
        self.optional(field.ty, label)
    }

    /// An optional field holds its value directly or is undefined.
    fn optional(&mut self, ty: TypeId, label: LabelIndex) -> Cell {
        let data = if self.choices.chance(65) {
            self.data(ty)
        } else {
            Data::Undefined
        };
        Cell { data, label }
    }

    fn data(&mut self, ty: TypeId) -> Data {
        const INTS: [i64; 8] = [0, 1, 2, 3, 5, -1, -4, i64::MAX];
        const NUMBERS: [f64; 7] = [0.0, 1.0, 2.0, 0.5, -3.0, f64::NAN, f64::INFINITY];
        const TEXTS: [&str; 6] = ["", "a", "ab", "a b", " 7 ", "z"];
        let t = self.schema.types;
        match self.schema.plan.types[ty.0 as usize].clone() {
            TypeDef::Null => Data::Null,
            TypeDef::Bool => Data::Bool(self.choices.below(2) == 1),
            TypeDef::Int => Data::Int(*self.choices.pick(&INTS)),
            TypeDef::Number => Data::Number(Number::new(*self.choices.pick(&NUMBERS))),
            TypeDef::Decimal { scale } => Data::Decimal(*self.choices.pick(&INTS[..7]), scale),
            TypeDef::String => Data::Text((*self.choices.pick(&TEXTS)).into()),
            TypeDef::Principal => Data::Principal((*self.choices.pick(&PEOPLE)).into()),
            TypeDef::Time => Data::Time(self.choices.below(5) as i64),
            TypeDef::Date => Data::Date(self.choices.below(5) as i64),
            TypeDef::Enum { cases } => Data::Enum(self.choices.below(cases.len()) as u32),
            TypeDef::Blob => Data::Blob(self.choices.below(3) as u8),
            TypeDef::Record { fields } => Data::Record(
                fields
                    .iter()
                    .map(|(&id, field)| (id, self.field(field)))
                    .collect(),
            ),
            TypeDef::Row { fields } => Data::Record(
                fields
                    .iter()
                    .map(|(&id, field)| (id.0, self.field(field)))
                    .collect(),
            ),
            TypeDef::Union { cases } => {
                let tag = self.choices.below(cases.len()) as u32;
                Data::Union(tag, Box::new(self.cell(cases[&tag])))
            }
            TypeDef::Array { element } => Data::Array(
                (0..self.choices.below(4))
                    .map(|_| self.cell(element))
                    .collect(),
            ),
            TypeDef::Vector { .. } => {
                let length = if self.choices.chance(10) { 3 } else { MODEL.1 };
                let components = (0..length)
                    .map(|_| {
                        Component::new(self.choices.below(4) as f32).expect("a finite component")
                    })
                    .collect();
                Data::Vector(VectorOrigin::Numbers, components)
            }
            TypeDef::Available { value } => Data::Some(Box::new(self.cell(value))),
            TypeDef::Reference { kind } => {
                let index = self.choices.below(ROWS);
                let shared = self.choices.below(HANDLES);
                match kind {
                    RefKind::RowRef { row_type } => {
                        let relation = match row_type {
                            ty if ty == t.item => schema::ITEMS,
                            ty if ty == t.signed => schema::SIGNED,
                            _ => schema::OCCURRENCES,
                        };
                        Data::Row(relation, row_id(relation, index))
                    }
                    RefKind::Writable { field, .. } => self.field_ref(index, field, true),
                    RefKind::FieldRef { field, .. } => self.field_ref(index, field, false),
                    RefKind::Collection { .. } => Data::Handle(handle(COLLECTION, shared)),
                    RefKind::Query { .. } => Data::Handle(handle(QUERY, shared)),
                    RefKind::Output { .. } => Data::Handle(handle(OUTPUT, shared)),
                    RefKind::Instance { .. } => Data::Handle(handle(INSTANCE, shared)),
                    RefKind::Verb { .. } => Data::Handle(handle(VERB, shared)),
                    kind => unreachable!("no state holds a {kind:?}"),
                }
            }
            ty => unreachable!("no state holds a {ty:?}"),
        }
    }

    fn field_ref(&self, index: usize, field: FieldId, writable: bool) -> Data {
        Data::Field {
            relation: schema::ITEMS,
            row: row_id(schema::ITEMS, index),
            field,
            writable,
        }
    }

    fn row(&mut self, relation: RelationId) -> StoredRow {
        let row_type = self.schema.plan.relations[&relation].row_type;
        let TypeDef::Row { fields } = self.schema.plan.types[row_type.0 as usize].clone() else {
            unreachable!("a relation's row type")
        };
        let mut stored = BTreeMap::new();
        for (id, field) in &fields {
            // An absent field reads as undefined at its declared label.
            if !field.optional || !self.choices.chance(15) {
                stored.insert(*id, self.field(field));
            }
        }
        StoredRow {
            existence: self.catalog.existence(self.choices, relation),
            fields: stored,
            order: if self.choices.chance(50) {
                let position = self.choices.below(6) as u64;
                Some((position, self.catalog.label(self.choices, 60)))
            } else {
                None
            },
        }
    }

    fn answer(&mut self, read: HostRead) -> Answer {
        let label = self.catalog.label(self.choices, 55);
        let value = if self.choices.chance(10) {
            Err(label)
        } else {
            Ok(self.response(read, label))
        };
        let work = self.choices.below(20) as u64;
        // A failed read reports one label, which covers its work as well.
        let work_label = match value {
            Ok(_) => self.catalog.label(self.choices, 70),
            Err(label) => label,
        };
        Answer {
            value,
            work: (work, work_label),
        }
    }

    fn response(&mut self, read: HostRead, label: LabelIndex) -> Cell {
        let t = self.schema.types;
        match read {
            HostRead::Rows => self.labeled(t.items, label),
            HostRead::Occurrences => self.labeled(t.occurrences, label),
            HostRead::OptionalRow | HostRead::Occurrence => {
                let ty = if read == HostRead::OptionalRow {
                    t.item
                } else {
                    t.occurrence
                };
                let data = if self.choices.chance(70) {
                    Data::Some(Box::new(self.cell(ty)))
                } else {
                    Data::Undefined
                };
                Cell { data, label }
            }
            HostRead::Embedding => {
                let data = match self.choices.below(3) {
                    0 => Data::Undefined,
                    1 => self.data(t.text),
                    _ => match self.data(t.vector) {
                        Data::Vector(_, mut components) => {
                            components.truncate(MODEL.1);
                            Data::Vector(VectorOrigin::Model { digest: MODEL.0 }, components)
                        }
                        _ => unreachable!("vector data"),
                    },
                };
                Cell { data, label }
            }
        }
    }

    fn state(&mut self) -> State {
        let t = self.schema.types;
        let mut arguments = vec![];
        for &ty in &self.schema.parameters {
            arguments.push(self.cell(ty));
        }
        let mut state = State {
            arguments,
            owner: self.cell(t.item_ref),
            rows: BTreeMap::new(),
            tombstones: BTreeMap::new(),
            answers: BTreeMap::new(),
        };
        for relation in [schema::ITEMS, schema::SIGNED, schema::OCCURRENCES] {
            for index in 0..ROWS {
                self.presence(&mut state, (relation, row_id(relation, index)));
            }
        }
        for read in [
            HostRead::Rows,
            HostRead::OptionalRow,
            HostRead::Occurrences,
            HostRead::Occurrence,
            HostRead::Embedding,
        ] {
            state.answers.insert(read, self.answer(read));
        }
        state
    }

    /// Stores a row, a tombstone or nothing under a key.
    fn presence(&mut self, state: &mut State, key: (RelationId, Id)) {
        match self.choices.below(10) {
            0..=8 => {
                state.rows.insert(key, self.row(key.0));
            }
            9 if self.choices.chance(50) => {
                let label = self.catalog.existence(self.choices, key.0);
                state.tombstones.insert(key, label);
            }
            _ => {}
        }
    }

    // The second state of a pair

    fn hidden(&self, label: LabelIndex) -> bool {
        self.catalog.hidden[label]
    }

    /// Redraws every value the viewer cannot read. Everything below a hidden
    /// value is hidden too, whatever its own label.
    fn vary(&mut self, cell: &mut Cell, ty: TypeId, optional: bool) {
        if self.hidden(cell.label) {
            if self.choices.chance(70) {
                *cell = if optional {
                    self.optional(ty, cell.label)
                } else {
                    self.labeled(ty, cell.label)
                };
            }
            return;
        }
        let definition = &self.schema.plan.types[ty.0 as usize];
        match (&mut cell.data, definition.clone()) {
            (Data::Some(inner), TypeDef::Available { value }) => self.vary(inner, value, false),
            (Data::Some(inner), _) => self.vary(inner, ty, false),
            (Data::Record(cells), TypeDef::Record { fields }) => {
                for (id, cell) in cells {
                    self.vary(cell, fields[id].ty, fields[id].optional);
                }
            }
            (Data::Record(cells), TypeDef::Row { fields }) => {
                for (id, cell) in cells {
                    let field = &fields[&FieldId(*id)];
                    self.vary(cell, field.ty, field.optional);
                }
            }
            (Data::Union(tag, payload), TypeDef::Union { cases }) => {
                self.vary(payload, cases[tag], false);
            }
            (Data::Array(cells), TypeDef::Array { element }) => {
                for cell in cells {
                    self.vary(cell, element, false);
                }
            }
            _ => {}
        }
    }

    fn vary_state(&mut self, state: &mut State) {
        let t = self.schema.types;
        for (index, &ty) in self.schema.parameters.iter().enumerate() {
            self.vary(&mut state.arguments[index], ty, false);
        }
        self.vary(&mut state.owner, t.item_ref, false);
        for relation in [schema::ITEMS, schema::SIGNED, schema::OCCURRENCES] {
            let row_type = self.schema.plan.relations[&relation].row_type;
            let TypeDef::Row { fields } = self.schema.plan.types[row_type.0 as usize].clone()
            else {
                unreachable!("a relation's row type")
            };
            // The bound labels whether any row of the relation exists.
            let hidden = self.hidden(self.catalog.bounds[&relation]);
            for index in 0..ROWS {
                let key = (relation, row_id(relation, index));
                if hidden && self.choices.chance(40) {
                    state.rows.remove(&key);
                    state.tombstones.remove(&key);
                    self.presence(state, key);
                    continue;
                }
                let Some(row) = state.rows.get_mut(&key) else {
                    continue;
                };
                for (id, cell) in &mut row.fields {
                    self.vary(cell, fields[id].ty, fields[id].optional);
                }
                if let Some((position, label)) = &mut row.order
                    && self.catalog.hidden[*label]
                {
                    *position = self.choices.below(6) as u64;
                }
            }
        }
        for (&read, answer) in &mut state.answers {
            match &mut answer.value {
                Ok(cell) if !self.hidden(cell.label) => {
                    let ty = match read {
                        HostRead::Rows => t.items,
                        HostRead::Occurrences => t.occurrences,
                        HostRead::OptionalRow => t.item,
                        HostRead::Occurrence => t.occurrence,
                        HostRead::Embedding => t.text,
                    };
                    self.vary(cell, ty, false);
                }
                Ok(Cell { label, .. }) | Err(label) if self.hidden(*label) => {
                    let label = *label;
                    answer.value = if self.choices.chance(20) {
                        Err(label)
                    } else {
                        Ok(self.response(read, label))
                    };
                }
                _ => {}
            }
            if self.hidden(answer.work.1) {
                answer.work.0 = self.choices.below(20) as u64;
            }
        }
    }
}

/// Generates two states for a plan that agree on everything the viewer of
/// their catalog can read.
pub fn pair(choices: &mut Choices, schema: &Schema, exchange: Exchange) -> Pair {
    let mut catalog = Catalog::new(choices, schema, exchange);
    let mut filler = Filler {
        choices,
        schema,
        catalog: &mut catalog,
    };
    let left = filler.state();
    let mut right = left.clone();
    filler.vary_state(&mut right);
    Pair {
        catalog,
        left,
        right,
    }
}
