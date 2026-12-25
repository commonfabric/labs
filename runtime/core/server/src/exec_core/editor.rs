//! Resolves an editor against its live subscription on the space writer.

use super::*;
use commonfabric_core_abi::collaborative::{Editor, Update};
use commonfabric_core_exec::runtime::collaborative::may_read_text;
use commonfabric_core_store::sequencer::text::{self as history, Field};

impl Demand {
    /// Keeps the column out of ordinary confirmed-row patches. All views of
    /// this subscription use checked projections from the complete image.
    pub(super) fn mask_editor(
        &self,
        plan: &ExecutablePlan,
        inputs: &BTreeMap<InputId, FieldUse>,
        row: &mut ConfirmedRow,
    ) {
        for (view, holes) in &plan.interface.text_editors {
            if !self.mounted.contains(view) {
                continue;
            }
            for input in holes.values() {
                if let Some(binding) = inputs.get(input)
                    && row.relation == binding.relation
                    && let Some(value) = row.row.fields.get_mut(&binding.field.0)
                {
                    *value = Stored::Text(vec![]);
                }
            }
        }
    }
}

impl BrowserBindings {
    fn demand_for(&self, actor: ActingSession, editor: Editor) -> Option<&Demand> {
        self.event_demands(actor)?.get(&editor.sub_id)
    }

    /// The input that an editor's address names, or nothing if it names no
    /// editor of the subscription's plan, or more than one.
    pub(super) fn editor_input(
        &self,
        actor: ActingSession,
        editor: Editor,
        hash: PlanHash,
        instance: &[u8],
    ) -> Option<InputId> {
        let demand = self.demand_for(actor, editor)?;
        let view = ViewId(editor.view);
        if demand.subscription.instance != instance
            || demand.subscription.plan != hash
            || !demand.mounted.contains(&view)
        {
            return None;
        }
        let plan = self.assets.root(hash)?.installed.verified();
        let hole = HoleId(editor.hole);
        let input = *plan.interface.text_editors.get(&view)?.get(&hole)?;
        // An address names a view and a hole, but no template. A conditional
        // part counts its holes from zero under the view of the page around it,
        // so an editor there can have the address of this one. Serve neither:
        // what a person types in one would be stored in the field of the other.
        let shared = (plan.interface.region_editors.iter())
            .any(|(id, holes)| holes.contains_key(&hole) && plan.templates[id].view == view);
        (!shared).then_some(input)
    }
}

/// The current address and permitted steps for one subscriber.
#[derive(Debug, PartialEq)]
pub(crate) struct Stream {
    pub field: Field,
    pub version: u64,
    pub len: usize,
    pub updates: Vec<Update>,
}

#[derive(Clone, Copy)]
pub(crate) struct Cursor<'a> {
    pub streaming: bool,
    pub base: Option<u64>,
    pub pending: Option<&'a [u8]>,
    pub publishing: bool,
}

impl ExecSpaceCore {
    /// RULING-PENDING(LABEL-95) Check the current field before consulting
    /// its version. A withheld history step requires a fresh baseline.
    pub(crate) fn editor_stream(
        &self,
        read: CoreRead,
        actor: ActingSession,
        editor: Editor,
        cursor: Cursor<'_>,
    ) -> HostResult<Stream> {
        commonfabric_core_store::measure::add(&commonfabric_core_store::measure::EDITORS, 1);
        let host = &self.bindings;
        let demand = host
            .demand_for(actor, editor)
            .ok_or("Missing subscription")?;
        let hash = demand.subscription.plan;
        let input = host
            .editor_input(actor, editor, hash, &demand.subscription.instance)
            .ok_or("Unknown editor")?;
        let verified = self.assets.entries[&hash].installed.verified();
        let plan = verified.executable();
        let policy = host.policy(
            demand.subscription.instance.as_slice().try_into()?,
            plan,
            read.labels,
            actor,
            policy_time(read.sequencer)?,
        )?;
        if !host.roots.can_read(actor)
            || !crate::describe::visible(
                read.store(),
                actor.principal,
                read.labels,
                Id::from_bytes(policy.instance),
            )
        {
            return Err("Text unavailable".into());
        }
        let stream = |worlds: &mut Worlds, only| -> HostResult<Stream> {
            let projection = &mut *worlds.project_only(
                &verified,
                host.viewer(
                    actor,
                    policy.instance,
                    columns::Source::Store(read.sequencer.store()),
                ),
                &policy,
                read.labels,
                host.root.as_ref().ok_or("Missing image")?,
                None,
                only,
            )?;
            let dictionary = &mut projection.dictionary;
            // A session that reads by a grant needs it for the labels of this text.
            // A row of a list that the grant does not cover withholds only itself.
            let text = projection.world.text_labels(dictionary, input);
            let public = dictionary.public().class_id();
            let shapes = (text.iter().flatten())
                .filter(|label| label.class_id() != public)
                .map(|label| dictionary.resolve(label).ok());
            host.roots.check_shapes(actor, read.labels, shapes)?;
            let (_, viewer) =
                checked(policy.session(&browser(&host.connections, actor), 0, dictionary))?;
            let mut reader = read.sequencer.store().reader()?;
            EditorProjection {
                labels: read.labels,
                world: &projection.world,
                dictionary,
                viewer: &viewer,
                plan,
                instance: policy.instance,
                hash,
                principal: actor.principal,
                generation: read.sequencer.durable().generation,
                auth: host.roots.sessions.get(&actor.id),
            }
            .read(
                &mut reader,
                input,
                editor,
                cursor,
                |s, generation, retry| {
                    let mut owner = self.receipts.handle.lock().expect("receipt reader");
                    let mut local = ReceiptIndex::default();
                    owner
                        .as_mut()
                        .map_or(&mut local, |r| &mut r.index)
                        .lookup(s, generation, retry)
                },
            )
        };
        if read.worlds.holds(plan, policy.instance, actor) {
            return stream(read.worlds, None);
        }
        // Without the rows of the page, read only those that decide about this
        // text. A caret moves many times a second, and a list can be long.
        let bound = policy.inputs.get(&input).ok_or("Unknown editor")?;
        let found = stream(&mut Worlds::default(), Some((bound.relation, bound.field)));
        if cursor::check_loads() {
            let full = stream(&mut Worlds::default(), None);
            assert_eq!(
                found.as_ref().ok(),
                full.as_ref().ok(),
                "CF_CHECK_LOADS: editor {editor:?}"
            );
        }
        found
    }
}

/// The viewer's current image and authority, resolved by the owner of the subscription.
pub(crate) struct EditorProjection<'a> {
    pub labels: &'a LabelStore,
    pub world: &'a commonfabric_core_exec::World,
    pub dictionary: &'a mut commonfabric_core_kernel::LabelDictionary,
    pub viewer: &'a commonfabric_core_kernel::Clearance,
    pub plan: &'a ExecutablePlan,
    pub instance: [u8; 32],
    pub hash: PlanHash,
    pub principal: PrincipalId,
    pub generation: u64,
    pub auth: Option<&'a crate::lifecycle::chain::Verified>,
}

impl EditorProjection<'_> {
    pub(crate) fn read(
        self,
        reader: &mut binding::Reader,
        input: InputId,
        editor: Editor,
        cursor: Cursor<'_>,
        lookup: impl FnOnce(
            &binding::Snapshot<'_>,
            u64,
            Retry,
        )
            -> binding::Result<Option<commonfabric_core_store::log::LoggedEvent>>,
    ) -> HostResult<Stream> {
        let Self {
            labels,
            world,
            dictionary,
            viewer,
            plan,
            instance,
            hash,
            principal,
            generation,
            auth,
        } = self;
        if !world.may_receive_presence(dictionary, viewer, input) {
            return Err("Text withheld".into());
        }
        let (row, column) = &world.inputs[&input];
        let field = collaborative::field(plan, &world.inputs[&input]);
        let Value::Text(value) = &*world.rows[row].fields[column].value else {
            return Err("Expected text".into());
        };
        let (version, edits, ack) = reader.read(|s| {
            let version = history::version(s, field)?;
            let Cursor {
                streaming,
                base,
                pending,
                ..
            } = cursor;
            if !streaming || base == Some(version) {
                return Ok((version, Some(vec![]), None));
            }
            let edits = base
                .map(|v| history::since(s, field, v))
                .transpose()?
                .and_then(Result::ok);
            let mut ack = None;
            if let Some(id) = pending
                && version > base.unwrap_or_default()
            {
                let target = commonfabric_core_store::events::EventTarget {
                    instance,
                    handler: EDIT,
                    owning_row: None,
                };
                let retry = Retry::new(
                    principal.0,
                    commonfabric_core_ir::bundle::content_hash(&target.encode()),
                    id,
                );
                if let Some(event) = lookup(s, generation, retry)?
                    && event.plan_hash == hash.0
                    && let Some(submitted) = event
                        .arguments
                        .first()
                        .and_then(|a| Submission::decode(&a.value))
                    && submitted.editor.view == editor.view
                    && submitted.editor.hole == editor.hole
                    && let EventOutcome::Invocation { receipt, .. } = event.outcome
                    && let Disposition::Committed {
                        result: Shown::Value(Stored::Int(n)),
                        ..
                    } = receipt.disposition
                {
                    ack = Some((n as u64, id.to_vec()));
                }
            }
            let mut timed = None;
            let edits = edits.filter(|list| {
                list.iter().all(|e| {
                    let Ok(mark) = collaborative::resolve_class(
                        labels, s, &mut timed, field, e.label, dictionary,
                    ) else {
                        return false;
                    };
                    may_read_text(dictionary, viewer, &mark)
                        && auth.is_none_or(|auth| {
                            portable_class(labels, e.label).is_ok_and(|l| auth.admits_label(&l))
                        })
                })
            });
            Ok((version, edits, ack))
        })?;
        let len = if cursor.publishing {
            value.to_utf16().len()
        } else {
            0
        };
        let updates = match edits {
            None => vec![Update::Snapshot {
                version,
                value: value.to_utf16(),
            }],
            Some(list) => list
                .into_iter()
                .map(|e| Update::Edit {
                    version: e.version,
                    event: ack
                        .as_ref()
                        .filter(|(v, _)| *v == e.version && e.principal == principal.0)
                        .map(|(_, id)| id.clone()),
                    changes: e.edit.changes().to_vec(),
                })
                .collect(),
        };
        Ok(Stream {
            field,
            version,
            len,
            updates,
        })
    }
}
