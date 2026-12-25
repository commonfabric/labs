//! Finds the text of an editor in the plan of the instance that its address
//! names, on the space writer.

use super::*;
use commonfabric_core_abi::collaborative::{Editor, End, Update};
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
        for (template, _, input) in plan.shared_editors() {
            if self.mounted.contains(&plan.templates[&template].view)
                && let Some(binding) = inputs.get(&input)
                && row.relation == binding.relation
                && let Some(value) = row.row.fields.get_mut(&binding.field.0)
            {
                *value = Stored::Text(vec![]);
            }
        }
    }
}

/// The input that an address names in its plan. An address without an
/// occurrence names an editor of the view's own template, unless an editor of
/// another template of the view has the same number. The client that sent it
/// cannot tell the two apart, and what a person types in one of them would be
/// stored in the field of the other.
fn addressed(plan: &ExecutablePlan, editor: &Editor) -> Option<InputId> {
    let (view, hole) = (ViewId(editor.view), HoleId(editor.hole));
    let in_view = |id: &TemplateId| plan.templates.get(id).is_some_and(|t| t.view == view);
    let template = match &editor.at {
        Some(at) => Some(TemplateId(at.template)).filter(in_view)?,
        None => {
            let shared = (plan.interface.region_editors.iter())
                .any(|(id, holes)| holes.contains_key(&hole) && in_view(id));
            if shared {
                return None;
            }
            plan.views.get(&view)?.template?
        }
    };
    plan.shared_editor(template, hole)
}

impl BrowserBindings {
    /// The input of the editor that an address names in `instance`, which runs
    /// the plan `hash`. As for a press, the page does not have to show the
    /// instance that an occurrence names: the reader's and the writer's checks
    /// of that instance decide.
    pub(super) fn editor_input(
        &self,
        actor: ActingSession,
        editor: &Editor,
        hash: PlanHash,
        instance: &[u8],
    ) -> Option<InputId> {
        if let Some(at) = &editor.at {
            if at.space != self.roots.space
                || at.instance != instance
                || !at.path.is_empty()
                || at.plan != hash.0
            {
                return None;
            }
        } else {
            let demand = self.event_demands(actor)?.get(&editor.sub_id)?;
            if demand.subscription.instance != instance
                || demand.subscription.plan != hash
                || !demand.mounted.contains(&ViewId(editor.view))
            {
                return None;
            }
        }
        addressed(&self.assets.root(hash)?.installed.verified(), editor)
    }

    /// Finds the text that an address names, before any of its rows is loaded.
    /// Only a person who may see the instance learns more about an address
    /// than that no text is there.
    fn place_editor(
        &self,
        store: &Store,
        labels: &LabelStore,
        actor: ActingSession,
        editor: &Editor,
    ) -> HostResult<Result<Place, End>> {
        let (instance, plan) = match &editor.at {
            Some(at) => match self.resolve_root(store, &at.instance) {
                Ok(row) => (at.instance, row.plan),
                Err(_) => return Ok(Err(End::Withheld)),
            },
            None => {
                let Some(demand) =
                    (self.event_demands(actor)).and_then(|demands| demands.get(&editor.sub_id))
                else {
                    return Ok(Err(End::Changed));
                };
                let shown = &demand.subscription;
                (shown.instance.as_slice().try_into()?, shown.plan)
            }
        };
        let id = Id::from_bytes(instance);
        if !self.roots.can_read(actor)
            || !crate::describe::visible(store, actor.principal, labels, id)
        {
            return Ok(Err(End::Withheld));
        }
        let Some(input) = self.editor_input(actor, editor, plan, &instance) else {
            let nested = editor.at.as_ref().is_some_and(|at| !at.path.is_empty());
            return Ok(Err(if nested {
                End::Unsupported
            } else {
                End::Changed
            }));
        };
        Ok(Ok(Place {
            instance,
            plan,
            input,
        }))
    }
}

/// The text of an editor: an input of an instance and the plan that it runs.
struct Place {
    instance: [u8; 32],
    plan: PlanHash,
    input: InputId,
}

/// The current address and permitted steps for one subscriber.
#[derive(Clone)]
pub(crate) struct Stream {
    pub field: Field,
    pub version: u64,
    pub len: usize,
    pub updates: Vec<Update>,
}

pub(crate) struct Cursor<'a> {
    pub streaming: bool,
    pub base: Option<u64>,
    pub pending: Option<&'a [u8]>,
    pub publishing: bool,
}

impl ExecSpaceCore {
    /// Loads the row of the text that an address names. A subscription on this
    /// writer has loaded the rows of its own instance, but not those of an
    /// instance that its page shows.
    pub(crate) fn load_editor(
        &mut self,
        store: &Store,
        labels: &LabelStore,
        actor: ActingSession,
        editor: &Editor,
    ) -> HostResult<()> {
        if editor.at.is_none() {
            return Ok(());
        }
        let host = &self.bindings;
        let Ok(place) = host.place_editor(store, labels, actor, editor)? else {
            return Ok(());
        };
        let inputs = &host.installations[&place.instance].inputs;
        let relations = inputs.values().map(|field| field.relation).collect();
        self.load_relations(store, place.plan, relations)
    }

    /// RULING-PENDING(LABEL-95) Check the current field before consulting
    /// its version. A withheld history step requires a fresh baseline.
    pub(crate) fn editor_stream(
        &self,
        read: CoreRead,
        actor: ActingSession,
        editor: &Editor,
        cursor: Cursor<'_>,
    ) -> HostResult<Result<Stream, End>> {
        let host = &self.bindings;
        let place = host.place_editor(read.store(), read.labels, actor, editor)?;
        let (instance, hash, input) = match place {
            Ok(place) => (place.instance, place.plan, place.input),
            Err(end) => return Ok(Err(end)),
        };
        let verified = self.assets.entries[&hash].installed.verified();
        let plan = verified.executable();
        let policy = host.policy(
            instance,
            plan,
            read.labels,
            actor,
            policy_time(read.sequencer)?,
        )?;
        let projection = &mut *read.worlds.project(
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
        )?;
        let classes = projection.classes.keys().copied();
        if (host.roots.check_local(actor, read.labels, classes)).is_err() {
            return Ok(Err(End::Withheld));
        }
        let dictionary = &mut projection.dictionary;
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
        editor: &Editor,
        cursor: Cursor<'_>,
        lookup: impl FnOnce(
            &binding::Snapshot<'_>,
            u64,
            Retry,
        )
            -> binding::Result<Option<commonfabric_core_store::log::LoggedEvent>>,
    ) -> HostResult<Result<Stream, End>> {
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
            return Ok(Err(End::Withheld));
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
                    && addressed(plan, &submitted.editor) == Some(input)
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
        Ok(Ok(Stream {
            field,
            version,
            len,
            updates,
        }))
    }
}
