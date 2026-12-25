//! A first view follows the same resolution, description and subscription
//! path as a client issuing each request after receiving the preceding reply.

use commonfabric_core_abi::{
    describe::{Describe, Described, ExportKind},
    resolve::{Kind, Resolve, Resolved, ResolvedMessage},
};
use commonfabric_core_ir::plan::UiTarget;

use super::{Bytes, Closing, mpsc};
use crate::protocol::{ReadOptions, SubscribeMessage, ViewWindow, request_time};

enum Awaiting {
    Resolution,
    Description(Describe, Kind),
}

/// The view that an opening session asks for.
pub(crate) struct First {
    /// Resolves its address.
    request: Bytes,

    /// The device's time in the opening message (CLIENT-68).
    sent_at_ms: Option<u64>,
}

impl First {
    /// Reads the address and the device's time from the fields of an `open`.
    /// Returns nothing if one of them is malformed.
    pub(super) fn new(address: &[u8], time: Option<&[u8]>) -> Option<Self> {
        Some(Self {
            request: Resolve::first_view(address)?.into(),
            sent_at_ms: time.map(request_time).transpose().ok()?,
        })
    }
}

/// Holds the client mailbox behind the opening reads. This keeps other
/// requests from supplying the reply that determines the next read.
pub(super) struct Inbox {
    pub(super) mailbox: mpsc::Receiver<Bytes>,
    next: Option<Bytes>,
    awaiting: Option<Awaiting>,
    sent_at_ms: Option<u64>,
}

impl Inbox {
    pub(super) fn new(mailbox: mpsc::Receiver<Bytes>, first: Option<First>) -> Self {
        Self {
            mailbox,
            awaiting: first.as_ref().map(|_| Awaiting::Resolution),
            sent_at_ms: first.as_ref().and_then(|first| first.sent_at_ms),
            next: first.map(|first| first.request),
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
        self.mailbox.recv().await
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
            let request = SubscribeMessage {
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
                include_changes: false,
                session_values: vec![],
            };
            let options = ReadOptions {
                sent_at_ms: self.sent_at_ms,
                ..Default::default()
            };
            let request = request.encode_read(&options);
            self.next = Some(request.map_err(|_| Closing::Restart)?.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ClientMessage;
    use commonfabric_core_abi::describe::Export;
    use commonfabric_core_ir::plan::{LineageId, PlanHash, WorkCounts};

    /// The subscription that the server makes for a page that states `time`.
    async fn subscribed(time: Option<&[u8]>) -> (ClientMessage, ReadOptions) {
        let (_requests, mailbox) = mpsc::channel(1);
        let first = First::new(b"cf://example.com/~root", time).unwrap();
        let mut inbox = Inbox::new(mailbox, Some(first));
        inbox.recv().await.unwrap();
        let (lineage, plan) = (LineageId([1; 32]), PlanHash([2; 32]));
        inbox
            .resolved(&ResolvedMessage {
                seq: 1,
                request_id: 1,
                result: Resolved::Found {
                    kind: Kind::Instance { lineage, plan },
                    space: [3; 32],
                    entity: [4; 32],
                    canonical: String::new(),
                },
            })
            .unwrap();
        inbox.recv().await.unwrap();
        inbox
            .described(&Described {
                origins: None,
                existence: None,
                seq: 2,
                request_id: 2,
                lineage,
                plan_hash: plan,
                system: false,
                exports: vec![Export {
                    id: 5,
                    name: UiTarget::WEB.into(),
                    kind: ExportKind::View,
                    description: None,
                    parameters: vec![],
                    rows: None,
                    event: None,
                    result: None,
                    effects: vec![],
                    requirements: vec![],
                    work: WorkCounts {
                        rows_returned: false,
                        changes_since_read: false,
                        relations_scanned: Default::default(),
                        reference_hops: 0,
                        other_spaces: 0,
                        first_result_round_trips: 1,
                    },
                    needs_person: false,
                    callable: None,
                }],
                indexes: vec![],
            })
            .unwrap();
        ClientMessage::decode_read(&inbox.recv().await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn the_first_view_is_subscribed_with_the_time_of_the_page() {
        let time = 1_766_600_000_000_u64;
        let (request, options) = subscribed(Some(&time.to_le_bytes())).await;
        assert!(matches!(request, ClientMessage::Subscribe(m) if m.view == 5));
        assert_eq!(options.sent_at_ms, Some(time));
        assert_eq!(subscribed(None).await.1.sent_at_ms, None);
    }
}
