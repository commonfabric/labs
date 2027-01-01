//! Ephemeral field subscriptions owned by the space writer. Room requests
//! enter through the view lane and never reserve ingress or a retry identity.

use super::*;
use commonfabric_core_abi::collaborative::{
    Action, EDIT, Editor, End, MAX_STREAMS, Record, Request as Control, Selection, Submission,
    Update,
};
use commonfabric_core_store::{
    schema::{RelationKey, Value},
    sequencer::text::Field,
};
use std::{collections::BTreeSet, sync::Weak};

type Room = (RelationKey, [u8; 32], u32);
/// Updates in the order in which a session gets them, each with its editors.
type Updates = Vec<(Update, Vec<Editor>)>;

fn address(field: Field) -> Room {
    (field.relation, field.row, field.field)
}

/// The place that a read of an editor's text depends on. Neither the row nor the
/// mount chooses a text, so all editors of one template share this place.
fn place(editor: &Editor) -> Editor {
    let mut place = editor.clone();
    if let Some(at) = &mut place.at {
        (at.row, at.mount) = (None, 0);
    }
    place
}

pub(crate) trait Recipient {
    type Key: Copy + Ord;
    fn key(&self) -> Self::Key;
    fn actor(&self) -> ActingSession;
    fn closed(&self) -> bool;
    fn deliver_editors(&self, updates: Updates);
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
    fn deliver_editors(&self, updates: Updates) {
        self.editors(&updates);
    }
}

/// What a refresh sends to each session. It leaves at the end of the refresh,
/// so that one message can hold it.
struct Outbox<S: Recipient>(BTreeMap<S::Key, (Arc<S>, Parcel)>);

#[derive(Default)]
struct Parcel {
    updates: Updates,
    /// Where the updates of each text are in `updates`.
    of: BTreeMap<Option<Room>, Vec<usize>>,
}

/// Adds the updates of one editor.
struct Letter<'a> {
    parcel: &'a mut Parcel,
    editor: &'a Editor,
    field: Option<Room>,
    /// How many of the parcel's updates come before the next one for this
    /// editor.
    after: usize,
}

impl<S: Recipient> Outbox<S> {
    fn letter<'a>(
        &'a mut self,
        session: &Arc<S>,
        editor: &'a Editor,
        field: Option<Room>,
    ) -> Letter<'a> {
        let entry = self.0.entry(session.key());
        Letter {
            parcel: &mut entry
                .or_insert_with(|| (session.clone(), Parcel::default()))
                .1,
            editor,
            field,
            after: 0,
        }
    }

    fn send(self) {
        for (session, parcel) in self.0.into_values() {
            session.deliver_editors(parcel.updates);
        }
    }
}

impl Letter<'_> {
    /// Editors of one text that get the same update share it. An update never
    /// moves before one that this editor got earlier.
    fn add(&mut self, update: Update) {
        let Parcel { updates, of } = &mut *self.parcel;
        let known = of.entry(self.field).or_default();
        let later = known.partition_point(|&at| at < self.after);
        let same = known[later..].iter().find(|&&at| updates[at].0 == update);
        let at = same.copied().unwrap_or_else(|| {
            known.push(updates.len());
            updates.push((update, vec![]));
            updates.len() - 1
        });
        updates[at].1.push(self.editor.clone());
        self.after = at + 1;
    }

    fn room(&mut self, admitted: bool, records: Vec<Record>) {
        self.add(Update::Presence { admitted, records });
    }
}

/// Which streams a refresh reads again. It also reads each stream that has
/// something to answer, and one of each session in a room whose carets it is
/// about to send.
enum Reads<K> {
    All,
    /// Those of the texts in the written rows.
    Written(BTreeSet<(RelationKey, [u8; 32])>),
    One(K, Editor),
}

pub(crate) struct Relay<S: Recipient = Session> {
    /// Editors that differ only in their occurrence are next to each other.
    streams: BTreeMap<(S::Key, Editor), Subscription<S>>,
    dirty: BTreeSet<Room>,
    records: BTreeMap<(Room, S::Key), Selection>,
    /// The authority under which the last refresh of all streams read them.
    authority: Option<Authority>,
}

type Authority = (commonfabric_core_kernel::MemoPosition, (usize, usize));

impl<S: Recipient> Default for Relay<S> {
    fn default() -> Self {
        Self {
            streams: Default::default(),
            dirty: Default::default(),
            records: Default::default(),
            authority: None,
        }
    }
}

struct Subscription<S> {
    session: Weak<S>,
    field: Option<Room>,
    streaming: bool,
    joining: bool,
    version: Option<u64>,
    /// The event of an edit whose outcome the client did not learn.
    resume: Option<Vec<u8>>,
    /// The event of `resume` after the first read has not found it. Another
    /// session of the person can still commit it. That writes the row of the
    /// text, so the stream is read again then. After a refusal the client asks
    /// for the text anew.
    awaited: Option<Vec<u8>>,
    acks: BTreeMap<u64, Vec<u8>>,
    joined: bool,
    publish: Option<Selection>,
    /// The session has as many streams as it may have. This editor gets the
    /// current text and then no changes.
    full: bool,
    read: bool,
}

impl<S> Subscription<S> {
    /// Whether the next refresh has something to do for this stream even if
    /// nothing has changed.
    fn waits(&self) -> bool {
        self.field.is_none()
            || self.streaming && self.version.is_none()
            || self.resume.is_some()
            || self.joining
            || self.publish.is_some()
            || !self.acks.is_empty()
    }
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
        let editor = m.editor.clone();
        let refuse = || {
            let update = Update::Presence {
                admitted: false,
                records: vec![],
            };
            session.deliver_editors(vec![(update, vec![editor.clone()])]);
        };
        let key = (session.key(), m.editor);
        if !self.streams.contains_key(&key)
            && matches!(m.action, Action::Leave | Action::Publish(_))
        {
            refuse();
            return;
        }
        let first = Editor {
            sub_id: 0,
            view: 0,
            hole: 0,
            at: None,
        };
        let full = !self.streams.contains_key(&key)
            && (self.streams.range((key.0, first)..))
                .take_while(|((id, _), _)| *id == key.0)
                .count()
                >= MAX_STREAMS;
        if full && !matches!(m.action, Action::Snapshot | Action::Resume { .. }) {
            refuse();
            return;
        }
        let s = self.streams.entry(key).or_insert_with(|| Subscription {
            session: Arc::downgrade(session),
            field: None,
            version: None,
            resume: None,
            awaited: None,
            acks: Default::default(),
            joined: false,
            streaming: false,
            joining: false,
            publish: None,
            full,
            read: false,
        });
        match m.action {
            Action::Snapshot => {
                s.streaming = true;
                s.version = None;
                s.resume = None;
                s.awaited = None;
            }
            Action::Resume { base, event } => {
                s.streaming = true;
                s.version = Some(base);
                s.resume = event;
                s.awaited = None;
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
                // The number of a mounted element is not used again.
                s.streaming &= editor.at.is_none();
                refuse();
            }
            Action::Publish(p) if s.joined => s.publish = Some(p),
            Action::Publish(_) => refuse(),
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
        let version = if let Outcome::Receipt(receipt) = outcome
            && let call::Disposition::Committed {
                result: call::Shown::Value(Value::Int(v)),
                ..
            } = receipt.disposition
        {
            Some(v as u64)
        } else {
            None
        };
        let any = |editor: &Editor| Editor {
            at: None,
            ..*editor
        };
        let first = (id, any(&submission.editor));
        for ((session, editor), s) in self.streams.range_mut(first.clone()..) {
            if (*session, any(editor)) != first {
                break;
            }
            // An event that a client sent before it knew that the server takes
            // an occurrence names none, and can answer any of these editors.
            if submission.editor.at.is_some() && editor.at != submission.editor.at {
                continue;
            }
            match version {
                Some(v) => _ = s.acks.insert(v, message.client_event_id.clone()),
                None => {
                    s.version = None;
                    s.awaited = None;
                }
            }
        }
    }

    /// Rechecks every member of a room before assembling any sibling list so
    /// that an expired sender cannot appear in another session's next delivery.
    /// A member is a session. One of its streams shows whether it still belongs
    /// to the room.
    fn refresh_with(
        &mut self,
        reads: &Reads<S::Key>,
        mut read: impl FnMut(
            &S,
            &Editor,
            crate::exec_core::Cursor<'_>,
        ) -> Result<crate::exec_core::Stream, End>,
    ) {
        let mut out = Outbox(BTreeMap::new());
        self.read_streams(
            &mut out,
            |key, s| {
                s.waits()
                    || match reads {
                        Reads::All => true,
                        Reads::Written(rows) => (s.field)
                            .is_some_and(|(relation, row, _)| rows.contains(&(relation, row))),
                        Reads::One(id, editor) => key.0 == *id && key.1 == *editor,
                    }
            },
            &mut read,
        );
        loop {
            let mut rooms = self.dirty.clone();
            let mut checked = BTreeSet::new();
            for ((id, _), s) in &self.streams {
                if s.joined
                    && let Some(field) = s.field
                {
                    if s.joining {
                        rooms.insert(field);
                    }
                    if s.read {
                        checked.insert((field, *id));
                    }
                }
            }
            let mut found = false;
            self.read_streams(
                &mut out,
                |(id, _), s| {
                    let due = s.joined
                        && s.field.is_some_and(|field| {
                            rooms.contains(&field) && checked.insert((field, *id))
                        });
                    found |= due;
                    due
                },
                &mut read,
            );
            if !found {
                break;
            }
        }
        for s in self.streams.values_mut() {
            s.read = false;
        }
        self.add_carets(&mut out);
        out.send();
    }

    /// Reads the streams that `due` selects and adds what is new in them.
    /// Editors of one place that have the same version share one read. They are
    /// next to each other.
    fn read_streams(
        &mut self,
        out: &mut Outbox<S>,
        mut due: impl FnMut(&(S::Key, Editor), &Subscription<S>) -> bool,
        read: &mut impl FnMut(
            &S,
            &Editor,
            crate::exec_core::Cursor<'_>,
        ) -> Result<crate::exec_core::Stream, End>,
    ) {
        let mut last = None;
        self.streams.retain(|key, s| {
            let (id, editor) = (key.0, &key.1);
            let Some(session) = s.session.upgrade().filter(|c| !c.closed()) else {
                if s.joined {
                    self.dirty.extend(s.field);
                }
                return false;
            };
            if !s.streaming && !s.joined {
                return false;
            }
            if !due(key, s) {
                return true;
            }
            s.read = true;
            if let Some(event) = s.resume.take() {
                s.awaited = Some(event);
            }
            let cursor = crate::exec_core::Cursor {
                streaming: s.streaming,
                base: s.version,
                pending: s.awaited.as_deref(),
                publishing: s.publish.is_some(),
            };
            let result = if cursor.pending.is_some() || cursor.publishing {
                read(&session, editor, cursor)
            } else {
                let question = (id, place(editor), s.streaming, s.version);
                match &last {
                    Some((asked, answer)) if *asked == question => Result::clone(answer),
                    _ => {
                        let answer = read(&session, editor, cursor);
                        last = Some((question, answer.clone()));
                        answer
                    }
                }
            };
            let stream = match result {
                Ok(stream) if s.field.is_none_or(|f| f == address(stream.field)) => stream,
                other => {
                    let mut letter = out.letter(&session, editor, s.field);
                    if s.joined {
                        self.dirty.extend(s.field);
                        letter.room(false, vec![]);
                    }
                    if s.streaming {
                        let end = other.err().unwrap_or(End::Changed);
                        letter.add(Update::Closed(end));
                    }
                    return false;
                }
            };
            let field = address(stream.field);
            s.field = Some(field);
            s.version = Some(stream.version);
            let mut letter = out.letter(&session, editor, s.field);
            for mut update in stream.updates {
                if let Update::Edit { version, event, .. } = &mut update
                    && let Some(ack) = s.acks.remove(version)
                {
                    *event = Some(ack);
                }
                // A client waits for one edit at a time.
                if let Update::Edit {
                    event: Some(id), ..
                } = &update
                    && s.awaited.as_ref() == Some(id)
                {
                    s.awaited = None;
                }
                letter.add(update);
            }
            s.acks.clear();
            if s.full {
                letter.add(Update::Closed(End::Limit));
                return false;
            }
            if let Some(p) = s.publish.take() {
                if p.version > stream.version
                    || p.from > p.to
                    || (p.version == stream.version && p.to as usize > stream.len)
                {
                    s.joined = false;
                    self.dirty.insert(field);
                    letter.room(false, vec![]);
                } else if p.version == stream.version && self.records.get(&(field, id)) != Some(&p)
                {
                    self.records.insert((field, id), p);
                    self.dirty.insert(field);
                }
            }
            true
        });
    }

    /// Adds the carets of each room that has changed for its other members, and
    /// those of a room that an editor joins for that editor.
    fn add_carets(&mut self, out: &mut Outbox<S>) {
        if self.dirty.is_empty() && !self.streams.values().any(|s| s.joining) {
            return;
        }
        let mut members = BTreeMap::new();
        for ((id, _), s) in &self.streams {
            if s.joined
                && let Some(field) = s.field
                && let Some(peer) = s.session.upgrade().filter(|p| !p.closed())
            {
                members.insert((field, *id), peer);
            }
        }
        self.records.retain(|key, _| members.contains_key(key));
        for ((id, editor), s) in &mut self.streams {
            let joins = std::mem::take(&mut s.joining);
            let sends = |field: &Room| s.joined && (joins || self.dirty.contains(field));
            let Some(field) = s.field.filter(sends) else {
                continue;
            };
            let Some(session) = members.get(&(field, *id)) else {
                continue;
            };
            let siblings = self
                .records
                .iter()
                .filter_map(|(&(address, other), selection)| {
                    if address != field || other == *id {
                        return None;
                    }
                    Some(Record {
                        session: members[&(field, other)].actor().id.0,
                        principal: members[&(field, other)].actor().principal.0,
                        selection: selection.clone(),
                    })
                })
                .collect();
            out.letter(session, editor, s.field).room(true, siblings);
        }
        self.dirty.clear();
    }
}

impl Relay {
    fn refresh(&mut self, core: &ExecSpaceCore, read: CoreRead, mut reads: Reads<SessionId>) {
        let authority = (read.labels.position(), read.labels.grant_revision());
        if matches!(reads, Reads::Written(_)) && self.authority != Some(authority) {
            reads = Reads::All;
        }
        if matches!(reads, Reads::All) {
            self.authority = Some(authority);
        }
        self.refresh_with(&reads, |session, editor, cursor| {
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
            .unwrap_or(Err(End::Unavailable))
        });
    }
}

impl<C: SpaceCore + 'static> Worker<'_, '_, C> {
    /// Reads the streams of the rows that a batch of events has written.
    pub(super) fn settle_editors(&mut self, events: &[AdmittedRequest], outcomes: &[Outcome]) {
        for (event, outcome) in events.iter().zip(outcomes) {
            let id = event.session.id;
            (self.subscribed.editors).settle(id, &event.message, outcome);
        }
        let written = self.worlds.take_unread();
        self.refresh_editors(written.map_or(Reads::All, Reads::Written));
    }

    /// Reads all streams, after a change that can end them.
    pub(super) fn recheck_editors(&mut self) {
        self.worlds.take_unread();
        self.refresh_editors(Reads::All);
    }

    fn refresh_editors(&mut self, reads: Reads<SessionId>) {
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
                reads,
            );
        }
    }
}

impl Running {
    /// Services room traffic without entering the durable event queue.
    /// Returns whether this editor needs disconnect notification.
    pub(crate) fn editor(
        &mut self,
        core: &mut ExecSpaceCore,
        session: &Arc<Session>,
        control: Control,
    ) -> HostResult<bool> {
        let key = (session.acting.id, control.editor.clone());
        if !self.subscribed.editors.streams.contains_key(&key) {
            core.load_editor(&self.store, &self.labels, session.acting, &key.1)?;
        }
        self.subscribed.editors.request(session, control);
        let sequencer = Sequencer::resume(&mut self.store, &mut self.sequencing);
        self.subscribed.editors.refresh(
            core,
            CoreRead {
                worlds: &mut Default::default(),
                labels: &mut self.labels,
                sequencer: &sequencer,
            },
            Reads::One(key.0, key.1.clone()),
        );
        let streams = &self.subscribed.editors.streams;
        Ok(streams.get(&key).is_some_and(|s| s.joined))
    }

    /// Reads the streams of the rows that the directory has written.
    pub(crate) fn directory_wrote(
        &mut self,
        core: &mut ExecSpaceCore,
        worlds: &mut crate::exec_core::Worlds,
    ) {
        Worker {
            core,
            worlds,
            sequencer: &mut Sequencer::resume(&mut self.store, &mut self.sequencing),
            labels: &mut self.labels,
            subscribed: &mut self.subscribed,
            started: Instant::now(),
        }
        .settle_editors(&[], &[]);
    }
}

impl Paused {
    pub(crate) fn settle_edit(
        &mut self,
        id: SessionId,
        message: &crate::protocol::EventMessage,
        outcome: &Outcome,
    ) {
        self.subscribed.editors.settle(id, message, outcome);
    }

    /// Directory pages keep their subscriptions when the queue retires.
    /// Their editors must resume on the replacement queue.
    pub(crate) fn directory_editor_sessions(&self) -> BTreeSet<SessionId> {
        self.subscribed
            .editors
            .streams
            .keys()
            .filter_map(|(session, editor)| {
                (!self.is_subscribed(*session, editor.sub_id)).then_some(*session)
            })
            .collect()
    }

    /// Ends the streams of a subscription that the directory serves. Returns
    /// whether a room has changed whose members do not know it.
    pub(crate) fn forget_editors(&mut self, session: SessionId, sub: u32) -> bool {
        let relay = &mut self.subscribed.editors;
        relay.forget(session, Some(sub));
        !relay.dirty.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_abi::collaborative::{Occurrence, pack};
    use commonfabric_core_ir::plan::{LineageId, RelationId};
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    #[derive(Default)]
    struct Client {
        sent: Mutex<Updates>,
        /// How many messages had the updates.
        messages: AtomicUsize,
        /// How many times the server has read a stream for this session.
        reads: AtomicUsize,
    }

    impl Recipient for Client {
        type Key = u32;
        fn key(&self) -> u32 {
            1
        }
        fn actor(&self) -> ActingSession {
            unreachable!("nobody publishes a caret here")
        }
        fn closed(&self) -> bool {
            false
        }
        fn deliver_editors(&self, updates: Updates) {
            let messages = pack(&updates).unwrap().len();
            self.messages.fetch_add(messages, Ordering::Relaxed);
            self.sent.lock().unwrap().extend(updates);
        }
    }

    /// The editor with this number on its page. All edit one text.
    fn editor(mount: u32) -> Editor {
        Editor {
            sub_id: 1,
            view: 2,
            hole: 3,
            at: Some(Occurrence {
                space: [4; 32],
                instance: [5; 32],
                path: vec![],
                plan: [6; 32],
                template: 7,
                row: None,
                mount,
            }),
        }
    }

    /// Makes a request and returns what the client receives.
    fn ask(
        relay: &mut Relay<Client>,
        client: &Arc<Client>,
        editor: Editor,
        action: Action,
    ) -> Vec<Update> {
        let one = Reads::One(1, editor.clone());
        relay.request(client, Control { editor, action });
        relay.refresh_with(&one, |client, _, cursor| {
            client.reads.fetch_add(1, Ordering::Relaxed);
            let text = Update::Snapshot {
                version: 8,
                value: vec![65],
            };
            Ok(crate::exec_core::Stream {
                field: field(5),
                version: 8,
                len: 1,
                updates: (cursor.streaming && cursor.base.is_none())
                    .then_some(text)
                    .into_iter()
                    .collect(),
            })
        });
        let sent = std::mem::take(&mut *client.sent.lock().unwrap());
        sent.into_iter().map(|(update, _)| update).collect()
    }

    fn field(row: u8) -> Field {
        Field {
            relation: RelationKey {
                lineage: LineageId([9; 32]),
                relation: RelationId(1),
            },
            row: [row; 32],
            field: 0,
        }
    }

    fn edit(version: u64) -> Update {
        Update::Edit {
            version,
            event: None,
            changes: vec![commonfabric_core_ir::collaborative::Change {
                from: 0,
                to: 0,
                insert: vec![65],
            }],
        }
    }

    #[test]
    fn one_message_has_the_edits_for_every_editor_of_a_page() {
        const TEXTS: u32 = 4;
        let (mut relay, client) = (Relay::default(), Arc::<Client>::default());
        for mount in 0..MAX_STREAMS as u32 {
            let mut editor = editor(mount);
            editor.at.as_mut().unwrap().template = mount % TEXTS;
            let action = Action::Resume {
                base: 8,
                event: None,
            };
            relay.request(&client, Control { editor, action });
        }
        let mut refresh = |version| {
            relay.refresh_with(&Reads::All, |client, editor, cursor| {
                client.reads.fetch_add(1, Ordering::Relaxed);
                let base = cursor.base.unwrap();
                let text = editor.at.as_ref().unwrap().template;
                Ok(crate::exec_core::Stream {
                    field: field(text as u8),
                    version,
                    len: 1,
                    updates: (base + 1..=version).map(edit).collect(),
                })
            });
            std::mem::take(&mut *client.sent.lock().unwrap())
        };
        assert_eq!(refresh(8), []);
        let sent = refresh(9);
        assert_eq!(sent.len(), TEXTS as usize);
        for (update, editors) in sent {
            assert_eq!(update, edit(9));
            assert_eq!(editors.len(), MAX_STREAMS / TEXTS as usize);
        }
        assert_eq!(client.messages.load(Ordering::Relaxed), 1);
        assert_eq!(client.reads.load(Ordering::Relaxed), 2 * TEXTS as usize);
    }

    #[test]
    fn editors_with_another_version_get_their_own_changes() {
        let (mut relay, client) = (Relay::default(), Arc::<Client>::default());
        for (mount, base) in [(1, 7), (2, 7), (3, 8)] {
            let action = Action::Resume { base, event: None };
            let editor = editor(mount);
            relay.request(&client, Control { editor, action });
        }
        relay.refresh_with(&Reads::All, |client, _, cursor| {
            client.reads.fetch_add(1, Ordering::Relaxed);
            Ok(crate::exec_core::Stream {
                field: field(5),
                version: 9,
                len: 1,
                updates: (cursor.base.unwrap() + 1..=9).map(edit).collect(),
            })
        });
        let mut sent = std::mem::take(&mut *client.sent.lock().unwrap());
        for (_, editors) in &mut sent {
            editors.sort();
        }
        let editors = |mounts: &[u32]| mounts.iter().map(|&m| editor(m)).collect::<Vec<_>>();
        assert_eq!(
            sent,
            [(edit(8), editors(&[1, 2])), (edit(9), editors(&[1, 2, 3]))]
        );
        assert_eq!(client.reads.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn an_editor_gets_the_updates_that_it_shares_in_order() {
        let mut parcel = Parcel::default();
        let first = [(1, 8), (2, 6), (3, 7), (4, 9)];
        for (mount, first) in first {
            let editor = editor(mount);
            let mut letter = Letter {
                parcel: &mut parcel,
                editor: &editor,
                field: Some(address(field(1))),
                after: 0,
            };
            for version in first..=9 {
                letter.add(edit(version));
            }
        }
        for (mount, first) in first {
            let got = (parcel.updates.iter()).flat_map(|(update, editors)| {
                let of = editors.iter().filter(|e| **e == editor(mount));
                of.map(|_| update.clone())
            });
            let expected = (first..=9).map(edit);
            assert_eq!(got.collect::<Vec<_>>(), expected.collect::<Vec<_>>());
        }
    }

    #[test]
    fn a_page_with_many_editors_of_one_text_reads_it_once_for_each_request() {
        let (mut relay, client) = (Relay::default(), Arc::<Client>::default());
        for mount in 0..100 {
            for action in [Action::Snapshot, Action::Join] {
                let answer = ask(&mut relay, &client, editor(mount), action);
                assert_eq!(answer.len(), 1);
            }
        }
        assert_eq!(client.reads.load(Ordering::Relaxed), 200);
    }

    #[test]
    fn a_session_with_too_many_editors_gets_the_text_without_its_changes() {
        let (mut relay, client) = (Relay::default(), Arc::default());
        let text = Update::Snapshot {
            version: 8,
            value: vec![65],
        };
        let room = |admitted| Update::Presence {
            admitted,
            records: vec![],
        };
        for mount in 0..MAX_STREAMS as u32 {
            let answer = ask(&mut relay, &client, editor(mount), Action::Snapshot);
            assert_eq!(answer, std::slice::from_ref(&text));
        }
        let last = editor(u32::MAX);
        assert_eq!(
            ask(&mut relay, &client, last.clone(), Action::Snapshot),
            [text.clone(), Update::Closed(End::Limit)]
        );
        assert_eq!(
            ask(&mut relay, &client, last.clone(), Action::Join),
            [room(false)]
        );
        // An open editor can still show carets, and one that leaves makes room.
        assert_eq!(
            ask(&mut relay, &client, editor(0), Action::Join),
            [room(true)]
        );
        ask(&mut relay, &client, editor(0), Action::Leave);
        assert_eq!(ask(&mut relay, &client, last, Action::Snapshot), [text]);
    }
}
