//! Lowers the rows that a handler writes out for a collection of an instance
//! it creates (DATA-32). The argument is a record whose only key is the
//! collection's relation. Each row in it names its columns by the permanent
//! IDs of the new instance's plan, so no executor needs that plan's source.
use super::composition::Pattern;
use super::*;
use crate::ast_lib::AstKind;

/// Where the columns of a row under construction are declared.
#[derive(Clone, Copy)]
pub(super) enum Columns {
    /// A collection of the pattern being lowered.
    Stored(RelationId),
    /// The first rows of another pattern's collection, by their record type.
    First(TypeId),
}

pub(super) struct FirstRows {
    relation: RelationId,
    /// The permanent ID, the type and the default of each column. A default is
    /// a literal, because a loop that is lowered again drops its constants.
    pub columns: Map<String, (u32, FieldType, Option<Literal>)>,
}

/// Whether a value of this type can hold a reference to a stored row. The
/// creating pattern may have no collection of that row type, and the lowered
/// type of the column then no longer shows the reference. A column cannot be a
/// `Map` or a `Set`.
fn names_row(ty: &Ty) -> bool {
    match ty {
        Ty::Row(..) | Ty::Ref(_) => true,
        Ty::Record(fields) => fields.values().any(|field| names_row(&field.ty)),
        Ty::Array(ty, _) | Ty::Optional(ty) | Ty::Nullable(ty) => names_row(ty),
        Ty::Tuple(items) | Ty::Union(items) | Ty::AnyOf(items) => items.iter().any(names_row),
        _ => false,
    }
}

/// Lists the collections that each pattern takes as inputs.
pub(super) fn collections(patterns: &Map<String, Pattern>) -> Map<String, Vec<schema::Row>> {
    patterns
        .iter()
        .map(|(root, pattern)| {
            let rows = pattern
                .rows
                .iter()
                .filter(|row| row.collection.is_some() && row.input.is_some());
            (root.clone(), rows.cloned().collect())
        })
        .collect()
}

impl<'a> Lower<'a, '_> {
    /// Says why the input `name` of `target`, which has the type `ty`, cannot
    /// take the rows of the list `source`. Returns `None` if it can, and for an
    /// input that holds no list of rows.
    pub(super) fn separate_rows(
        &self,
        target: &str,
        name: &str,
        ty: &Ty,
        source: &str,
    ) -> Option<String> {
        let input = self.list_input(target, name);
        if input.is_none() && !matches!(ty, Ty::Optional(_) | Ty::Nullable(_)) {
            return None;
        }
        let pattern = target.rsplit('#').next().unwrap_or(target);
        let problem = format!(
            "the input `{name}` of `{pattern}` cannot take the rows of `{source}`, because"
        );
        if self.is_wished(source) {
            return Some(format!(
                "{problem} `{source}` is a wish. Show its rows in this pattern"
            ));
        }
        let list = &self.state[source];
        let relations = &self.lock.relations.active;
        let stored = |row: &schema::Row| relations.get(&row.path) == Some(&list.relation.0);
        let interface = |row: &schema::Row| {
            let (file, symbol) = row.key.as_ref()?;
            match self.graph.sources[file.as_str()].decls.get(symbol)? {
                AstKind::TSInterfaceDeclaration(i) => Some((i.id.name, file.clone())),
                _ => None,
            }
        };
        let reason = match input {
            Some(input) if stored(input) => return None,
            Some(_) if list.field.is_some() => format!("`{source}` can be absent or `null`"),
            // An input without a default has the row of the pattern that owns
            // the list, with the owner's default.
            Some(input)
                if input.path == format!("{target}.{name}")
                    && input.collection.as_ref().is_some_and(|f| f.default) =>
            {
                "it has a default".into()
            }
            Some(input) => {
                let mut rows = self.collections.values().flatten();
                let owner = rows.find(|row| stored(row));
                match (interface(input), owner.and_then(interface)) {
                    (Some((own, file)), Some((other, from))) => {
                        let [own, other] = if own == other {
                            [format!("`{own}` of {file}"), format!("`{other}` of {from}")]
                        } else {
                            [format!("`{own}`"), format!("`{other}`")]
                        };
                        format!("its rows are {own} and the rows of `{source}` are {other}")
                    }
                    _ => "the rows of the two lists do not have the same `interface`".into(),
                }
            }
            None => "it can be absent or `null`".into(),
        };
        Some(format!(
            "{problem} {reason}. To share the list, declare both as lists of the same `interface`, without `?` or `null`, and give the input no default"
        ))
    }

    /// The list of rows that a pattern takes as the input `name`.
    fn list_input(&self, target: &str, name: &str) -> Option<&schema::Row> {
        let mut rows = self.collections[target].iter();
        rows.find(|row| row.input.as_deref() == Some(name))
    }

    fn is_wished(&self, source: &str) -> bool {
        let input = self.plan.inputs.get(&self.state[source].input);
        input.is_some_and(|input| input.wish.is_some())
    }

    /// Passes a collection of the creating pattern by reference (LANG-59).
    /// Both plans then name one relation, so the new instance's input has to
    /// declare the same row type and no default. Only an `interface` gives a
    /// list the same identity in two patterns. The creating pattern's own list
    /// can have a default, because the handler takes a reference to it.
    pub(super) fn lent_collection(
        &mut self,
        f: &mut Frame,
        target: &str,
        name: &str,
        ty: &Ty,
        source: &str,
        span: Span,
    ) -> Result<Value> {
        let problem = if let Some(problem) = self.separate_rows(target, name, ty, source) {
            problem
        } else if let Some(value) = f.slots.get(source) {
            return Ok(value.clone());
        } else {
            format!("a handler cannot pass `{source}` by reference here")
        };
        let copy = if self.is_wished(source) || self.list_input(target, name).is_none() {
            String::new()
        } else {
            format!(
                " To copy the rows, write `{source}.map((row) => ({{ ... }}))` with the fields to copy."
            )
        };
        Err(self.plan_error(&f.file, span, format!("{problem}.{copy}")))
    }

    /// A pattern reference can create an instance of a plan that its caller
    /// has never seen, so no call through it can name that plan's columns.
    /// The inputs include those that `bind` has already supplied.
    pub(super) fn portable_inputs(
        &self,
        f: &Frame,
        target: &str,
        inputs: &Ty,
        span: Span,
    ) -> Result<()> {
        let list = self.collections[target]
            .iter()
            .filter_map(|row| row.input.as_deref())
            .find(|name| {
                inputs
                    .fields()
                    .is_some_and(|fields| fields.contains_key(*name))
            });
        let Some(name) = list else {
            return Ok(());
        };
        Err(self.plan_error(
            &f.file,
            span,
            format!("a pattern reference cannot hold a list input, neither written out nor shared. Leave `{name}` out of its inputs, and add rows through a verb of the new instance."),
        ))
    }

    /// Lowers a list that a creating handler writes out for the input `name`
    /// of `target`. Returns `None` for an input that is not a stored list.
    pub(super) fn first_rows(
        &mut self,
        f: &mut Frame,
        target: &str,
        name: &str,
        list: &'a Expression<'a>,
    ) -> Result<Option<Value>> {
        let collections = self.collections.clone();
        let Some(row) = collections[target]
            .iter()
            .find(|row| row.input.as_deref() == Some(name))
        else {
            return Ok(None);
        };
        let span = list.span();
        let ty = self
            .first_row_type(row)
            .map_err(|error| self.locate(&f.file, span, error))?
            .map_err(|reason| {
                self.plan_error(
                    &f.file,
                    span,
                    format!(
                        "`{name}` cannot be given its first rows here, because {reason}. Leave `{name}` out, and add the rows through a verb of the new instance."
                    ),
                )
            })?;
        let relation = self.first_rows[&ty].relation;
        let array = self.ty(TypeDef::Array { element: ty });
        let rows = if matches!(list.get_inner_expression(), Expression::ArrayExpression(_)) {
            self.expected(f, list, array)?
        } else {
            let item = match self
                .graph
                .checked(&f.file, list.get_inner_expression().span())?
            {
                Ty::Optional(list) => list.item(),
                list => list.item(),
            };
            let mut source = self.expr(f, list)?;
            if let TypeDef::Optional { value } = self.plan.types[source.ty.0 as usize] {
                let empty = self.constant(value, Literal::Array { elements: vec![] });
                source = self.present_or(f, source, Some(empty))?;
            }
            self.map_values(f, source, ty, |this, inner, value| {
                this.copied_row(inner, value, ty, item.as_ref(), span)
            })?
        };
        let argument = self.ty(TypeDef::Record {
            fields: [(relation.0, field_type(array))].into(),
        });
        let fields = vec![RecordEntry {
            field: relation.0,
            value: rows.id,
        }];
        Ok(Some(f.push(
            argument,
            Operation::RecordNew { fields },
            rows.trace,
        )))
    }

    /// Returns the record type of the collection's rows, or why a creating
    /// handler cannot write them.
    fn first_row_type(&mut self, row: &schema::Row) -> Result<std::result::Result<TypeId, String>> {
        let relation = RelationId(self.lock.relations.active[&row.path]);
        if let Some((&ty, _)) = self
            .first_rows
            .iter()
            .find(|(_, rows)| rows.relation == relation)
        {
            return Ok(Ok(ty));
        }
        let plain = |field: &Field, also: &str| {
            field
                .attributes
                .iter()
                .all(|(name, _)| name == "Default" || name == also)
        };
        if row.scope != Scope::PerSpace {
            return Ok(Err("each person has their own rows in it".into()));
        }
        if !row
            .collection
            .as_ref()
            .is_some_and(|f| plain(f, "PerSpace"))
        {
            return Ok(Err("it declares a policy or a source of its own".into()));
        }
        let mut columns = Map::new();
        for (name, field) in &row.fields {
            if field.default && field.ty == Ty::Principal {
                return Ok(Err("its rows are statements".into()));
            }
            if !plain(field, "") {
                return Ok(Err(format!("`{name}` declares a policy or a scope")));
            }
            let (ty, optional) = match &field.ty {
                Ty::Optional(ty) => (ty.as_ref(), true),
                ty => (ty, false),
            };
            let data = if matches!(ty, Ty::Text) || names_row(ty) {
                None
            } else {
                let ty = self.scalar(ty)?;
                self.plan.is_data(ty).then_some(ty)
            };
            let Some(ty) = data else {
                return Ok(Err(format!(
                    "`{name}` holds a reference, a file or collaborative text"
                )));
            };
            let default = schema::attribute(field, "Default")
                .map(|value| self.default_value(ty, value))
                .transpose()?;
            let id = self.lock.fields[&relation.0].active[name];
            columns.insert(
                name.clone(),
                (
                    id,
                    FieldType {
                        optional,
                        ..field_type(ty)
                    },
                    default,
                ),
            );
        }
        // Two lists can have equal columns under different names, so each
        // list has a type of its own.
        let ty = TypeId(self.plan.types.len() as u32);
        self.plan.types.push(TypeDef::Record {
            fields: columns
                .values()
                .map(|(id, field, _)| (*id, field.clone()))
                .collect(),
        });
        self.first_rows.insert(ty, FirstRows { relation, columns });
        Ok(Ok(ty))
    }

    /// Lowers one written-out row.
    pub(super) fn first_row(
        &mut self,
        f: &mut Frame,
        row: &'a Expression<'a>,
        ty: TypeId,
    ) -> Result<Value> {
        let created = self.creation_fields(f, Columns::First(ty), row)?;
        self.complete_row(f, ty, created)
    }

    /// Copies one row out of a list that already exists.
    pub(super) fn copied_row(
        &mut self,
        f: &mut Frame,
        value: Value,
        ty: TypeId,
        checked: Option<&Ty>,
        span: Span,
    ) -> Result<Value> {
        let permitted = checked
            .and_then(Ty::fields)
            .filter(|_| self.names.contains_key(&value.ty))
            .ok_or_else(|| {
                self.plan_error(
                    &f.file,
                    span,
                    "write the new rows out, as in `list.map((row) => ({ title: row.title }))`",
                )
            })?
            .clone();
        let created = self.copied_fields(f, Columns::First(ty), Some(value), &permitted, span)?;
        self.complete_row(f, ty, created)
    }

    /// Fills the omitted columns from their defaults.
    fn complete_row(
        &mut self,
        f: &mut Frame,
        ty: TypeId,
        (mut fields, trace): (Vec<RecordEntry>, Trace),
    ) -> Result<Value> {
        let omitted: Vec<_> = self.first_rows[&ty]
            .columns
            .values()
            .filter(|(id, field, _)| {
                !field.optional && !fields.iter().any(|entry| entry.field == *id)
            })
            .cloned()
            .collect();
        for (field, column, default) in omitted {
            let default = default.ok_or_else(|| f.fail("provide every required row field"))?;
            let constant = self.constant(column.ty, default);
            let value = f.push(column.ty, Operation::Constant { constant }, Trace::new());
            fields.push(RecordEntry {
                field,
                value: value.id,
            });
        }
        Ok(f.push(ty, Operation::RecordNew { fields }, trace))
    }
}
