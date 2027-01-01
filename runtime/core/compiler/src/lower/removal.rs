//! Finds uses of a row after the handler removed it.
//!
//! The check follows the names a handler gives to a row. Two names that the
//! compiler cannot relate are left to the executor, which refuses the event.

use super::function::{Binding, Frame};
use super::*;

/// A source expression that always holds the same row until it is assigned.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum RowPlace {
    Value(ValueId),
    Local(LocalId),
    Event(String, Vec<String>),
}

/// A removal and the relation of the row. The place is absent when no name
/// in scope is known to hold the row.
#[derive(Clone, PartialEq, Eq)]
struct Removal {
    place: Option<RowPlace>,
    relation: RelationId,
    line: usize,
}

/// The removals and the field uses on the paths that reach a point of a handler.
#[derive(Clone, Default)]
pub(super) struct RowUses {
    removals: Vec<Removal>,
    /// Removals on the paths that have left an enclosing block, with the length
    /// of the path of that block. The function has the length zero.
    left: Vec<(usize, Removal)>,
    uses: Map<RowPlace, Span>,
    /// The rows a helper received, and the line that called it.
    pub(super) arguments: Vec<Option<RowPlace>>,
    pub(super) line: usize,
    pub(super) call: Span,
}

impl RowUses {
    pub(super) fn work(&self) -> usize {
        size_of::<Removal>() * self.removals.len()
            + size_of::<(usize, Removal)>() * self.left.len()
            + size_of::<RowPlace>() * self.uses.len()
    }

    /// Adds what a nested block did. `len` counts the slots of this block,
    /// which cannot name a value of the nested one. `path` is the length of the
    /// nested block's path, and `end` is that of the block its exit leaves. This
    /// block continues after a path that left the nested block and no other.
    pub(super) fn merge(&mut self, inner: &Self, len: usize, path: usize, end: usize) {
        let visible =
            |place: &RowPlace| !matches!(place, RowPlace::Value(id) if id.0 as usize >= len);
        let ended = inner.removals.iter().map(|removal| (end, removal));
        let left = inner.left.iter().map(|(end, removal)| (*end, removal));
        for (end, removal) in ended.chain(left) {
            let mut removal = removal.clone();
            removal.place = removal.place.filter(visible);
            if end == path {
                if !self.removals.contains(&removal) {
                    self.removals.push(removal);
                }
            } else if !self.left.contains(&(end, removal.clone())) {
                self.left.push((end, removal));
            }
        }
        for (place, &at) in &inner.uses {
            if visible(place) {
                self.uses.entry(place.clone()).or_insert(at);
            }
        }
    }

    /// Forgets a variable that now holds another value.
    pub(super) fn assign(&mut self, local: LocalId) {
        let place = RowPlace::Local(local);
        let left = self.left.iter_mut().map(|(_, removal)| removal);
        for removal in self.removals.iter_mut().chain(left) {
            if removal.place.as_ref() == Some(&place) {
                removal.place = None;
            }
        }
        self.uses.remove(&place);
    }

    /// Starts one step of a loop with the removals that came before it.
    pub(super) fn step(&self) -> Self {
        Self {
            uses: Map::new(),
            ..self.clone()
        }
    }

    /// Starts a helper. Each link pairs a place of the caller with the
    /// helper's own place for the same row.
    pub(super) fn enter(&mut self, caller: &Self, links: &[(RowPlace, RowPlace)]) {
        self.removals = caller
            .removals
            .iter()
            .filter_map(|removal| {
                let (_, own) = links
                    .iter()
                    .find(|(place, _)| Some(place) == removal.place.as_ref())?;
                Some(Removal {
                    place: Some(own.clone()),
                    ..removal.clone()
                })
            })
            .collect();
    }

    /// Adds a helper's removals and uses to its caller at the line of the call.
    pub(super) fn leave(&mut self, helper: &Self, links: &[(RowPlace, RowPlace)], span: Span) {
        let outer = |own: &RowPlace| {
            links
                .iter()
                .find(|(_, place)| place == own)
                .map(|(place, _)| place.clone())
        };
        let left = helper.left.iter().map(|(_, removal)| removal);
        for removal in helper.removals.iter().chain(left) {
            let removal = Removal {
                place: removal.place.as_ref().and_then(outer),
                relation: removal.relation,
                line: helper.line,
            };
            if !self
                .removals
                .iter()
                .any(|known| removal.place.is_some() && known.place == removal.place)
            {
                self.removals.push(removal);
            }
        }
        for place in helper.uses.keys().filter_map(outer) {
            self.uses.entry(place).or_insert(span);
        }
    }
}

impl Lower<'_, '_> {
    pub(super) fn is_row(&self, value: &Value) -> bool {
        self.row_relation(value.ty).is_some()
    }

    /// Says why two values of these types cannot be compared or added.
    pub(super) fn unlike(&self, a: TypeId, b: TypeId) -> &'static str {
        let row = |ty: TypeId| self.row_relation(ty).is_some();
        let record = |ty: TypeId| {
            let ty = match self.plan.types[ty.0 as usize] {
                TypeDef::Optional { value } => value,
                _ => ty,
            };
            matches!(self.plan.types[ty.0 as usize], TypeDef::Record { .. })
        };
        match (row(a), row(b)) {
            (true, true) => function::NEVER_ONE_ROW,
            (true, false) if record(b) => function::NEVER_ONE_ROW,
            (false, true) if record(a) => function::NEVER_ONE_ROW,
            (false, false) if record(a) && record(b) => function::TWO_RECORDS,
            _ => "mixed numeric operands",
        }
    }

    /// Finds the relation of a row, or of a row that can be absent.
    pub(super) fn row_relation(&self, ty: TypeId) -> Option<RelationId> {
        let ty = match self.plan.types[ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => ty,
        };
        self.relation(ty).ok()
    }

    /// Whether a value of the type can be a row whose list the type does not name. The
    /// state can have several lists of the type, or the type is written at the list.
    pub(super) fn unlinked_row(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Optional(inner) | Ty::Nullable(inner) => self.unlinked_row(inner),
            Ty::Row(key, _) => !self.row_types.contains_key(key),
            Ty::Record(_) => true,
            _ => false,
        }
    }

    /// The reference to a row in a type that can also be absent or `null`.
    pub(super) fn row_reference(&self, ty: TypeId) -> Option<TypeId> {
        match self.plan.types[ty.0 as usize] {
            TypeDef::Optional { value } => self.row_reference(value),
            _ => match self.nullable_payload(ty) {
                Some(value) => self.row_reference(value),
                None => self.relation(ty).ok().map(|_| ty),
            },
        }
    }

    /// Lets a value be missing or `null` as the checked type does.
    pub(super) fn with_absence(&mut self, checked: &Ty, value: TypeId) -> TypeId {
        match checked {
            Ty::Optional(inner) => {
                let value = self.with_absence(inner, value);
                self.optional(value)
            }
            Ty::Nullable(inner) => {
                let value = self.with_absence(inner, value);
                self.nullable(value)
            }
            _ => value,
        }
    }

    /// The type of an expression at `span` that gives `row` or nothing.
    pub(super) fn row_or_nothing(
        &mut self,
        f: &Frame,
        span: Span,
        row: Option<TypeId>,
    ) -> Result<TypeId> {
        let checked = self.graph.checked(&f.file, span)?.clone();
        match row {
            Some(row) if self.unlinked_row(&checked) => Ok(self.with_absence(&checked, row)),
            _ => self.scalar(&checked),
        }
    }

    pub(super) fn row_place(&self, f: &Frame, e: &Expression) -> Option<RowPlace> {
        Some(match self.binding(f, e)? {
            Binding::Local(value) => RowPlace::Value(value.id),
            Binding::Row(_, id) => RowPlace::Value(id),
            Binding::Mutable(local, ..) => RowPlace::Local(local),
            Binding::EventField(name) => RowPlace::Event(name, vec![]),
            Binding::EventPath(name, path) => RowPlace::Event(name, path),
            _ => return None,
        })
    }

    /// LABEL-103. A removal writes every field. Only the executor knows
    /// whether this invocation carries the press, so this is a notice.
    pub(super) fn notice_removal(&mut self, f: &Frame, at: Span, list: &str) -> Result<()> {
        let relation = self.state[list].relation;
        let row = &self.plan.relations[&relation];
        let names = &self.lock.fields[&relation.0].active;
        self.graph.budget.charge(&f.file, 64 * (1 + names.len()))?;
        let membership = std::iter::once((None, row.policies.authorized_writers));
        let fields = names.iter().map(|(name, &id)| {
            let ceiling = row
                .fields
                .get(&FieldId(id))
                .and_then(|field| field.write_ceiling);
            (Some(name.as_str()), ceiling)
        });
        for (name, policy) in membership.chain(fields) {
            let Some(writers) =
                policy.and_then(|id| self.plan.policies[&id].authorized_writers.as_ref())
            else {
                continue;
            };
            for clause in &writers.clauses {
                self.graph
                    .budget
                    .charge(&f.file, 128 * clause.alternatives.len())?;
                let Some(presses) = clause
                    .alternatives
                    .iter()
                    .map(|atom| atom.ui_contract().or_else(|| atom.writer()?.1))
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                if !presses.is_empty() {
                    let message = crate::advice::removal(list, name, &presses);
                    self.graph.budget.charge(&f.file, message.len())?;
                    let mut notice = self.graph.error(&f.file, at, "LABEL-103", message);
                    notice.severity = Severity::Notice;
                    self.notices.push(notice);
                }
            }
        }
        Ok(())
    }

    pub(super) fn remove_row(&self, f: &mut Frame, e: &Expression, relation: RelationId) {
        let place = self.row_place(f, e);
        let line = self.graph.error(&f.file, e.span(), "LANG-44", "").line;
        f.rows.removals.push(Removal {
            place,
            relation,
            line,
        });
    }

    /// Checks a read or a write of a field of the row `owner`.
    pub(super) fn use_row(&self, f: &mut Frame, owner: &Expression, span: Span) -> Result<()> {
        if f.pure {
            return Ok(());
        }
        let Some(place) = self.row_place(f, owner) else {
            return Ok(());
        };
        if let Some(removal) = f
            .rows
            .removals
            .iter()
            .find(|removal| removal.place.as_ref() == Some(&place))
        {
            return Err(self.graph.error(
                &f.file,
                span,
                "LANG-44",
                format!(
                    "The handler removed this row on line {}, so its fields can no longer be \
                     used. Read the field into a `const` before the removal.",
                    removal.line
                ),
            ));
        }
        f.rows.uses.entry(place).or_insert(span);
        Ok(())
    }

    /// Checks that no step of a loop can use a row that an earlier step
    /// removed. `entry` is the frame around the loop and `body` is the frame
    /// after one step. `item` holds the element that the step visits, if the
    /// loop visits the elements of an array.
    pub(super) fn check_loop_rows(
        &self,
        entry: &Frame,
        body: &Frame,
        item: Option<(ValueId, TypeId)>,
    ) -> Result<()> {
        let len = entry.types.len();
        let relation = item.and_then(|(_, element)| self.row_relation(element));
        let item = item.map(|(id, _)| RowPlace::Value(id));
        for removal in &body.rows.removals[entry.rows.removals.len()..] {
            let outer = removal.place.as_ref().filter(|place| {
                matches!(place, RowPlace::Value(id) if (id.0 as usize) < len)
                    || matches!(place, RowPlace::Event(..))
            });
            let used = outer
                .and_then(|place| body.rows.uses.get(place))
                .or_else(|| {
                    (relation == Some(removal.relation) && removal.place != item)
                        .then(|| body.rows.uses.get(item.as_ref()?))
                        .flatten()
                });
            if let Some(&span) = used {
                return Err(self.graph.error(
                    &body.file,
                    span,
                    "LANG-44",
                    format!(
                        "A later step of this loop can use the row that line {} removes. \
                         Collect the rows to remove in an array, and remove them after the loop.",
                        removal.line
                    ),
                ));
            }
        }
        Ok(())
    }
}
