//! Resolves editor controls against directory-owned browser subscriptions.

use super::{InstancePlan, Live, Peer, Ui};
use crate::{
    exec_core::{Cursor, EditorProjection, Stream},
    protocol::EventMessage,
    queue::editors::Recipient,
    session::{ActingSession, SessionId},
};
use commonfabric_core_abi::collaborative::{Delivery, EDIT, Editor, Submission};
use commonfabric_core_ir::plan::InputId;

impl Recipient for Peer {
    type Key = [u8; 32];
    fn key(&self) -> Self::Key {
        self.id
    }
    fn actor(&self) -> ActingSession {
        // Only the public presence record uses a short session identifier.
        ActingSession {
            id: SessionId(u64::from_le_bytes(*self.id.first_chunk().unwrap())),
            principal: self.session.principal,
        }
    }
    fn closed(&self) -> bool {
        self.closed.is_cancelled()
    }
    fn deliver_editor(&self, delivery: Delivery) {
        if let Some(bytes) = delivery.encode() {
            self.send(bytes)
        } else {
            self.closed.cancel()
        }
    }
}

impl Live {
    fn mounted_editor(
        &self,
        peer: &Peer,
        editor: Editor,
    ) -> Option<([u8; 32], InstancePlan, InputId)> {
        let demand = self
            .subscribers
            .get(&peer.id)?
            .demands
            .get(&editor.sub_id)?;
        let read = demand.application.as_ref()?;
        if demand.branch.is_some()
            || !read.is_browser()
            || read.slot.0 != editor.view
            || !peer.engine
            || peer.session.acts_for
            || !peer.verified.unrestricted()
            || peer.verified.live(crate::lifecycle::now()).is_err()
        {
            return None;
        }
        let mut plan = read.current(self, peer, None)?;
        let input = *plan
            .plan
            .interface
            .text_editors
            .get(&read.slot)?
            .get(&commonfabric_core_ir::plan::HoleId(editor.hole))?;
        plan.ui = Some(Ui::load(self.core.store(), &plan.plan, read.instance())?);
        Some((read.instance(), plan, input))
    }

    pub(in crate::directory) fn editor_submission(
        &self,
        peer: &Peer,
        m: &EventMessage,
    ) -> Option<(Submission, InputId)> {
        if m.handler != EDIT
            || m.evidence.is_some()
            || m.owning_row.is_some()
            || !m.dependencies.is_empty()
            || !m.session_values.is_empty()
        {
            return None;
        }
        let submission = Submission::decode(&m.arguments)?;
        let (instance, plan, input) = self.mounted_editor(peer, submission.editor)?;
        (m.instance == instance && m.plan == Some(plan.hash.0)).then_some((submission, input))
    }

    pub(in crate::directory) fn refresh_editors(&mut self) {
        let mut editors = std::mem::take(&mut self.editors);
        editors.refresh_with(|peer, editor, cursor| self.directory_stream(peer, editor, cursor));
        self.editors = editors;
    }

    fn directory_stream(
        &mut self,
        peer: &Peer,
        editor: Editor,
        cursor: Cursor<'_>,
    ) -> Option<Stream> {
        let (instance, installed, input) = self.mounted_editor(peer, editor)?;
        let mut image = self.projection(peer, instance, &installed, false)?;
        let (_, viewer) = image
            .policy
            .session(&image.session, 0, &image.labels)
            .ok()?;
        EditorProjection {
            labels: &image.classes,
            world: &image.world,
            dictionary: &mut image.labels,
            viewer: &viewer,
            plan: &installed.plan,
            instance,
            hash: installed.hash,
            principal: peer.session.principal,
            generation: self.generation,
            auth: Some(&peer.verified),
        }
        .read(
            self.reader.get_mut(),
            input,
            editor,
            cursor,
            |s, generation, key| self.application.receipts.editor_event(s, generation, key),
        )
        .ok()
    }
}
