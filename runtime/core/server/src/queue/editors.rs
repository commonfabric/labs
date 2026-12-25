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
use std::sync::Weak;

type Room = (RelationKey, [u8; 32], u32);

fn address(field: Field) -> Room {
    (field.relation, field.row, field.field)
}

pub(crate) trait Recipient {
    type Key: Copy + Ord;
    fn key(&self) -> Self::Key;
    fn actor(&self) -> ActingSession;
    fn closed(&self) -> bool;
    fn deliver_editor(&self, delivery: Delivery);
}

impl Recipient for Session {
    type Key = SessionId;
    fn key(&self) -> SessionId {
        self.acting.id
    }
    fn actor(&self) -> ActingSession {
        self.acting
    }
    fn closed(&self) -> bool {
        self.closed.is_cancelled()
    }
    fn deliver_editor(&self, delivery: Delivery) {
        self.editor(delivery);
    }
}

pub(crate) struct Relay<S: Recipient = Session> {
    streams: BTreeMap<(S::Key, Editor), Subscription<S>>,
    dirty: std::collections::BTreeSet<Room>,
    records: BTreeMap<(Room, S::Key), Selection>,
}

impl<S: Recipient> Default for Relay<S> {
    fn default() -> Self {
        Self {
            streams: Default::default(),
            dirty: Default::default(),
            records: Default::default(),
        }
    }
}

struct Subscription<S> {
    session: Weak<S>,
    field: Option<Room>,
    streaming: bool,
    joining: bool,
    version: Option<u64>,
    resume: Option<Vec<u8>>,
    acks: BTreeMap<u64, Vec<u8>>,
    joined: bool,
    publish: Option<Selection>,
}

fn send(session: &impl Recipient, editor: Editor, update: Update) {
    session.deliver_editor(Delivery {
        seq: 1,
        editor,
        update,
    });
}

fn room(session: &impl Recipient, editor: Editor, admitted: bool, records: Vec<Record>) {
    send(session, editor, Update::Presence { admitted, records });
}

impl<S: Recipient> Relay<S> {
    pub(crate) fn forget(&mut self, id: S::Key, sub: Option<u32>) {
        self.streams.retain(|(session, editor), s| {
            let keep = *session != id || sub.is_some_and(|sub| sub != editor.sub_id);
            if !keep && s.joined {
                self.dirty.extend(s.field);
            }
            keep
        });
    }

    pub(crate) fn request(&mut self, session: &Arc<S>, m: Control) {
        let key = (session.key(), m.editor);
        if !self.streams.contains_key(&key)
            && matches!(m.action, Action::Leave | Action::Publish(_))
        {
            room(&**session, m.editor, false, vec![]);
            return;
        }
        let s = self.streams.entry(key).or_insert_with(|| Subscription {
            session: Arc::downgrade(session),
            field: None,
            version: None,
            resume: None,
            acks: Default::default(),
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
                room(&**session, m.editor, false, vec![]);
            }
            Action::Publish(p) if s.joined => s.publish = Some(p),
            Action::Publish(_) => room(&**session, m.editor, false, vec![]),
        }
    }

    pub(crate) fn settle(
        &mut self,
        id: S::Key,
        message: &crate::protocol::EventMessage,
        outcome: &Outcome,
    ) {
        if message.handler != EDIT {
            return;
        }
        let Some(submission) = Submission::decode(&message.arguments) else {
            return;
        };
        let Some(s) = self.streams.get_mut(&(id, submission.editor)) else {
            return;
        };
        if let Outcome::Receipt(receipt) = outcome
            && let call::Disposition::Committed {
                result: call::Shown::Value(Value::Int(v)),
                ..
            } = receipt.disposition
        {
            s.acks.insert(v as u64, message.client_event_id.clone());
        } else {
            s.version = None;
        }
    }

    /// Checks the selected streams, and sends each what it lacks. The rooms
    /// whose members or carets differ are then in `dirty`.
    fn check(
        &mut self,
        selected: impl Fn(
            &(S::Key, Editor),
            &Subscription<S>,
            &std::collections::BTreeSet<Room>,
        ) -> bool,
        mut read: impl FnMut(
            &S,
            Editor,
            crate::exec_core::Cursor<'_>,
        ) -> Option<crate::exec_core::Stream>,
    ) {
        self.streams.retain(|&(id, editor), s| {
            if !selected(&(id, editor), s, &self.dirty) {
                return true;
            }
            let Some(session) = s.session.upgrade().filter(|c| !c.closed()) else {
                if s.joined {
                    self.dirty.extend(s.field);
                }
                return false;
            };
            if !s.streaming && !s.joined {
                return false;
            }
            let result = read(
                &session,
                editor,
                crate::exec_core::Cursor {
                    streaming: s.streaming,
                    base: s.version,
                    pending: s.resume.take().as_deref(),
                    publishing: s.publish.is_some(),
                },
            );
            let Some(stream) =
                result.filter(|stream| s.field.is_none_or(|f| f == address(stream.field)))
            else {
                if s.joined {
                    self.dirty.extend(s.field);
                    room(&*session, editor, false, vec![]);
                }
                if s.streaming {
                    send(&*session, editor, Update::Closed);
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
                    && let Some(ack) = s.acks.remove(version)
                {
                    *event = Some(ack);
                }
                send(&*session, editor, update);
            }
            s.acks.clear();
            if let Some(p) = s.publish.take() {
                if p.version > stream.version
                    || p.from > p.to
                    || (p.version == stream.version && p.to as usize > stream.len)
                {
                    s.joined = false;
                    self.dirty.insert(field);
                    room(&*session, editor, false, vec![]);
                } else if p.version == stream.version && self.records.get(&(field, id)) != Some(&p)
                {
                    self.records.insert((field, id), p);
                    self.dirty.insert(field);
                }
            }
            true
        });
    }

    /// Rechecks every member before assembling any sibling list so that
    /// an expired sender cannot appear in another session's next delivery.
    ///
    /// `only` names the stream whose request this serves. Besides that one, the
    /// request can concern the others at the same text, and no other stream of
    /// the space.
    pub(crate) fn refresh_with(
        &mut self,
        only: Option<(S::Key, Editor)>,
        mut read: impl FnMut(
            &S,
            Editor,
            crate::exec_core::Cursor<'_>,
        ) -> Option<crate::exec_core::Stream>,
    ) {
        self.check(|key, _, _| only.is_none_or(|only| *key == only), &mut read);
        if only.is_some() && !self.dirty.is_empty() {
            self.check(
                |key, s, dirty| {
                    Some(*key) != only && s.field.is_some_and(|field| dirty.contains(&field))
                },
                &mut read,
            );
        }
        if self.dirty.is_empty() {
            return;
        }
        let mut members = BTreeMap::new();
        for (&(id, _), s) in &self.streams {
            if s.joined
                && let Some(field) = s.field
                && let Some(peer) = s.session.upgrade().filter(|p| !p.closed())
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
                        session: members[&(field, other)].actor().id.0,
                        principal: members[&(field, other)].actor().principal.0,
                        selection: selection.clone(),
                    })
                })
                .collect();
            room(&**session, editor, true, siblings);
        }
        self.dirty.clear();
    }
}

impl Relay {
    fn refresh(
        &mut self,
        core: &ExecSpaceCore,
        read: CoreRead,
        only: Option<(SessionId, Editor)>,
        events: &[AdmittedRequest],
        outcomes: &[Outcome],
    ) {
        for (event, outcome) in events.iter().zip(outcomes) {
            self.settle(event.session.id, &event.message, outcome);
        }
        self.refresh_with(only, |session, editor, cursor| {
            core.editor_stream(
                CoreRead {
                    worlds: read.worlds,
                    labels: read.labels,
                    sequencer: read.sequencer,
                },
                session.acting,
                editor,
                cursor,
            )
            .ok()
        });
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
                None,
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
    ) -> bool {
        let key = (session.acting.id, control.editor);
        self.subscribed.editors.request(session, control);
        let sequencer = Sequencer::resume(&mut self.store, &mut self.sequencing);
        self.subscribed.editors.refresh(
            core,
            CoreRead {
                worlds: &mut Default::default(),
                labels: &mut self.labels,
                sequencer: &sequencer,
            },
            Some(key),
            &[],
            &[],
        );
        let streams = &self.subscribed.editors.streams;
        streams.get(&key).is_some_and(|s| s.joined)
    }
}
