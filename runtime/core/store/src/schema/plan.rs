//! Derives relational DDL from numeric identifiers and the plan's field types.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use commonfabric_core_ir::plan::{
    Direction, ExecutablePlan, FieldId, FunctionId, IndexDef, NestedMember, Operator, OrderColumn,
    OrderKey, PlanTable, RelationDef, RelationId, RelationSource, TypeId,
};
#[cfg(feature = "server")]
use serde::{Deserialize, Serialize};

use super::{
    Index, RelationKey, Value,
    key::Kind,
    packed::Layout,
    semantic::{FieldTypeShape, SemanticType},
};

/// The table of the large values, which the rows of all tables name by their hash.
macro_rules! blobs {
    () => {
        r"
-- A rowid leaf can hold nearly a full page of payload. Keep the hash
-- index separate so medium values do not each need an overflow page.
CREATE TABLE IF NOT EXISTS blobs (hash BLOB PRIMARY KEY NOT NULL, refs INTEGER NOT NULL CHECK(refs > 0),
    bytes BLOB NOT NULL);
CREATE INDEX IF NOT EXISTS blobs_unheld ON blobs (hash) WHERE refs = 1152921504606846976;
"
    };
}
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub(super) use blobs;

pub(crate) const BLOBS: &str = blobs!();

pub(crate) const HEADER: [&str; 13] = [
    "id",
    "part",
    "owner",
    "issuer",
    "decl",
    "deriv",
    "integ",
    "exist",
    "link",
    "expiry",
    "version",
    "occurrence",
    "rest",
];

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub(crate) struct Schema {
    pub(crate) layout: u32,
    pub(crate) fields: BTreeMap<u32, Field>,
    pub(crate) indexes: BTreeMap<String, Access>,
    // A background rewrite builds a new indexed table before the catalog
    // switches readers. Generation zero uses the base relation name.
    #[cfg_attr(feature = "server", serde(default))]
    pub(crate) generation: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub(crate) struct Field {
    pub(crate) kind: Kind,
    pub(super) shape: FieldTypeShape,
    pub(crate) column: bool,
    pub(crate) reference: bool,
    pub(crate) path: Option<(u32, Vec<Member>)>,
    #[cfg_attr(
        feature = "server",
        serde(default, skip_serializing_if = "std::ops::Not::not")
    )]
    pub(crate) collaborative: bool,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub(crate) enum Member {
    Record(u32),
    Case(u32),
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub(crate) struct Access {
    pub(crate) keys: Vec<(Column, bool)>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub(crate) enum Column {
    Field(u32),
    Owner,
    Occurrence,
    Id,
}

pub(crate) fn table(key: RelationKey) -> String {
    let mut name = "r_".to_string();
    for byte in key.lineage.0 {
        write!(name, "{byte:02x}").expect("writing to a String");
    }
    write!(name, "_{:x}", key.relation.0).expect("writing to a String");
    name
}

pub(crate) fn index_name(index: Index) -> String {
    match index {
        Index::Declared(id) => format!("x{id}"),
        Index::Inverse(field) => format!("in{field}"),
        Index::Owner => "owner".into(),
    }
}

pub(crate) fn index_id(name: &str) -> Index {
    if let Some(field) = name.strip_prefix("in") {
        Index::Inverse(field.parse().expect("generated inverse name"))
    } else if let Some(id) = name.strip_prefix('x') {
        Index::Declared(id.parse().expect("generated declared name"))
    } else {
        Index::Owner
    }
}

impl Access {
    /// The key of a declared index. A search, text or vector index has none,
    /// because the store keeps these apart from the rows.
    pub(crate) fn declared(relation: &RelationDef, index: &IndexDef) -> Option<Self> {
        let occurrence = match relation.source {
            RelationSource::Occurrences { order, .. } => Some(order),
            _ => None,
        };
        let keys = match index {
            IndexDef::Ordered { keys } => keys
                .iter()
                .map(|key| order_column(key, occurrence))
                .collect(),
            IndexDef::Inverse { reference } => vec![(Column::Field(reference.0), false)],
            IndexDef::Owner => vec![(Column::Owner, false)],
            IndexDef::Search { .. } | IndexDef::Text { .. } | IndexDef::Vector { .. } => {
                return None;
            }
        };
        Some(Self { keys })
    }

    /// The fields in the key.
    fn fields(&self) -> impl Iterator<Item = u32> + '_ {
        self.keys.iter().filter_map(|(column, _)| match column {
            Column::Field(id) => Some(*id),
            _ => None,
        })
    }
}

impl Field {
    /// The type of a stored value, and whether a row can be without one. A
    /// field whose own type is optional is optional too (LANG-96). Both forms
    /// store the same values.
    fn held(&self) -> (&SemanticType, bool) {
        match &self.shape.ty {
            SemanticType::Optional(ty) => (ty, true),
            ty => (ty, self.shape.optional),
        }
    }

    pub(crate) fn requires_top_level_value(&self) -> bool {
        self.path.is_none() && !self.held().1
    }

    /// Whether each stored value of `earlier`, and its absence, is one of this
    /// field too. An optional field stores a value as a required one does.
    pub(crate) fn keeps_values(&self, earlier: &Self) -> bool {
        let ((ty, optional), (before, was_optional)) = (self.held(), earlier.held());
        ty == before && (optional || !was_optional) && self.collaborative == earlier.collaborative
    }

    pub(crate) fn accepts(&self, value: &Value) -> bool {
        self.shape.ty.accepts(value)
    }
}

impl Schema {
    pub(crate) fn can_hold_files(&self) -> bool {
        self.fields
            .values()
            .any(|field| field.shape.ty.can_hold_files())
    }

    /// The layout of the values that have no column.
    pub(crate) fn packed(&self) -> Layout {
        let fields = self.fields.iter().filter(|(_, field)| !field.column);
        Layout::new(
            self.layout,
            fields.map(|(&id, field)| (id, field.kind)).collect(),
        )
    }

    pub(crate) fn table(&self, key: RelationKey) -> String {
        let base = table(key);
        match self.generation {
            0 => base,
            id => format!("{base}_g{id}"),
        }
    }

    pub(crate) fn derive(
        plan: &ExecutablePlan,
    ) -> Result<BTreeMap<RelationId, Self>, &'static str> {
        let mut query_fields = BTreeMap::<TypeId, BTreeSet<FieldId>>::new();
        let mut functions = Vec::new();
        for query in plan.queries.values() {
            for node in &query.nodes {
                match &node.operator {
                    Operator::Filter { predicate, .. } => functions.push(*predicate),
                    Operator::Distinct { key, .. } | Operator::Group { key, .. } => {
                        functions.push(*key)
                    }
                    Operator::FirstRows { key, compare, .. } => {
                        functions.push(*key);
                        functions.extend(*compare);
                    }
                    Operator::Lookup { from, field } => {
                        query_fields
                            .entry(from.row_type)
                            .or_default()
                            .insert(*field);
                    }
                    Operator::Join {
                        left, right, on, ..
                    } => {
                        for key in on {
                            query_fields
                                .entry(left.row_type)
                                .or_default()
                                .insert(key.left);
                            query_fields
                                .entry(right.row_type)
                                .or_default()
                                .insert(key.right);
                        }
                    }
                    Operator::Window { from, spec } => {
                        query_fields.entry(from.row_type).or_default().extend(
                            spec.order.iter().filter_map(|key| match key.column {
                                OrderColumn::Field { field } => Some(field),
                                _ => None,
                            }),
                        );
                    }
                    _ => {}
                }
            }
        }

        for index in plan
            .relations
            .values()
            .flat_map(|relation| relation.indexes.values())
        {
            if let IndexDef::Search {
                key, filter, parts, ..
            } = index
            {
                functions.push(*key);
                functions.extend(*filter);
                functions.extend(parts);
            }
        }

        let mut function_fields = BTreeMap::<RelationId, BTreeSet<FieldId>>::new();
        let mut visited = BTreeSet::<FunctionId>::new();
        while let Some(id) = functions.pop() {
            if !visited.insert(id) {
                continue;
            }
            let function = plan
                .functions
                .get(id.0 as usize)
                .ok_or("A query names an unknown function")?;
            for field in &function.effects.reads.fields {
                function_fields
                    .entry(field.relation)
                    .or_default()
                    .insert(field.field);
            }
            functions.extend(&function.calls);
        }

        plan.relations
            .iter()
            .map(|(&id, relation)| {
                let mut indexes = BTreeMap::from([(
                    index_name(Index::Owner),
                    Access {
                        keys: vec![(Column::Owner, false)],
                    },
                )]);
                let mut columns = query_fields
                    .get(&relation.row_type)
                    .cloned()
                    .unwrap_or_default();
                if let Some(fields) = function_fields.get(&id) {
                    columns.extend(fields);
                }
                columns.extend(relation.owner_column);
                if let RelationSource::Occurrences { member, order } = relation.source {
                    columns.extend([member, order]);
                }
                if let RelationSource::Derived { ref key, .. } = relation.source {
                    columns.extend(key);
                }
                for (&id, index) in &relation.indexes {
                    let Some(access) = Access::declared(relation, index) else {
                        match index {
                            IndexDef::Text { fields, .. } => {
                                columns.extend(fields.iter().map(|field| field.column));
                            }
                            IndexDef::Vector { key, .. } => {
                                columns.insert(*key);
                            }
                            _ => {}
                        }
                        continue;
                    };
                    for field in access.fields().map(FieldId) {
                        if !relation.fields.contains_key(&field) {
                            return Err("An index names a field outside its relation");
                        }
                        columns.insert(field);
                    }
                    indexes.insert(index_name(Index::Declared(id.0)), access);
                }
                let mut fields = BTreeMap::new();
                for (&field, def) in &relation.fields {
                    let shape = FieldTypeShape::derive(plan, &def.ty)?;
                    let kind = shape.ty.kind();
                    let column = columns.contains(&field)
                        || def.storage != commonfabric_core_ir::plan::StorageClass::Packed;
                    let reference = kind == Kind::Ref;
                    if reference && column {
                        indexes.insert(
                            index_name(Index::Inverse(field.0)),
                            Access {
                                keys: vec![(Column::Field(field.0), false)],
                            },
                        );
                    }
                    let path = def.nested_path.as_ref().map(|path| {
                        let members = path
                            .members
                            .iter()
                            .map(|member| match *member {
                                NestedMember::RecordField { slot } => Member::Record(slot),
                                NestedMember::UnionCase { tag } => Member::Case(tag),
                            })
                            .collect::<Vec<_>>();
                        (path.root.0, members)
                    });
                    if path.as_ref().is_some_and(|(root, members)| {
                        members.is_empty()
                            || *root == field.0
                            || relation
                                .fields
                                .get(&FieldId(*root))
                                .is_none_or(|root| root.nested_path.is_some())
                    }) {
                        return Err("A nested field has an invalid root or path");
                    }
                    fields.insert(
                        field.0,
                        Field {
                            collaborative: def.storage
                                == commonfabric_core_ir::plan::StorageClass::CollaborativeText,
                            shape,
                            kind,
                            column,
                            reference,
                            path,
                        },
                    );
                }
                let mut paths = BTreeSet::new();
                if fields
                    .values()
                    .filter_map(|field| field.path.as_ref())
                    .any(|path| !paths.insert(path))
                {
                    return Err("Multiple field identifiers name the same nested path");
                }
                Ok((
                    id,
                    Self {
                        layout: 0,
                        generation: 0,
                        fields,
                        indexes,
                    },
                ))
            })
            .collect()
    }

    /// Whether the table can hold the row, apart from the values themselves.
    pub(crate) fn accepts_columns(&self, row: &crate::tables::Row) -> Result<(), &'static str> {
        if self.foreign_field(row).is_some() {
            return Err("Row contains a value or label outside its relation schema");
        }
        let mut indexes = self.indexes.keys().map(|name| index_id(name));
        if row.visibility.len() != self.indexes.len()
            || !indexes.all(|index| row.visibility.contains_key(&index))
        {
            return Err("A row must carry exactly one visibility class per index");
        }
        Ok(())
    }

    /// Validates the logical values and moves named paths into their own slots.
    /// `labels` are the row's field labels.
    pub(crate) fn normalize_values(
        &self,
        fields: &mut std::borrow::Cow<'_, PlanTable<u32, Value>>,
        labels: &PlanTable<u32, u32>,
    ) -> Result<(), &'static str> {
        let mut paths = self
            .fields
            .iter()
            .filter_map(|(&id, field)| {
                let (root, path) = field.path.as_ref()?;
                Some((id, *root, path.as_slice()))
            })
            .collect::<Vec<_>>();
        if paths.is_empty() {
            return self.validate_values(fields, labels);
        }

        // Restore parent slots first so newly selected children can be moved
        // out of an enclosing slot that was already hoisted by an older plan.
        paths.sort_by_key(|(_, _, path)| path.len());
        let fields = fields.to_mut();
        for &(id, root, path) in &paths {
            if fields.contains_key(&root)
                && let Some(value) = fields.remove(&id)
            {
                restore_nested(fields.get_mut(&root).expect("present root"), path, value)?;
            }
        }
        self.validate_values(fields, labels)?;
        for (id, root, path) in paths.into_iter().rev() {
            if let Some(value) = fields
                .get_mut(&root)
                .and_then(|root| remove_nested(root, path))
            {
                fields.insert(id, value);
            }
        }
        Ok(())
    }

    fn validate_values(
        &self,
        fields: &PlanTable<u32, Value>,
        labels: &PlanTable<u32, u32>,
    ) -> Result<(), &'static str> {
        self.invalid_value(fields, labels)
            .map_or(Ok(()), |(_, reason)| Err(reason))
    }

    /// The first field whose value the table refuses. A required field can have
    /// a label without a value. Its value then comes from somewhere else, as
    /// from a wish or from a field of another instance, or it is the value of
    /// one person or session (DATA-23).
    fn invalid_value(
        &self,
        fields: &PlanTable<u32, Value>,
        labels: &PlanTable<u32, u32>,
    ) -> Option<(u32, &'static str)> {
        self.fields.iter().find_map(|(&id, field)| {
            let value = fields.get(&id).or_else(|| {
                let (root, path) = field.path.as_ref()?;
                nested_value(fields.get(root)?, path)
            });
            if value.is_some_and(|value| !field.accepts(value)) {
                return Some((id, "Row value differs from its stored semantic type"));
            }
            (value.is_none() && field.requires_top_level_value() && !labels.contains_key(&id))
                .then_some((id, "Row is missing a required top-level field"))
        })
    }

    /// The field that keeps the table from holding the row, for a log line.
    pub(crate) fn unfit_field(&self, row: &crate::tables::Row) -> Option<u32> {
        self.foreign_field(row).or_else(|| {
            let invalid = self.invalid_value(&row.fields, &row.field_labels);
            invalid.map(|(id, _)| id)
        })
    }

    /// A field of the row whose value or label the table has no place for.
    fn foreign_field(&self, row: &crate::tables::Row) -> Option<u32> {
        let mut ids = row.fields.keys().chain(row.field_labels.keys());
        let mut references = row.reference_labels.keys();
        ids.find(|&id| !self.fields.contains_key(id))
            .or_else(|| {
                references.find(|&id| {
                    !self.fields.get(id).is_some_and(|field| field.reference)
                        || !row.fields.contains_key(id)
                })
            })
            .copied()
    }

    pub(crate) fn value_columns(&self) -> Vec<String> {
        HEADER
            .into_iter()
            .map(str::to_owned)
            .chain(self.fields.iter().flat_map(|(&id, field)| {
                [
                    field.column.then(|| format!("f_{id}")),
                    Some(format!("l_{id}")),
                    field.reference.then(|| format!("k_{id}")),
                ]
                .into_iter()
                .flatten()
            }))
            .chain(self.indexes.keys().map(|name| format!("v_{name}")))
            .collect()
    }

    pub(crate) fn create_table(&self, table: &str) -> String {
        let mut columns = vec![
            "id BLOB PRIMARY KEY CHECK(length(id) = 32)".to_owned(),
            "part INTEGER NOT NULL".into(),
            "owner BLOB NOT NULL CHECK(length(owner) = 32)".into(),
            "issuer BLOB CHECK(length(issuer) = 32)".into(),
            "decl INTEGER NOT NULL".into(),
            "deriv INTEGER NOT NULL".into(),
            "integ INTEGER NOT NULL".into(),
            "exist INTEGER NOT NULL".into(),
            "link INTEGER NOT NULL".into(),
            "expiry INTEGER".into(),
            "version INTEGER NOT NULL".into(),
            "occurrence BLOB".into(),
            "rest BLOB NOT NULL".into(),
        ];
        for (&id, field) in &self.fields {
            if field.column {
                columns.push(format!("f_{id} BLOB"));
            }
            columns.push(format!("l_{id} INTEGER"));
            if field.reference {
                columns.push(format!("k_{id} BLOB"));
            }
        }
        columns.extend(
            self.indexes
                .keys()
                .map(|name| format!("v_{name} INTEGER NOT NULL")),
        );
        format!(
            "CREATE TABLE {table} ({}) WITHOUT ROWID, STRICT",
            columns.join(", ")
        )
    }

    pub(crate) fn has_lookup(&self) -> bool {
        self.indexes.values().any(|i| {
            let [
                prefix @ ..,
                (Column::Occurrence, false),
                (Column::Id, false),
            ] = i.keys.as_slice()
            else {
                return false;
            };
            !prefix.is_empty()
                && prefix
                    .iter()
                    .all(|(c, d)| matches!(c, Column::Field(_)) && !d)
        })
    }

    /// Each projection class must be checked even when only one field of
    /// one row carries it. Keep field indexes sparse for inherited labels.
    pub(crate) fn projection_labels(
        &self,
        reads: impl Fn(u32) -> bool,
    ) -> impl Iterator<Item = (String, Option<String>)> {
        [
            ("exist".to_owned(), None),
            ("deriv".to_owned(), Some("deriv<>exist".to_owned())),
        ]
        .into_iter()
        .chain(self.fields.keys().filter(move |id| reads(**id)).map(|id| {
            (
                format!("l_{id}"),
                Some(format!("l_{id}<>exist AND l_{id}<>deriv")),
            )
        }))
    }

    /// Both new relations and upgraded ones probe deadlines inside one scope.
    pub(crate) fn scoped_expiry_index(table: &str) -> String {
        format!(
            "CREATE INDEX IF NOT EXISTS {table}_scoped_exp ON {table} (owner, part, expiry) WHERE expiry IS NOT NULL"
        )
    }

    pub(crate) fn create_indexes(&self, table: &str) -> Vec<String> {
        let mut indexes = vec![
            format!("CREATE INDEX {table}_exp ON {table} (expiry) WHERE expiry IS NOT NULL"),
            Self::scoped_expiry_index(table),
        ];
        // A handler can append on a miss without loading the prefix.
        if self.has_lookup() {
            indexes.push(format!(
                "CREATE INDEX {table}_positions ON {table} (owner, part, occurrence)"
            ));
        }
        for (name, access) in &self.indexes {
            for reversed in [false, true] {
                let order = self.order(access, reversed, 0);
                let index = physical_index(table, name, reversed);
                indexes.push(format!(
                    "CREATE INDEX {index} ON {table} (v_{name}, {order})"
                ));
            }
        }
        indexes
    }

    pub(crate) fn order(&self, access: &Access, reversed: bool, prefix: usize) -> String {
        self.order_terms(access, reversed, prefix, false)
    }

    /// The order for a query that excludes rows without a value for the first
    /// key after `prefix`. SQLite recognizes a fixed column in ORDER BY but not
    /// a fixed expression, so to name the test for a value here would make it
    /// read and sort every remaining row.
    pub(crate) fn order_present(&self, access: &Access, reversed: bool, prefix: usize) -> String {
        self.order_terms(access, reversed, prefix, true)
    }

    fn order_terms(
        &self,
        access: &Access,
        reversed: bool,
        prefix: usize,
        first_present: bool,
    ) -> String {
        let mut order = Vec::new();
        // SQLite can scan the index in suffix order once these terms are fixed.
        for (position, &(column, descending)) in access.keys[prefix..].iter().enumerate() {
            let (name, key, _) = self.column(column);
            let present = first_present && position == 0;
            if !present && matches!(column, Column::Field(_) | Column::Occurrence) {
                order.push(format!("({name} IS NULL) ASC"));
            }
            let direction = if descending ^ reversed { "DESC" } else { "ASC" };
            order.push(format!("{key} {direction}"));
        }
        if !access.keys.iter().any(|(column, _)| *column == Column::Id) {
            order.push("id ASC".into());
        }
        order.join(", ")
    }

    pub(crate) fn column(&self, column: Column) -> (String, String, Kind) {
        let (name, kind) = match column {
            Column::Field(id) => (format!("f_{id}"), self.fields[&id].kind),
            Column::Id => ("id".into(), Kind::Ref),
            Column::Occurrence => ("occurrence".into(), Kind::Bytes),
            Column::Owner => ("owner".into(), Kind::Ref),
        };
        let key = match column {
            Column::Field(_) => kind.order_expression(&name),
            _ => name.clone(),
        };
        (name, key, kind)
    }
}

pub(crate) fn physical_index(table: &str, name: &str, reverse: bool) -> String {
    format!("{table}_{name}{}", if reverse { "_rev" } else { "" })
}

fn order_column(key: &OrderKey, occurrence: Option<FieldId>) -> (Column, bool) {
    let column = match key.column {
        OrderColumn::Field { field } => Column::Field(field.0),
        OrderColumn::InputOrder => {
            occurrence.map_or(Column::Occurrence, |field| Column::Field(field.0))
        }
        OrderColumn::RowIdentity => Column::Id,
    };
    (column, key.direction == Direction::Descending)
}

fn remove_nested(value: &mut Value, path: &[Member]) -> Option<Value> {
    let (first, remaining) = path.split_first()?;
    match (first, value) {
        (&Member::Record(slot), Value::Record(fields)) => {
            if remaining.is_empty() {
                fields.remove(&slot)
            } else {
                remove_nested(fields.get_mut(&slot)?, remaining)
            }
        }
        (&Member::Case(wanted), Value::Union(tag, payload)) if wanted == *tag => {
            if remaining.is_empty() {
                payload.take().map(|value| *value)
            } else {
                remove_nested(payload.as_deref_mut()?, remaining)
            }
        }
        _ => None,
    }
}

fn nested_value<'a>(root: &'a Value, path: &[Member]) -> Option<&'a Value> {
    let Some((first, remaining)) = path.split_first() else {
        return Some(root);
    };
    let child = match (first, root) {
        (Member::Record(slot), Value::Record(fields)) => fields.get(slot),
        (Member::Case(wanted), Value::Union(tag, payload)) if wanted == tag => payload.as_deref(),
        _ => None,
    }?;
    nested_value(child, remaining)
}

fn restore_nested(root: &mut Value, path: &[Member], value: Value) -> Result<(), &'static str> {
    let (first, remaining) = path.split_first().ok_or("Empty nested field path")?;
    match (first, root) {
        (Member::Record(slot), Value::Record(fields)) if remaining.is_empty() => {
            match fields.entry(*slot) {
                std::collections::btree_map::Entry::Vacant(field) => {
                    field.insert(value);
                    return Ok(());
                }
                std::collections::btree_map::Entry::Occupied(field) if *field.get() == value => {
                    return Ok(());
                }
                _ => {}
            }
        }
        (Member::Record(slot), Value::Record(fields)) => {
            if let Some(child) = fields.get_mut(slot) {
                return restore_nested(child, remaining, value);
            }
        }
        (Member::Case(wanted), Value::Union(tag, payload)) if wanted == tag => {
            if remaining.is_empty() {
                match payload {
                    None => {
                        *payload = Some(Box::new(value));
                        return Ok(());
                    }
                    Some(current) if **current == value => return Ok(()),
                    _ => {}
                }
            } else if let Some(child) = payload {
                return restore_nested(child, remaining, value);
            }
        }
        _ => {}
    }
    Err("Nested field does not match its root value")
}
