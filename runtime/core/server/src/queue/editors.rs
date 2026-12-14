//! Ephemeral field subscriptions owned by the space writer. Room requests
//! enter through the view lane and never reserve ingress or a retry identity.

use super::*;
use commonfabric_core_abi::collaborative::{
    Action, Delivery, EDIT, Editor, Record, Request as Control, Selection, Submission, Update,
};
use commonfabric_core_store::{
    schema::{RelationKey, Value},
    sequencer::text::Field,
};

type Room = (RelationKey, [u8; 32], u32);

fn address(field: Field) -> Room {
    (field.relation, field.row, field.field)
}

#[derive(Default)]
pub(super) struct Relay {
    streams: BTreeMap<(SessionId, Editor), Subscription>,
    dirty: std::collections::BTreeSet<Room>,
    records: BTreeMap<(Room, SessionId), Selection>,
}

struct Subscription {
    session: Weak<Session>,
    field: Option<Room>,
    streaming: bool,
    joining: bool,
    version: Option<u64>,
    resume: Option<Vec<u8>>,
    joined: bool,
    publish: Option<Selection>,
}

fn send(session: &Session, editor: Editor, update: Update) {
    session.editor(Delivery {
        seq: 1,
        editor,
        update,
    });
}

fn room(session: &Session, editor: Editor, admitted: bool, records: Vec<Record>) {
    send(session, editor, Update::Presence { admitted, records });
}

impl Relay {
    pub(super) fn forget(&mut self, id: SessionId, sub: Option<u32>) {
        self.streams.retain(|(session, editor), s| {
            let keep = *session != id || sub.is_some_and(|sub| sub != editor.sub_id);
            if !keep && s.joined {
                self.dirty.extend(s.field);
            }
            keep
        });
    }

    pub(super) fn request(&mut self, session: &Arc<Session>, m: Control) {
        let key = (session.acting.id, m.editor);
        if !self.streams.contains_key(&key)
            && matches!(m.action, Action::Leave | Action::Publish(_))
        {
            room(session, m.editor, false, vec![]);
            return;
        }
        let s = self.streams.entry(key).or_insert_with(|| Subscription {
            session: Arc::downgrade(session),
            field: None,
            version: None,
            resume: None,
            joined: false,
            streaming: false,
            joining: false,
            publish: None,
        });
        match m.action {
            Action::Snapshot => {
                s.streaming = true;
                s.version = None;
                s.resume = None;
            }
            Action::Resume { base, event } => {
                s.streaming = true;
                s.version = Some(base);
                s.resume = event;
            }
            Action::Join => {
                s.joined = true;
                s.joining = true;
            }
            Action::Leave => {
                if s.joined {
                    self.dirty.extend(s.field);
                }
                s.joined = false;
                room(session, m.editor, false, vec![]);
            }
            Action::Publish(p) if s.joined => s.publish = Some(p),
            Action::Publish(_) => room(session, m.editor, false, vec![]),
        }
    }

    /// Rechecks every member before assembling any sibling list so that
    /// an expired sender cannot appear in another session's next delivery.
    fn refresh(
        &mut self,
        core: &ExecSpaceCore,
        read: CoreRead,
        events: &[AdmittedRequest],
        outcomes: &[Outcome],
    ) {
        let mut acknowledgments = BTreeMap::new();
        for (event, outcome) in events.iter().zip(outcomes) {
            if event.message.handler != EDIT {
                continue;
            }
            let Some(submission) = Submission::decode(&event.message.arguments) else {
                continue;
            };
            let key = (event.session.id, submission.editor);
            if let Outcome::Receipt(receipt) = outcome
                && let call::Disposition::Committed {
                    result: call::Shown::Value(Value::Int(v)),
                    ..
                } = receipt.disposition
            {
                acknowledgments.insert((key, v as u64), event.message.client_event_id.clone());
            } else if let Some(s) = self.streams.get_mut(&key) {
                // A refusal discards the attempted base. Never apply the
                // rejected replacement to the new document.
                s.version = None;
            }
        }
        self.streams.retain(|&(id, editor), s| {
            let Some(session) = s.session.upgrade().filter(|c| !c.closed.is_cancelled()) else {
                if s.joined {
                    self.dirty.extend(s.field);
                }
                return false;
            };
            if !s.streaming && !s.joined {
                return false;
            }
            let result = core.editor_stream(
                CoreRead {
                    worlds: read.worlds,
                    labels: read.labels,
                    sequencer: read.sequencer,
                },
                session.acting,
                editor,
                crate::exec_core::Cursor {
                    streaming: s.streaming,
                    base: s.version,
                    pending: s.resume.take().as_deref(),
                    publishing: s.publish.is_some(),
                },
            );
            let Some(stream) = result
                .ok()
                .filter(|stream| s.field.is_none_or(|f| f == address(stream.field)))
            else {
                if s.joined {
                    self.dirty.extend(s.field);
                    room(&session, editor, false, vec![]);
                }
                if s.streaming {
                    send(&session, editor, Update::Closed);
                }
                return false;
            };
            let field = address(stream.field);
            if std::mem::take(&mut s.joining) {
                self.dirty.insert(field);
            }
            s.field = Some(field);
            s.version = Some(stream.version);
            for mut update in stream.updates {
                if let Update::Edit { version, event, .. } = &mut update
                    && let Some(ack) = acknowledgments.remove(&((id, editor), *version))
                {
                    *event = Some(ack);
                }
                send(&session, editor, update);
            }
            if let Some(p) = s.publish.take() {
                if p.version > stream.version
                    || p.from > p.to
                    || (p.version == stream.version && p.to as usize > stream.len)
                {
                    s.joined = false;
                    self.dirty.insert(field);
                    room(&session, editor, false, vec![]);
                } else if p.version == stream.version && self.records.get(&(field, id)) != Some(&p)
                {
                    self.records.insert((field, id), p);
                    self.dirty.insert(field);
                }
            }
            true
        });
        if self.dirty.is_empty() {
            return;
        }
        let mut members = BTreeMap::new();
        for (&(id, _), s) in &self.streams {
            if s.joined
                && let Some(field) = s.field
                && let Some(peer) = s.session.upgrade().filter(|p| !p.closed.is_cancelled())
            {
                members.insert((field, id), peer);
            }
        }
        self.records.retain(|key, _| members.contains_key(key));
        for (&(id, editor), s) in &self.streams {
            let Some(field) = s.field.filter(|f| s.joined && self.dirty.contains(f)) else {
                continue;
            };
            let Some(session) = members.get(&(field, id)) else {
                continue;
            };
            let siblings = self
                .records
                .iter()
                .filter_map(|(&(address, other), selection)| {
                    if address != field || other == id {
                        return None;
                    }
                    Some(Record {
                        session: other.0,
                        principal: members[&(field, other)].acting.principal.0,
                        selection: selection.clone(),
                    })
                })
                .collect();
            room(session, editor, true, siblings);
        }
        self.dirty.clear();
    }
}

impl<C: SpaceCore + 'static> Worker<'_, '_, C> {
    pub(super) fn refresh_editors(&mut self, events: &[AdmittedRequest], outcomes: &[Outcome]) {
        let relay = &mut self.subscribed.editors;
        if (!relay.streams.is_empty() || !relay.dirty.is_empty())
            && let Some(core) = (self.core as &dyn std::any::Any).downcast_ref::<ExecSpaceCore>()
        {
            relay.refresh(
                core,
                CoreRead {
                    worlds: self.worlds,
                    labels: self.labels,
                    sequencer: self.sequencer,
                },
                events,
                outcomes,
            );
        }
    }
}

impl Running {
    /// Services room traffic without entering the durable event queue.
    /// Returns whether this editor needs disconnect notification.
    pub(crate) fn editor(
        &mut self,
        core: &ExecSpaceCore,
        session: &Arc<Session>,
        control: Control,
    ) -> HostResult<bool> {
        let key = (session.acting.id, control.editor);
        self.subscribed.editors.request(session, control);
        let sequencer = Sequencer::resume(self.writer.store_mut()?, &mut self.sequencing);
        self.subscribed.editors.refresh(
            core,
            CoreRead {
                worlds: &mut Default::default(),
                labels: &mut self.labels,
                sequencer: &sequencer,
            },
            &[],
            &[],
        );
        Ok(self
            .subscribed
            .editors
            .streams
            .get(&key)
            .is_some_and(|s| s.joined))
    }
}
