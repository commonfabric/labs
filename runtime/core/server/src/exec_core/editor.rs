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
            if at.space != self.roots.space || at.instance != instance {
                return None;
            }
            if !at.path.is_empty() {
                let part = self.assets.entries.get(&PlanHash(at.plan))?;
                return addressed(&part.installed.verified(), editor);
            }
            if at.plan != hash.0 {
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

    /// A child hash and an input alone cannot identify whose text this is.
    /// Each enclosing occurrence has to belong to the current projection.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn part_editor(
        &self,
        actor: ActingSession,
        editor: &Editor,
        input: InputId,
        eval: &Evaluator,
        viewer: &commonfabric_core_kernel::Clearance,
        dictionary: &mut commonfabric_core_kernel::LabelDictionary,
        labels: &LabelStore,
        snapshot: &binding::Snapshot<'_>,
    ) -> Option<mounts::Applied> {
        let at = editor.at.as_ref()?;
        let request = &self.event_demands(actor)?.get(&editor.sub_id)?.subscription;
        if request.instance != at.instance || request.plan != eval.plan().hash() {
            return None;
        }
        let image = mounts::window(eval, request, viewer, dictionary).ok()?;
        let mut source = mounts::EditorSource {
            host: self,
            actor,
            snapshot,
            labels,
            places: Default::default(),
        };
        let session = |_: &commonfabric_core_kernel::LabelDictionary| Some(eval.session.clone());
        let part = mounts::review_path(
            &mut source,
            eval,
            request,
            viewer,
            &image,
            dictionary,
            &mounts::Roster::new(&session),
            &at.path,
        )?;
        let row = &part.world.inputs.get(&input)?.0;
        if part.plan.verified().hash().0 != at.plan
            || !part.state.contains_key(row)
            || part.plan.verified().relations[&row.relation].scope == Scope::PerSession
        {
            return None;
        }
        Some(part)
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
        if !self.roots.can_read(actor) || !self.roots.sees(actor, store, labels, id) {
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

impl mounts::Applied {
    /// The mapper reads and stages a row. Only the sparse state and the edit
    /// history go to disk. No row of the child's relation belongs to the page.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn seed_editor(
        &mut self,
        overlay: &OverlayView,
        result: &mut EventOverlay,
        history: &collaborative::History,
        labels: &LabelStore,
        dictionary: &mut commonfabric_core_kernel::LabelDictionary,
        input: InputId,
        actor: PrincipalId,
    ) -> HostResult<commonfabric_core_store::sequencer::PartEdit> {
        use commonfabric_core_exec::runtime::collaborative::durable;
        use commonfabric_core_store::{instances::Labeled, sequencer::OwnedWrite};
        let plan = self.plan.verified();
        let address = self.world.inputs[&input].clone();
        let field = collaborative::field(&plan, &address);
        let at = &self.state[&address.0];
        let column = FieldUse {
            relation: address.0.relation,
            field: address.1,
        };
        self.world.text.insert(
            address.clone(),
            durable::load(overlay.durable_snapshot(), field, true)?,
        );
        history.restore_part(&plan, &mut self.world);
        let datum = &self.world.rows[&address.0].fields[&address.1];
        let Value::Text(value) = &*datum.value else {
            return Err("Expected text".into());
        };
        let class = labels
            .find_class(dictionary.resolve(&datum.label)?)
            .ok_or("Missing text class")?;
        let initial = Labeled {
            value: Stored::Text(value.index_key().to_vec()),
            label: class,
        };
        let value = overlay.part_text(field).cloned().unwrap_or(initial);
        let label = value.label;
        let principal =
            (plan.relations[&address.0.relation].scope == Scope::PerUser).then_some(actor.0);
        let partition = if principal.is_some() {
            partition(actor)
        } else {
            0
        };
        result.upserts.push((
            field.relation,
            binding::Row {
                id: field.row,
                partition,
                owner: *at.owner.as_bytes(),
                issuer: None,
                labels: binding::RowLabels {
                    declared: label,
                    derived: label,
                    existence: label,
                    link: label,
                    integrity: label,
                },
                expiry: None,
                version: 0,
                occurrence: None,
                fields: [(field.field, value.value.clone())].into(),
                field_labels: [(field.field, label)].into(),
                reference_labels: Default::default(),
                visibility: Default::default(),
            },
        ));
        result.parts.insert((at.instance, partition));
        Ok(commonfabric_core_store::sequencer::PartEdit {
            field,
            instance: at.instance,
            principal,
            write: OwnedWrite {
                site: at.column(&column),
                lineage: at.lineage,
                owner: at.owner,
                value,
            },
        })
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
        let (session, viewer) = checked(policy.session(&host.browser(actor), 0, dictionary))?;
        let mut reader = read.sequencer.store().reader()?;
        let part;
        let child;
        let (plan, world) = if editor.at.as_ref().is_some_and(|at| !at.path.is_empty()) {
            let (bindings, authority) = Default::default();
            let page = Evaluator::new(
                &verified,
                &projection.world,
                &session,
                host.identity.as_ref().ok_or("Missing mint")?,
                &bindings,
                &authority,
            );
            let found = reader.read(|s| {
                Ok(host.part_editor(
                    actor,
                    editor,
                    input,
                    &page,
                    &viewer,
                    dictionary,
                    read.labels,
                    s,
                ))
            })?;
            let Some(found) = found else {
                return Ok(Err(End::Unsupported));
            };
            part = found;
            child = part.plan.verified();
            (child.executable(), &part.world)
        } else {
            (plan, &projection.world)
        };
        EditorProjection {
            labels: read.labels,
            world,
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
                    && submitted
                        .editor
                        .at
                        .as_ref()
                        .map(|a| &a.path)
                        .filter(|p| !p.is_empty())
                        == editor
                            .at
                            .as_ref()
                            .map(|a| &a.path)
                            .filter(|p| !p.is_empty())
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
