//! Trusted text history and the positions attached to stored fields.
//! The string travels through the usual row, label and integrity machinery.

use super::*;
use commonfabric_core_ir::collaborative::{Edit, Error};
use commonfabric_core_kernel::{Clearance, LabelDictionary};
use std::collections::BTreeMap;

pub type Address = (RowKey, FieldId);

/// Reads the edits after a version from the store, oldest first. `None` if the
/// store does not have all of them.
pub type ReadEdits<'a> = dyn Fn(&Address, u64) -> Option<Vec<Edit>> + 'a;

/// History after compaction starts at `floor`. Its labels are those of
/// the field read that supplied this snapshot.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct TextState {
    pub floor: u64,
    /// The number of edits after `floor` that the host left out. `edits` starts
    /// behind them. Only a handler that maps a position from an earlier version
    /// needs one of them.
    pub omitted: u64,
    pub edits: Vec<Edit>,
    pub anchors: BTreeMap<(u32, Address, u32), TimedLabel>,
}

impl TextState {
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn heap_bytes(&self) -> usize {
        self.edits.capacity() * size_of::<Edit>()
            + self.edits.iter().map(Edit::heap_bytes).sum::<usize>()
            + self.anchors.len() * size_of::<((u32, Address, u32), TimedLabel)>()
    }

    pub fn version(&self) -> u64 {
        self.floor + self.omitted + self.edits.len() as u64
    }

    /// Whether the history has the edits after `version`, but the host left some
    /// of them out here.
    pub fn omits(&self, version: u64) -> bool {
        (self.floor..self.floor + self.omitted).contains(&version)
    }

    /// The edits after `version`, oldest first. `Stale` if some of them are not
    /// here.
    pub fn since(&self, version: u64) -> Result<&[Edit], Error> {
        let start = version
            .checked_sub(self.floor + self.omitted)
            .ok_or(Error::Stale)?;
        let start = usize::try_from(start).map_err(|_| Error::Future)?;
        self.edits.get(start..).ok_or(Error::Future)
    }

    pub fn position(&self, version: u64, offset: u32) -> Result<u32, Error> {
        map_position(self.since(version)?, offset)
    }
}

/// Where `offset` is after `edits`.
pub fn map_position(edits: &[Edit], offset: u32) -> Result<u32, Error> {
    edits
        .iter()
        .try_fold(offset, |offset, edit| edit.position(offset, false))
}

/// Metadata on a staged ordinary write. The transaction adopts it only
/// after admitting the corresponding field write.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TextWrite {
    Edit(Edit),
    Clear,
    Position { source: Address, version: u64 },
    Created(Vec<(FieldId, Address, u64)>),
}

/// RULING-PENDING(LABEL-95) Call on room admission and before every
/// delivery, with the current session clearance and effective field label.
/// An expired grant or an unresolved class closes the gate.
pub fn may_read_text(
    labels: &mut LabelDictionary,
    clearance: &Clearance,
    field: &TimedLabel,
) -> bool {
    labels.can_access_id(clearance, field).unwrap_or(false)
}

/// Joins the selection's writer with the authenticated source field.
pub fn offset_label(
    labels: &mut LabelDictionary,
    writer: &TimedLabel,
    field: &TimedLabel,
) -> Result<TimedLabel, PolicyError> {
    labels.join_ids(writer, field)
}

fn record(datum: &Datum) -> Option<&PlanTable<u32, Datum>> {
    match &*datum.value {
        Value::Some(inner) => record(inner),
        Value::Record(fields) => Some(fields),
        _ => None,
    }
}

fn update(datum: &mut Datum, slot: u32, n: u32) {
    match std::rc::Rc::make_mut(&mut datum.value) {
        Value::Some(inner) => update(inner, slot, n),
        Value::Record(fields) => {
            if let Some(offset) = fields.get_mut(&slot) {
                offset.value = std::rc::Rc::new(numeric::number(n as f64));
            }
        }
        _ => {}
    }
}

impl World {
    /// RULING-PENDING(LABEL-95) The relay supplies a session-scoped world
    /// and the editor's verified input. Missing rows and labels fail closed.
    pub fn may_receive_presence(
        &self,
        labels: &mut LabelDictionary,
        clearance: &Clearance,
        input: InputId,
    ) -> bool {
        self.check_presence(labels, clearance, input).is_ok()
    }

    /// A missing row stays hidden. A visible row can still have a restricted
    /// text field, which has a decision of its own.
    pub fn check_presence(
        &self,
        labels: &mut LabelDictionary,
        clearance: &Clearance,
        input: InputId,
    ) -> Result<(), crate::Refusal> {
        use crate::Refusal;
        let (key, field) = self.inputs.get(&input).ok_or(Refusal::Missing)?;
        let row = self.rows.get(key).ok_or(Refusal::Missing)?;
        let membership = crate::cfc::row_membership(self, key, labels)?;
        for label in [&membership, &row.existence] {
            if labels.check_read(clearance, label)? != commonfabric_core_kernel::Access::Allowed {
                return Err(Refusal::Missing);
            }
        }
        let value = row.fields.get(field).ok_or(Refusal::Missing)?;
        let declared = self
            .field_labels
            .get(&(key.relation, *field))
            .ok_or(Refusal::fault("text field label"))?;
        for label in [declared, &value.label] {
            Refusal::checked(labels.check_read(clearance, label)?)?;
        }
        if !matches!(&*value.value, Value::Text(_)) {
            return Err(Refusal::InvalidInput);
        }
        Ok(())
    }

    /// Projects a member text export under the provider's read policy.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn project_text(
        &self,
        labels: &mut LabelDictionary,
        clearance: &Clearance,
        plan: &crate::VerifiedPlan,
        (key, field): Address,
    ) -> Result<Datum, crate::Refusal> {
        use crate::{Refusal, cfc};
        let row = self.rows.get(&key).ok_or(Refusal::Missing)?;
        let def = plan
            .relations
            .get(&key.relation)
            .and_then(|r| r.fields.get(&field))
            .ok_or(Refusal::Missing)?;
        let mut value = cfc::project_field(
            self,
            (key.relation, field),
            &def.ty,
            row.fields.get(&field),
            labels,
        )?;
        let membership = cfc::row_membership(self, &key, labels)?;
        value.label = cfc::observe(labels, &value.label, &membership)?;
        value.label = cfc::observe(labels, &value.label, &row.existence)?;
        if !matches!(*value.value, Value::Text(_)) {
            return Err(Refusal::InvalidInput);
        }
        cfc::require_read(&value, clearance, labels)?;
        Ok(value)
    }

    /// Reattaches a partition-local selection to the current text, including
    /// edits made while another session held the writer.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn restore_position(
        &mut self,
        holder: Address,
        source: &Address,
        version: u64,
    ) -> Result<(), crate::Refusal> {
        let value = self
            .rows
            .get(&holder.0)
            .and_then(|r| r.fields.get(&holder.1))
            .ok_or(crate::Refusal::Missing)?
            .clone();
        let text = self.text.get(source).ok_or(crate::Refusal::Missing)?;
        if !(text.floor..=text.version()).contains(&version) {
            return Err(crate::Refusal::Unavailable);
        }
        self.bind(holder, source, version, &value);
        Ok(())
    }

    fn unbind(&mut self, holder: &Address) {
        if let Some(source) = self.positions.remove(holder)
            && let Some(state) = self.text.get_mut(&source)
        {
            state.anchors.retain(|(_, key, _), _| key != holder);
        }
    }

    fn bind(&mut self, holder: Address, source: &Address, version: u64, datum: &Datum) {
        if let Some(fields) = record(datum) {
            let state = self.text.entry(source.clone()).or_default();
            for (&slot, value) in fields {
                if let Value::Number(n) = &*value.value {
                    let original = f64::from_bits(n.bits()) as u32;
                    let Ok(offset) = state.position(version, original) else {
                        continue;
                    };
                    if offset != original
                        && let Some(value) = self
                            .rows
                            .get_mut(&holder.0)
                            .and_then(|r| r.fields.get_mut(&holder.1))
                    {
                        update(value, slot, offset);
                    }
                    state
                        .anchors
                        .insert((offset, holder.clone(), slot), datum.label.clone());
                }
            }
            self.positions.insert(holder, source.clone());
        }
    }

    pub(super) fn apply_text(&mut self, entry: &Staged) {
        match &entry.change {
            Change::Create(key, row) => {
                if let Some(TextWrite::Created(created)) = &entry.text {
                    for (field, source, version) in created {
                        self.bind((key.clone(), *field), source, *version, &row.fields[field]);
                    }
                }
            }
            Change::Set(key, field, value) => {
                let address = (key.clone(), *field);
                self.unbind(&address);
                match &entry.text {
                    Some(TextWrite::Position { source, version }) => {
                        self.bind(address, source, *version, value)
                    }
                    Some(TextWrite::Edit(edit)) => {
                        let state = self.text.entry(address).or_default();
                        state.edits.push(edit.clone());
                        let Some(first) = edit.changes().first() else {
                            return;
                        };
                        let start = (first.from, (RowKey::start(RelationId(0)), FieldId(0)), 0);
                        for ((old, holder, slot), label) in state.anchors.split_off(&start) {
                            let n = edit.position(old, false).expect("validated anchor");
                            if let Some(datum) = self
                                .rows
                                .get_mut(&holder.0)
                                .and_then(|r| r.fields.get_mut(&holder.1))
                            {
                                update(datum, slot, n);
                                state.anchors.insert((n, holder, slot), label);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Change::Remove(key) => {
                let entries = self
                    .positions
                    .iter()
                    .filter(|(h, s)| h.0 == *key || s.0 == *key)
                    .map(|(h, s)| (h.clone(), s.clone()))
                    .collect::<Vec<_>>();
                for (holder, source) in entries {
                    self.unbind(&holder);
                    if source.0 == *key
                        && let Some(row) = self.rows.get_mut(&holder.0)
                    {
                        row.fields.remove(&holder.1);
                    }
                }
                let removed = self
                    .text
                    .keys()
                    .filter(|(k, _)| k == key)
                    .cloned()
                    .collect::<Vec<_>>();
                for addr in removed {
                    self.text.remove(&addr);
                }
            }
            _ => {}
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub mod durable {
    //! Adapts admitted executor writes and trusted SQLite snapshots. The host
    //! resolves addresses across provider lineages and owns the label dictionary.
    use super::*;
    use commonfabric_core_store::{
        binding::{Error, Result, Snapshot},
        sequencer::{
            EventOverlay, OverlayView,
            text::{self, Anchor, Field},
        },
    };

    /// Stages an admitted edit in place of a plain string upsert. For positions
    /// call after staging the holding row. Discard the overlay on any failure.
    pub fn stage(
        view: &OverlayView<'_>,
        overlay: &mut EventOverlay,
        entry: &Staged,
        resolve: impl FnMut(&Address) -> Result<Field>,
        class: impl FnMut(&TimedLabel) -> Result<u32>,
    ) -> Result<()> {
        prepare(entry, resolve, class, |write| write.stage(view, overlay))
    }

    /// A text operation with permanent field addresses and store label classes.
    #[derive(Debug, Eq, PartialEq)]
    pub enum Write {
        Edit(Field, Edit, Text, u32),
        Clear(Field),
        Position(Field, u64, Anchor),
    }

    impl Write {
        /// Stages the operation in the same transaction as its row.
        pub fn stage(&self, view: &OverlayView<'_>, overlay: &mut EventOverlay) -> Result<()> {
            self.stage_in(view, overlay, None)
        }

        /// A part has no catalog table. Its verified plan supplies the
        /// declaration for a handler edit just as for a direct edit.
        pub fn stage_in(
            &self,
            view: &OverlayView<'_>,
            overlay: &mut EventOverlay,
            part: Option<&commonfabric_core_ir::plan::ExecutablePlan>,
        ) -> Result<()> {
            match self {
                Self::Clear(holder) => overlay.clear_anchors(*holder),
                Self::Position(field, version, anchor) => {
                    view.anchor_text_of(overlay, *field, Some(*version), *anchor, part)?
                        .map_err(|_| Error::Format("Invalid selection version or offset"))?;
                }
                Self::Edit(target, edit, next, label) => {
                    view.edit_text_of(overlay, *target, None, edit.changes().to_vec(), part)?
                        .map_err(|_| Error::Format("Invalid handler edit"))?;
                    let (_, updated) = overlay
                        .upserts
                        .last()
                        .ok_or(Error::Format("Missing text write"))?;
                    if updated.fields.get(&target.field)
                        != Some(&commonfabric_core_store::schema::Value::text(next))
                    {
                        return Err(Error::Format("Inconsistent text write"));
                    }
                    overlay.set_text_label(*target, *label)?;
                }
            }
            Ok(())
        }
    }

    /// Resolves every label while the invocation's dictionary is available.
    pub fn prepare(
        entry: &Staged,
        mut resolve: impl FnMut(&Address) -> Result<Field>,
        mut class: impl FnMut(&TimedLabel) -> Result<u32>,
        mut emit: impl FnMut(Write) -> Result<()>,
    ) -> Result<()> {
        let Some(write) = &entry.text else {
            return Ok(());
        };
        let invalid = Error::Format("Inconsistent text write");
        if let (TextWrite::Edit(edit), Change::Set(row, column, datum)) = (write, &entry.change) {
            let target = resolve(&(row.clone(), *column))?;
            let Value::Text(next) = &*datum.value else {
                return Err(invalid);
            };
            return emit(Write::Edit(
                target,
                edit.clone(),
                next.clone(),
                class(&datum.label)?,
            ));
        }
        if let (TextWrite::Clear, Change::Set(row, field, _)) = (write, &entry.change) {
            return emit(Write::Clear(resolve(&(row.clone(), *field))?));
        }
        let mut position =
            |holder: Address, datum: &Datum, source: &Address, version: u64| -> Result<()> {
                let field = resolve(source)?;
                let holder = resolve(&holder)?;
                emit(Write::Clear(holder))?;
                let writer_label = class(&datum.label)?;
                let fields = record(datum).ok_or(Error::Format("Expected a stored position"))?;
                for (&slot, value) in fields {
                    let Value::Number(n) = &*value.value else {
                        return Err(Error::Format("Expected a text offset"));
                    };
                    let offset = f64::from_bits(n.bits()) as u32;
                    emit(Write::Position(
                        field,
                        version,
                        Anchor {
                            holder,
                            slot,
                            offset,
                            right: false,
                            writer_label,
                            field_label: 0,
                        },
                    ))?;
                }
                Ok(())
            };
        match (write, &entry.change) {
            (TextWrite::Position { source, version }, Change::Set(row, field, datum)) => {
                position((row.clone(), *field), datum, source, *version)
            }
            (TextWrite::Created(created), Change::Create(row, data)) => {
                for (field, source, version) in created {
                    position(
                        (row.clone(), *field),
                        data.fields
                            .get(field)
                            .ok_or(Error::Format("Missing anchor field"))?,
                        source,
                        *version,
                    )?;
                }
                Ok(())
            }
            _ => Err(invalid),
        }
    }

    /// Restores the indexed positions after their holding rows have loaded.
    /// Resolve classes in the snapshot's dictionary with their expiry bindings.
    pub fn restore(
        world: &mut World,
        snapshot: &Snapshot<'_>,
        field: Field,
        labels: &mut LabelDictionary,
        resolve: impl FnMut(Field) -> Result<Address>,
        mut label: impl FnMut(u32) -> Result<TimedLabel>,
    ) -> Result<()> {
        let holds = |_: &Address| true;
        restore_bound(
            world,
            snapshot,
            field,
            labels,
            resolve,
            holds,
            |_, id, _| label(id),
            true,
        )
    }

    /// Restores positions with a class resolver scoped to each stored field.
    /// Expiry bindings can differ between two holders of the same class.
    /// `holds` tells whether a field can hold a position in this world.
    /// Without `edits`, the state has only the number of its edits.
    #[allow(clippy::too_many_arguments)]
    pub fn restore_bound(
        world: &mut World,
        snapshot: &Snapshot<'_>,
        field: Field,
        labels: &mut LabelDictionary,
        mut resolve: impl FnMut(Field) -> Result<Address>,
        holds: impl Fn(&Address) -> bool,
        mut label: impl FnMut(Field, u32, &mut LabelDictionary) -> Result<TimedLabel>,
        edits: bool,
    ) -> Result<()> {
        let source = resolve(field)?;
        let mut state = load(snapshot, field, edits)?;
        for a in text::anchors(snapshot, field)? {
            let holder = resolve(a.holder)?;
            if !world.rows.contains_key(&holder.0) || !holds(&holder) {
                continue;
            }
            let writer = label(a.holder, a.writer_label, labels)?;
            let field_label = label(field, a.field_label, labels)?;
            let joined = offset_label(labels, &writer, &field_label)
                .map_err(|_| Error::Format("Unresolved text label"))?;
            if let Some(value) = world
                .rows
                .get_mut(&holder.0)
                .and_then(|row| row.fields.get_mut(&holder.1))
            {
                update(value, a.slot, a.offset);
                value.label = labels
                    .join_ids(&value.label, &joined)
                    .map_err(|_| Error::Format("Unresolved holder label"))?;
            }
            world.positions.insert(holder.clone(), source.clone());
            state.anchors.insert((a.offset, holder, a.slot), joined);
        }
        world.text.insert(source, state);
        Ok(())
    }

    /// The stored history of `field` without its positions. Without `edits`, the
    /// state has only the number of its edits.
    pub fn load(snapshot: &Snapshot<'_>, field: Field, edits: bool) -> Result<TextState> {
        let floor = text::floor(snapshot, field)?;
        if !edits {
            return Ok(TextState {
                floor,
                omitted: text::version(snapshot, field)?
                    .checked_sub(floor)
                    .ok_or(Error::Format("Invalid text history floor"))?,
                ..Default::default()
            });
        }
        let edits = text::since(snapshot, field, floor)?
            .map_err(|_| Error::Format("Missing text history"))?;
        Ok(TextState {
            floor,
            edits: edits.into_iter().map(|k| k.edit).collect(),
            ..Default::default()
        })
    }

    /// Advances text metadata over predecessors whose ordinary rows are
    /// already visible in this projection. Rebinds each position's label in
    /// the receiving world's dictionary.
    pub fn replay(world: &mut World, entry: &Staged) {
        let mut bind = |holder: Address, source: &Address, version, value: &Datum| {
            if !world.rows.contains_key(&source.0) {
                return;
            }
            world.unbind(&holder);
            let Some(stored) = world
                .rows
                .get_mut(&holder.0)
                .and_then(|row| row.fields.get_mut(&holder.1))
            else {
                return;
            };
            if let Some(fields) = record(value) {
                for (&slot, field) in fields {
                    if let Value::Number(n) = &*field.value {
                        update(stored, slot, f64::from_bits(n.bits()) as u32);
                    }
                }
            }
            let local = stored.clone();
            world.bind(holder, source, version, &local);
        };
        match (&entry.change, &entry.text) {
            (Change::Create(row, data), Some(TextWrite::Created(fields))) => {
                for (field, source, version) in fields {
                    bind((row.clone(), *field), source, *version, &data.fields[field]);
                }
            }
            (Change::Set(row, field, value), Some(TextWrite::Position { source, version })) => {
                bind((row.clone(), *field), source, *version, value);
            }
            (Change::Set(row, ..), _) if world.rows.contains_key(row) => world.apply_text(entry),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_ir::collaborative::Change;
    use commonfabric_core_kernel::{Atom, Label, MemoPosition, make_principal};

    #[test]
    fn presence_requires_text_clearance_and_offsets_also_require_writer_clearance() {
        let mut labels = LabelDictionary::new();
        let user = |name: &str| Atom::User(name.into());
        let restrict = |name| Label {
            confidentiality: vec![vec![user(name)]],
            integrity: vec![],
        };
        let field = labels.intern(restrict("reader")).unwrap();
        let writer = labels.intern(restrict("author")).unwrap();
        let offset = offset_label(&mut labels, &writer, &field).unwrap();
        for (facts, can_read, can_see_offset) in [
            (vec![], false, false),
            (vec![user("author")], false, false),
            (vec![user("reader")], true, false),
            (vec![user("reader"), user("author")], true, true),
        ] {
            let clearance = Clearance::new(
                &make_principal(0, &facts),
                &[],
                MemoPosition::default(),
                None,
            );
            assert_eq!(may_read_text(&mut labels, &clearance, &field), can_read);
            assert_eq!(
                may_read_text(&mut labels, &clearance, &offset),
                can_see_offset
            );
        }
        let clearance = Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default(), None);
        assert!(!may_read_text(
            &mut LabelDictionary::new(),
            &clearance,
            &field
        ));
    }

    /// Inserts one unit at the start, `count` times.
    fn edits(from: u32, count: u32) -> Vec<Edit> {
        let change = Change {
            from: 0,
            to: 0,
            insert: vec![65],
        };
        (from..from + count)
            .map(|len| Edit::new(len, vec![change.clone()]).unwrap())
            .collect()
    }

    #[test]
    fn a_history_without_its_first_edits_maps_only_the_later_versions() {
        let whole = TextState {
            floor: 5,
            edits: edits(10, 4),
            ..Default::default()
        };
        let short = TextState {
            floor: 5,
            omitted: 3,
            edits: edits(13, 1),
            ..Default::default()
        };
        assert_eq!((whole.version(), short.version()), (9, 9));
        for state in [&whole, &short] {
            assert_eq!(state.position(4, 2), Err(Error::Stale));
            assert_eq!(state.position(8, 2), Ok(3));
            assert_eq!(state.position(9, 2), Ok(2));
            assert_eq!(state.position(10, 2), Err(Error::Future));
        }
        assert_eq!(whole.position(5, 2), Ok(6));
        assert_eq!(short.position(5, 2), Err(Error::Stale));
        let omitted = |state: &TextState| (4..=10).filter(|&v| state.omits(v)).collect::<Vec<_>>();
        assert!(omitted(&whole).is_empty());
        assert_eq!(omitted(&short), [5, 6, 7]);
    }
}
