//! A first view follows the same resolution, description and subscription
//! path as a client issuing each request after receiving the preceding reply.

use commonfabric_core_abi::{
    describe::{Describe, Described, ExportKind},
    resolve::{Kind, Resolved, ResolvedMessage},
};
use commonfabric_core_ir::plan::UiTarget;

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use super::{Bytes, Closing, mpsc, session};
use crate::{
    directory::Left,
    protocol::{ClientMessage, SubscribeMessage, UNSUBSCRIBE, ViewWindow},
};

/// Stop draining the mailbox after either threshold. The last frame can
/// cross the byte threshold. A browser can send thirty messages per second
/// just to tell others where its person points.
const HELD: usize = 1024;
const HELD_BYTES: usize = 256 * 1024;

/// A message that can end a read before its turn in the mailbox.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    Subscription(u32),
    Session,
}

impl End {
    fn of(message: &Bytes) -> Option<Self> {
        match session::kind(message) {
            Some(session::RELEASE) => Some(Self::Session),
            Some(UNSUBSCRIBE) => match ClientMessage::decode_scoped(message) {
                Ok((ClientMessage::Unsubscribe(m), ..)) => Some(Self::Subscription(m.sub_id)),
                _ => None,
            },
            _ => None,
        }
    }

    fn applies(self, sub: u32, releases: bool) -> bool {
        match self {
            Self::Session => releases,
            Self::Subscription(id) => id == sub,
        }
    }
}

/// The sender can see the end of a read even when the inbox has no more
/// room to take messages out of the mailbox.
#[derive(Default)]
struct Ends {
    /// One entry per release or unsubscribe in the mailbox or held queue.
    pending: VecDeque<End>,
    closed: bool,
    reading: Option<(u32, bool, Left)>,
}

pub(super) struct Sender {
    tx: mpsc::Sender<Bytes>,
    ends: Arc<Mutex<Ends>>,
}

impl Sender {
    pub(super) fn capacity(&self) -> usize {
        self.tx.capacity()
    }

    fn notice(&self, message: &Bytes) {
        if let Some(end) = End::of(message) {
            let mut ends = self.ends.lock().unwrap();
            ends.pending.push_back(end);
            if let Some((sub, releases, left)) = &ends.reading
                && end.applies(*sub, *releases)
            {
                left.set();
            }
        }
    }

    pub(super) fn try_send(&self, message: Bytes) -> Result<(), mpsc::error::TrySendError<()>> {
        let permit = self.tx.try_reserve()?;
        self.notice(&message);
        permit.send(message);
        Ok(())
    }

    pub(super) async fn send(&self, message: Bytes) -> Result<(), mpsc::error::SendError<()>> {
        // A routed stream can wait for a slot behind the very read that
        // this frame ends. It has one sender and stops on a failed send. A
        // caller that drops this call partway must drop the sender too.
        self.notice(&message);
        self.tx
            .send(message)
            .await
            .map_err(|_| mpsc::error::SendError(()))
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        let mut ends = self.ends.lock().unwrap();
        ends.closed = true;
        if let Some((_, _, left)) = &ends.reading {
            left.set();
        }
    }
}

enum Awaiting {
    Resolution,
    Description(Describe, Kind),
}

/// Holds the client mailbox behind the opening reads. This keeps other
/// requests from supplying the reply that determines the next read.
pub(super) struct Inbox {
    mailbox: mpsc::Receiver<Bytes>,
    ends: Arc<Mutex<Ends>>,
    /// Messages that arrived while a view was read, in their order.
    held: VecDeque<Bytes>,
    next: Option<Bytes>,
    awaiting: Option<Awaiting>,
    /// Whether the browser draws the changes that a first view can carry.
    draws: bool,
}

impl Inbox {
    pub(super) fn channel(capacity: usize, first: Option<Bytes>, draws: bool) -> (Sender, Self) {
        let (tx, mailbox) = mpsc::channel(capacity);
        let ends = Arc::new(Mutex::new(Ends::default()));
        (
            Sender {
                tx,
                ends: ends.clone(),
            },
            Self {
                ends,
                mailbox,
                held: VecDeque::new(),
                awaiting: first.as_ref().map(|_| Awaiting::Resolution),
                next: first,
                draws,
            },
        )
    }

    /// Supplies each request to the ordinary decoder and admission checks.
    pub(super) async fn recv(&mut self) -> Option<Bytes> {
        if let Some(request) = self.next.take() {
            return Some(request);
        }
        if self.awaiting.is_some() {
            return std::future::pending().await;
        }
        let message = match self.held.pop_front() {
            Some(request) => request,
            None => self.mailbox.recv().await?,
        };
        if End::of(&message).is_some() {
            self.ends.lock().unwrap().pending.pop_front();
        }
        Some(message)
    }

    /// Marks the read as abandoned when its subscription or connection ends,
    /// including when the end is already queued. Messages keep their order.
    pub(super) async fn during<T>(
        &mut self,
        read: impl Future<Output = T>,
        (sub, left): (u32, &Left),
        releases: bool,
    ) -> T {
        struct Reading<'a>(&'a Mutex<Ends>);
        impl Drop for Reading<'_> {
            fn drop(&mut self) {
                // Dropping the session task can leave the worker running.
                if let Some((_, _, left)) = self.0.lock().unwrap().reading.take() {
                    left.set();
                }
            }
        }
        {
            let mut ends = self.ends.lock().unwrap();
            if ends.closed || ends.pending.iter().any(|end| end.applies(sub, releases)) {
                left.set();
            }
            ends.reading = Some((sub, releases, left.clone()));
        }
        let _reading = Reading(&self.ends);
        tokio::pin!(read);
        let mut room = HELD_BYTES.saturating_sub(self.held.iter().map(Bytes::len).sum());
        while room > 0 && self.held.len() < HELD {
            tokio::select! {
                biased;
                result = &mut read => return result,
                message = self.mailbox.recv() => {
                    let Some(message) = message else { break };
                    room = room.saturating_sub(message.len());
                    self.held.push_back(message);
                }
            }
        }
        read.await
    }

    /// Stops receiving, and returns what the session has not handled.
    pub(super) fn close(&mut self) -> impl Iterator<Item = Bytes> {
        self.mailbox.close();
        std::iter::from_fn(|| {
            let held = self.held.pop_front();
            held.or_else(|| self.mailbox.try_recv().ok())
        })
    }

    /// No later request depends on a refused read.
    pub(super) fn refused(&mut self) {
        self.awaiting = None;
    }

    pub(super) fn resolved(&mut self, reply: &ResolvedMessage) -> Result<(), Closing> {
        if !matches!(self.awaiting, Some(Awaiting::Resolution)) {
            return Ok(());
        }
        self.awaiting = None;
        if let Resolved::Found {
            kind,
            space,
            entity,
            ..
        } = &reply.result
        {
            let describe = Describe {
                request_id: 2,
                space: *space,
                instance: match kind {
                    Kind::OwnedRow { instance } => *instance,
                    _ => *entity,
                },
            };
            self.next = Some(describe.encode().ok_or(Closing::Restart)?.into());
            self.awaiting = Some(Awaiting::Description(describe, kind.clone()));
        }
        Ok(())
    }

    pub(super) fn described(&mut self, reply: &Described) -> Result<(), Closing> {
        let Some(Awaiting::Description(target, kind)) = self.awaiting.take() else {
            return Ok(());
        };
        let ui = match kind {
            Kind::Instance { .. } | Kind::OwnedRow { .. } => reply
                .exports
                .iter()
                .find(|e| e.name == UiTarget::WEB && e.kind == ExportKind::View)
                .or_else(|| {
                    reply
                        .exports
                        .iter()
                        .find(|e| e.name == "[UI]" && e.kind != ExportKind::Verb)
                }),
            Kind::Export { export, what } => reply.exports.iter().find(|e| {
                reply.origin(&e.name).is_none()
                    && export == e.id
                    && what == e.kind
                    && (e.name == "[UI]" && e.kind != ExportKind::Verb
                        || e.kind == ExportKind::View && UiTarget::from_export(&e.name).is_some())
            }),
            _ => None,
        };
        if let Some(ui) = ui {
            let request = ClientMessage::Subscribe(SubscribeMessage {
                sub_id: 0x10000,
                request_id: 3,
                space: target.space.to_vec(),
                instance: reply
                    .origin(&ui.name)
                    .map_or(target.instance, |owner| owner.instance)
                    .to_vec(),
                view: ui.id,
                parameters: vec![],
                window: ViewWindow {
                    cursor: vec![],
                    count: 65536,
                },
                held_plan_hashes: vec![],
                positions: None,
                include_changes: self.draws,
                session_values: vec![],
            });
            self.next = Some(request.encode().map_err(|_| Closing::Restart)?.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::protocol::UnsubscribeMessage;

    fn unsubscribe(sub_id: u32) -> Bytes {
        ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id })
            .encode()
            .unwrap()
            .into()
    }

    /// Reads subscription 7 while other messages arrive, and returns whether the
    /// read ended before the client closed the connection.
    async fn left_by(arriving: &[Bytes], releases: bool) -> bool {
        let (sender, mut inbox) = Inbox::channel(arriving.len().max(1), None, false);
        let left = Left::default();
        for message in arriving {
            sender.send(message.clone()).await.unwrap();
        }
        let read = async {
            while sender.capacity() < sender.tx.max_capacity() {
                tokio::task::yield_now().await;
            }
            left.is_set()
        };
        let ended = inbox.during(read, (7, &left), releases).await;
        for message in arriving {
            assert_eq!(inbox.recv().await.as_ref(), Some(message));
        }
        ended
    }

    #[tokio::test]
    async fn only_the_end_of_its_own_subscription_or_session_ends_a_read() {
        let release: Bytes = session::release(0).unwrap().into();
        assert!(!left_by(&[], true).await);
        assert!(!left_by(&[unsubscribe(8)], true).await);
        assert!(left_by(&[unsubscribe(8), unsubscribe(7), unsubscribe(9)], true).await);
        assert!(left_by(std::slice::from_ref(&release), true).await);
        assert!(!left_by(&[release], false).await);
        let mut many = vec![unsubscribe(8); 200];
        many.push(unsubscribe(7));
        assert!(left_by(&many, true).await);
    }

    #[tokio::test]
    async fn a_full_inbox_still_notices_the_end_of_a_read() {
        for message in [
            Some(unsubscribe(7)),
            Some(session::release(0).unwrap().into()),
            None,
        ] {
            let (sender, mut inbox) = Inbox::channel(2, None, false);
            let large = Bytes::from(vec![0; HELD_BYTES]);
            sender.try_send(large.clone()).unwrap();
            let left = Left::default();
            let read = async {
                drop(sender.tx.reserve_many(2).await.unwrap());
                if let Some(message) = message.clone() {
                    sender.try_send(message).unwrap();
                    assert!(left.is_set());
                }
                drop(sender);
                assert!(left.is_set());
            };
            inbox.during(read, (7, &left), true).await;
            assert_eq!(inbox.held.len(), 1);
            assert_eq!(inbox.recv().await, Some(large));
            assert_eq!(inbox.recv().await, message);
        }
    }

    #[tokio::test]
    async fn an_unsubscribe_waiting_for_a_mailbox_slot_ends_the_read() {
        let (sender, mut inbox) = Inbox::channel(1, None, false);
        let large = Bytes::from(vec![0; HELD_BYTES]);
        sender.try_send(large.clone()).unwrap();
        let left = Left::default();
        let mut send = std::pin::pin!(sender.send(unsubscribe(7)));
        let read = async {
            sender.send(unsubscribe(8)).await.unwrap();
            tokio::select! {
                biased;
                _ = &mut send => panic!("the mailbox is full"),
                _ = std::future::ready(()) => assert!(left.is_set()),
            }
        };
        inbox.during(read, (7, &left), true).await;
        assert_eq!(inbox.recv().await, Some(large));
        assert_eq!(inbox.recv().await, Some(unsubscribe(8)));
        send.await.unwrap();
        assert_eq!(inbox.recv().await, Some(unsubscribe(7)));
    }

    #[tokio::test]
    async fn a_queued_unsubscribe_ends_only_reads_ahead_of_it() {
        let (sender, mut inbox) = Inbox::channel(2, None, false);
        let message = unsubscribe(7);
        sender.try_send(message.clone()).unwrap();
        let first = Left::default();
        inbox
            .during(
                async {
                    drop(sender.tx.reserve_many(2).await.unwrap());
                },
                (8, &first),
                false,
            )
            .await;
        let second = Left::default();
        inbox
            .during(
                async {
                    assert!(second.is_set());
                },
                (7, &second),
                false,
            )
            .await;
        assert_eq!(inbox.recv().await, Some(message));
        let third = Left::default();
        inbox
            .during(
                async {
                    assert!(!third.is_set());
                },
                (7, &third),
                false,
            )
            .await;
    }

    #[tokio::test]
    async fn a_closed_connection_and_a_dropped_session_end_a_read() {
        let (sender, mut inbox) = Inbox::channel(32, None, false);
        let left = Left::default();
        drop(sender);
        let read = async {
            while !left.is_set() {
                tokio::task::yield_now().await;
            }
        };
        inbox.during(read, (7, &left), false).await;
        assert!(inbox.recv().await.is_none());

        let (_sender, mut inbox) = Inbox::channel(32, None, false);
        let left = Left::default();
        let read = inbox.during(std::future::pending::<()>(), (7, &left), false);
        assert!(tokio::time::timeout(Duration::ZERO, read).await.is_err());
        assert!(left.is_set());
    }
}
