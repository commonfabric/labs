//! The items of an exported list, in each form in which a pattern delivers it.
//!
//! The form depends on the pattern's plan. The list can be one row whose only
//! column holds an array, or a row per item. A row then holds the item in its
//! only column, or each field of the item in a column of its own. An only
//! column that holds the array or the item has the name of the list.

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::UnavailableReason;
use commonfabric_core_protocol::describe::{ExportKind, Field, Type};

use crate::{
    Address, Client, ClientError, ClientResult, FollowHandle, Id, Read, TypedDelivery, TypedEdit,
    TypedValue,
};

/// The items of a list. An entry is `None` where the value is absent.
pub type Items = Vec<Option<TypedValue>>;

/// A column has a value, no value, or the reason why it cannot have one.
type Column = Result<Option<TypedValue>, UnavailableReason>;

#[derive(Default)]
struct Row {
    placed: bool,
    columns: Option<BTreeMap<u32, Column>>,
}

/// The rows of one list, kept from its deliveries.
#[derive(Default)]
struct Rows {
    order: Vec<Id>,
    rows: BTreeMap<Id, Row>,
}

impl Rows {
    fn apply(&mut self, delivery: TypedDelivery) -> ClientResult<()> {
        if !delivery.delta {
            *self = Self::default();
        }
        let mut windows = delivery.changes.into_values();
        let edits = windows.next().unwrap_or_default();
        if windows.next().is_some() {
            return Err(malformed("Expected a single row projection"));
        }
        for edit in edits {
            match edit {
                TypedEdit::Remove(id) => {
                    if self.rows.remove(&id).is_some_and(|row| row.placed) {
                        self.order.retain(|row| *row != id);
                    }
                }
                TypedEdit::Place { id, at } => {
                    let row = self.rows.entry(id).or_default();
                    if std::mem::replace(&mut row.placed, true) {
                        self.order.retain(|row| *row != id);
                    }
                    let at = at as usize;
                    if at > self.order.len() {
                        return Err(malformed("Row placed past the end of its list"));
                    }
                    self.order.insert(at, id);
                }
                TypedEdit::Update(row) if row.support.is_none() => {
                    let columns = &mut self.rows.entry(row.id).or_default().columns;
                    let columns = columns.get_or_insert_default();
                    for id in row.removed {
                        columns.remove(&id);
                    }
                    for field in row.fields {
                        columns.insert(field.field_id, field.reason.map_or(Ok(field.value), Err));
                    }
                }
                TypedEdit::Update(_) => return Err(malformed("Unexpected support row")),
                TypedEdit::Existence(_) => {}
            }
        }
        if self.order.len() != self.rows.len() {
            return Err(malformed("Row without a place"));
        }
        Ok(())
    }

    /// Returns the items of the list `name` in order. `schema` describes the
    /// columns of a row.
    fn items(&self, name: &str, schema: &[Field]) -> ClientResult<Items> {
        let mut rows = Vec::with_capacity(self.order.len());
        for id in &self.order {
            let Some(columns) = &self.rows[id].columns else {
                return Err(malformed("Row without columns"));
            };
            if let Some(reason) = columns.values().find_map(|c| c.as_ref().err()) {
                return Err(ClientError::Unavailable(*reason));
            }
            rows.push(|id: u32| columns.get(&id)?.as_ref().ok()?.clone());
        }
        if let [column] = schema
            && column.name == name
        {
            let mut values = rows.iter().map(|value| value(column.id));
            let ty = match &column.ty {
                Type::Optional(ty) => ty,
                ty => ty,
            };
            if !matches!(ty, Type::Array(_)) {
                return Ok(values.collect());
            }
            return match (values.next(), values.next()) {
                (Some(Some(TypedValue::Array(items))), None) => Ok(items),
                _ => Err(malformed("Expected one row with an array")),
            };
        }
        // An array numbers the fields of its records in the order of their names.
        let mut names: Vec<_> = schema.iter().map(|f| (f.name.as_str(), f.id)).collect();
        names.sort_unstable();
        let record = |value: &dyn Fn(u32) -> Option<TypedValue>| {
            let fields = names.iter().zip(0..);
            let fields = fields.filter_map(|((_, id), n)| Some((n, value(*id)?)));
            TypedValue::Record(fields.collect())
        };
        Ok(rows.iter().map(|value| Some(record(value))).collect())
    }
}

fn malformed(message: &str) -> ClientError {
    ClientError::Protocol(message.into())
}

/// A subscription to an exported list. Dropping it ends the subscription.
pub struct ListHandle {
    stream: FollowHandle,
    rows: Rows,
    window: usize,
}

impl ListHandle {
    /// Waits for the list or for its next change, and returns every item. One
    /// column without a value makes the whole list [`ClientError::Unavailable`].
    /// A later call can then still return the items.
    pub async fn next(&mut self) -> ClientResult<Items> {
        self.rows.apply(self.stream.next().await?)?;
        if self.rows.order.len() >= self.window {
            return Err(ClientError::Usage(
                "The list is longer than one window. Read it in parts.".into(),
            ));
        }
        let export = self.stream.export();
        let export = export.filter(|e| e.kind != ExportKind::Query);
        let Some((name, Type::Record(schema))) =
            export.and_then(|e| Some((e.name.as_str(), e.rows.as_ref()?)))
        else {
            return Err(malformed("Expected an exported list"));
        };
        self.rows.items(name, schema)
    }
}

impl Client {
    /// Reads every item of an exported list in its order. A record has its
    /// fields numbered in the order of their names, whichever form the list
    /// has. The rows of two kinds of lists cannot be told from another form, so
    /// they are not supported: lists of arrays, and lists of items with a
    /// single field that has the name of the list.
    pub async fn read_list(&self, address: &Address) -> ClientResult<Items> {
        self.open_list(address, true).await?.next().await
    }

    /// Follows an exported list. Each `next` returns all its items.
    pub async fn follow_list(&self, address: &Address) -> ClientResult<ListHandle> {
        self.open_list(address, false).await
    }

    async fn open_list(&self, address: &Address, once: bool) -> ClientResult<ListHandle> {
        let window = self.limits.window;
        let options = Read {
            count: Some(window),
            ..Read::default()
        };
        Ok(ListHandle {
            stream: (self.open_view(address, options, once).await)
                .map_err(ClientError::classify)?,
            rows: Rows::default(),
            window: window as usize,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TypedField, TypedRow};

    fn field(id: u32, name: &str, ty: Type) -> Field {
        Field {
            id,
            name: name.into(),
            optional: false,
            label: String::new(),
            ty,
        }
    }

    fn scalar(name: &str) -> Type {
        Type::Scalar(name.into())
    }

    fn text(value: &str) -> TypedValue {
        TypedValue::Text(value.into())
    }

    fn update(id: u8, fields: &[(u32, TypedValue)]) -> TypedEdit {
        let field = |(field_id, value): &(u32, TypedValue)| TypedField {
            field_id: *field_id,
            field_name: None,
            value: Some(value.clone()),
            labels: vec![],
            wrapped: false,
            reason: None,
            references: BTreeMap::new(),
        };
        TypedEdit::Update(TypedRow {
            id: [id; 32],
            row_label: None,
            support: None,
            fields: fields.iter().map(field).collect(),
            removed: vec![],
        })
    }

    fn place(id: u8, at: u32) -> TypedEdit {
        TypedEdit::Place { id: [id; 32], at }
    }

    fn delivery(delta: bool, edits: Vec<TypedEdit>) -> TypedDelivery {
        TypedDelivery {
            delta,
            position: 1,
            user_position: None,
            generation: None,
            changes: [((7, 0), edits)].into(),
        }
    }

    fn record(at: f64, title: &str) -> TypedValue {
        TypedValue::Record([(0, TypedValue::Number(at)), (1, text(title))].into())
    }

    #[test]
    fn a_list_has_the_same_items_in_each_form() {
        let expected = vec![Some(record(1., "one")), Some(record(2., "two"))];
        let element = Type::Record(vec![
            field(0, "at", scalar("number")),
            field(1, "title", scalar("string")),
        ]);
        let one_array = [field(9, "list", Type::Array(Box::new(element.clone())))];
        let array = TypedValue::Array(expected.clone());
        let row_with_item = [field(9, "list", element)];
        // A stored field has an ID that does not follow the order of the names.
        let row_with_columns = [
            field(40, "title", scalar("string")),
            field(50, "at", scalar("number")),
        ];
        let columns = |at, title| [(40, text(title)), (50, TypedValue::Number(at))];
        for (schema, edits) in [
            (&one_array[..], vec![place(1, 0), update(1, &[(9, array)])]),
            (
                &row_with_item[..],
                vec![
                    update(2, &[(9, record(2., "two"))]),
                    place(1, 0),
                    place(2, 1),
                    update(1, &[(9, record(1., "one"))]),
                ],
            ),
            (
                &row_with_columns[..],
                vec![
                    place(1, 0),
                    update(1, &columns(1., "one")),
                    place(2, 1),
                    update(2, &columns(2., "two")),
                ],
            ),
        ] {
            let mut rows = Rows::default();
            rows.apply(delivery(false, edits)).unwrap();
            assert_eq!(rows.items("list", schema).unwrap(), expected);
        }
    }

    #[test]
    fn an_item_with_a_single_field_stays_a_record() {
        let tags = TypedValue::Array(vec![Some(text("one"))]);
        for (ty, value) in [
            (scalar("string"), text("one")),
            (Type::Array(Box::new(scalar("string"))), tags),
        ] {
            let mut rows = Rows::default();
            let edits = vec![place(1, 0), update(1, &[(40, value.clone())])];
            rows.apply(delivery(false, edits)).unwrap();
            let items = rows.items("list", &[field(40, "tags", ty)]).unwrap();
            assert_eq!(items, [Some(TypedValue::Record([(0, value)].into()))]);
        }
    }

    #[test]
    fn a_change_moves_updates_and_removes_items() {
        let schema = [
            field(1, "at", scalar("number")),
            field(2, "title", scalar("string")),
        ];
        let columns = |at, title| [(1, TypedValue::Number(at)), (2, text(title))];
        let mut rows = Rows::default();
        let mut next = |delta, edits| {
            rows.apply(delivery(delta, edits)).unwrap();
            rows.items("list", &schema).unwrap()
        };
        let one = |title| Some(record(1., title));
        let (two, three) = (Some(record(2., "two")), Some(record(3., "three")));
        let first = vec![
            place(1, 0),
            update(1, &columns(1., "one")),
            place(2, 1),
            update(2, &columns(2., "two")),
        ];
        assert_eq!(next(false, first), [one("one"), two.clone()]);
        // A delta carries only the changed column.
        let change = vec![place(2, 0), update(1, &[(2, text("uno"))])];
        assert_eq!(next(true, change), [two.clone(), one("uno")]);
        let insert = vec![place(3, 1), update(3, &columns(3., "three"))];
        assert_eq!(next(true, insert), [two, three.clone(), one("uno")]);
        let remove = vec![TypedEdit::Remove([2; 32]), TypedEdit::Remove([1; 32])];
        assert_eq!(next(true, remove), [three.clone()]);
        // A fresh baseline replaces what came before it.
        let fresh = vec![place(3, 0), update(3, &columns(3., "three"))];
        assert_eq!(next(false, fresh), [three]);
        assert_eq!(next(false, vec![]), []);
    }

    #[test]
    fn a_list_of_arrays_or_an_incomplete_row_is_an_error() {
        let schema = [field(9, "list", Type::Array(Box::new(scalar("number"))))];
        let array = || TypedValue::Array(vec![]);
        for edits in [
            vec![],
            vec![
                place(1, 0),
                update(1, &[(9, array())]),
                place(2, 1),
                update(2, &[(9, array())]),
            ],
            vec![place(1, 0), update(1, &[(9, text("one"))])],
            vec![place(1, 0)],
        ] {
            let mut rows = Rows::default();
            rows.apply(delivery(false, edits)).unwrap();
            assert!(matches!(
                rows.items("list", &schema),
                Err(ClientError::Protocol(_))
            ));
        }
        for edits in [vec![place(1, 1)], vec![update(1, &[(9, array())])]] {
            assert!(Rows::default().apply(delivery(false, edits)).is_err());
        }
    }

    #[test]
    fn a_column_without_a_value_makes_the_list_unavailable_until_it_has_one() {
        let withheld = |edit: TypedEdit| {
            let TypedEdit::Update(mut row) = edit else {
                panic!()
            };
            row.fields[0].value = None;
            row.fields[0].reason = Some(UnavailableReason::Pending);
            TypedEdit::Update(row)
        };
        let array = Type::Array(Box::new(scalar("string")));
        let items = TypedValue::Array(vec![Some(text("one"))]);
        for (name, ty, value) in [
            ("list", array, items),
            ("list", scalar("string"), text("one")),
            ("title", scalar("string"), text("one")),
        ] {
            let schema = [field(9, name, ty)];
            let update = || update(1, &[(9, value.clone())]);
            let mut rows = Rows::default();
            rows.apply(delivery(false, vec![place(1, 0), withheld(update())]))
                .unwrap();
            let refused = rows.items("list", &schema);
            let Err(error @ ClientError::Unavailable(UnavailableReason::Pending)) = refused else {
                panic!("{refused:?}")
            };
            assert_eq!(error.to_string(), "List unavailable: pending");
            rows.apply(delivery(true, vec![update()])).unwrap();
            assert_eq!(rows.items("list", &schema).unwrap().len(), 1);
        }
    }
}
