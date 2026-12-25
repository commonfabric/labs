//! A first view follows the same resolution, description and subscription
//! path as a client issuing each request after receiving the preceding reply.

use commonfabric_core_abi::{
    describe::{Describe, Described, ExportKind},
    resolve::{Kind, Resolved, ResolvedMessage},
};
use commonfabric_core_ir::plan::UiTarget;

use std::collections::VecDeque;

use super::{Bytes, Closing, mpsc, session};
use crate::{
    directory::Left,
    protocol::{ClientMessage, SubscribeMessage, ViewWindow},
};

/// The most messages that are taken from the mailbox while a view is read, and
/// their bytes together. A browser can send thirty messages in a second only to
/// tell others where its person points.
const HELD: usize = 1024;
const HELD_BYTES: usize = 256 * 1024;
/// The kind of a message that ends a subscription.
const UNSUBSCRIBE: u8 = 2;

enum Awaiting {
    Resolution,
    Description(Describe, Kind),
}

/// Holds the client mailbox behind the opening reads. This keeps other
/// requests from supplying the reply that determines the next read.
pub(super) struct Inbox {
    mailbox: mpsc::Receiver<Bytes>,
    /// Messages that arrived while a view was read, in their order.
    held: VecDeque<Bytes>,
    next: Option<Bytes>,
    awaiting: Option<Awaiting>,
    /// Whether the browser draws the changes that a first view can carry.
    draws: bool,
}

impl Inbox {
    pub(super) fn new(mailbox: mpsc::Receiver<Bytes>, first: Option<Bytes>, draws: bool) -> Self {
        Self {
            mailbox,
            held: VecDeque::new(),
            awaiting: first.as_ref().map(|_| Awaiting::Resolution),
            next: first,
            draws,
        }
    }

    /// Supplies each request to the ordinary decoder and admission checks.
    pub(super) async fn recv(&mut self) -> Option<Bytes> {
        if let Some(request) = self.next.take() {
            return Some(request);
        }
        if self.awaiting.is_some() {
            return std::future::pending().await;
        }
        match self.held.pop_front() {
            Some(request) => Some(request),
            None => self.mailbox.recv().await,
        }
    }

    /// Awaits a read of the view of subscription `sub`. Meanwhile it
    /// looks at the messages that follow, and sets `left` when one of them ends
    /// the subscription, or the session if `releases`, and when the connection
    /// closes. The session handles those messages after the read, in order.
    pub(super) async fn during<T>(
        &mut self,
        read: impl Future<Output = T>,
        (sub, left): (u32, &Left),
        releases: bool,
    ) -> T {
        /// The session's task can also be dropped with the read.
        struct Dropped<'a>(&'a Left);
        impl Drop for Dropped<'_> {
            fn drop(&mut self) {
                self.0.set();
            }
        }
        let _dropped = Dropped(left);
        tokio::pin!(read);
        let mut open = true;
        let mut room = HELD_BYTES.saturating_sub(self.held.iter().map(Bytes::len).sum());
        loop {
            tokio::select! {
                biased;
                result = &mut read => return result,
                message = self.mailbox.recv(), if open && room > 0 && self.held.len() < HELD => {
                    let Some(message) = message else {
                        open = false;
                        left.set();
                        continue;
                    };
                    let ends = match message.get(5) {
                        Some(&session::RELEASE) => releases,
                        Some(&UNSUBSCRIBE) => matches!(
                            ClientMessage::decode_scoped(&message),
                            Ok((ClientMessage::Unsubscribe(m), ..)) if m.sub_id == sub
                        ),
                        _ => false,
                    };
                    if ends {
                        left.set();
                    }
                    room = room.saturating_sub(message.len());
                    self.held.push_back(message);
                }
            }
        }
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
        let (sender, mailbox) = mpsc::channel(arriving.len().max(1));
        let mut inbox = Inbox::new(mailbox, None, false);
        let left = Left::default();
        for message in arriving {
            sender.send(message.clone()).await.unwrap();
        }
        let read = async {
            while sender.capacity() < sender.max_capacity() {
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
    async fn a_closed_connection_and_a_dropped_session_end_a_read() {
        let (sender, mailbox) = mpsc::channel(32);
        let mut inbox = Inbox::new(mailbox, None, false);
        let left = Left::default();
        drop(sender);
        let read = async {
            while !left.is_set() {
                tokio::task::yield_now().await;
            }
        };
        inbox.during(read, (7, &left), false).await;
        assert!(inbox.recv().await.is_none());

        let (_sender, mailbox) = mpsc::channel(32);
        let mut inbox = Inbox::new(mailbox, None, false);
        let left = Left::default();
        let read = inbox.during(std::future::pending::<()>(), (7, &left), false);
        assert!(tokio::time::timeout(Duration::ZERO, read).await.is_err());
        assert!(left.is_set());
    }
}
