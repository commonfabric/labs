//! A first view follows the same resolution, description and subscription
//! path as a client issuing each request after receiving the preceding reply.

use commonfabric_core_abi::{
    describe::{Describe, Described, ExportKind},
    resolve::{Kind, Resolved, ResolvedMessage},
};
use commonfabric_core_ir::plan::UiTarget;

use super::{Bytes, Closing, mpsc};
use crate::protocol::{ClientMessage, SubscribeMessage, ViewWindow};

enum Awaiting {
    Resolution,
    Description(Describe, Kind),
}

/// Holds the client mailbox behind the opening reads. This keeps other
/// requests from supplying the reply that determines the next read.
pub(super) struct Inbox {
    pub(super) mailbox: mpsc::Receiver<Bytes>,
    next: Option<Bytes>,
    awaiting: Option<Awaiting>,
    /// Whether the browser draws the changes that a first view can carry.
    draws: bool,
}

impl Inbox {
    pub(super) fn new(mailbox: mpsc::Receiver<Bytes>, first: Option<Bytes>, draws: bool) -> Self {
        Self {
            mailbox,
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
