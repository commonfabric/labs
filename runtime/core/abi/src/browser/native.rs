//! The native host owns a single core. Each renderer sees only its mount's
//! paint commands. Events remain inside the host until the client signs them.

use super::*;
use crate::ReviewTerms;
use commonfabric_core_exec::render::{Change, Command, RenderBatch};

/// An event resolved by the core under an authenticated mount. The root may
/// differ from the target of a nested or projected control.
pub struct MountedEvent {
    subscription: u32,
    root: ([u8; 32], PlanHash),
    preview: bool,
    created_at: f64,
    bytes: Vec<u8>,
    review: Option<ReviewTerms>,
}

impl MountedEvent {
    pub fn subscription(&self) -> u32 {
        self.subscription
    }

    pub fn root(&self) -> ([u8; 32], PlanHash) {
        self.root
    }

    pub fn is_preview(&self) -> bool {
        self.preview
    }

    pub fn review(&self) -> Option<&ReviewTerms> {
        self.review.as_ref()
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

fn paint(
    mut batch: RenderBatch,
    mut children: Vec<Command>,
) -> std::result::Result<Option<Vec<u8>>, Refusal> {
    if batch.templates.is_empty() && batch.changes.is_empty() && children.is_empty() {
        return Ok(None);
    }
    // A refusal may mark a control, but event identifiers stay in the core.
    for change in batch
        .changes
        .iter_mut()
        .chain(children.iter_mut().filter_map(|command| match command {
            Command::Render(change) => Some(change),
            _ => None,
        }))
    {
        if let Change::Refused { event } = change {
            *event = None;
        }
    }
    encode_reply(|| {
        let mut output = Writer::success();
        render::commands(&mut output, &batch, &children)?;
        Ok(output)
    })
    .map(|w| Some(w.finish()))
}

enum Intent<'a> {
    Ordinary,
    Preview,
    Confirmed(&'a MountedEvent, u64),
}

impl Core {
    pub fn native_archive(&self, id: u32) -> Option<([u8; 32], Vec<u8>)> {
        self.browser.archive_mount(id)
    }

    pub fn native_held(&self, root: [u8; 32]) -> Option<Vec<[u8; 32]>> {
        self.browser.held_imports(root)
    }

    pub fn native_stage(
        &mut self,
        id: u32,
        root: [u8; 32],
        archive: crate::VerifiedArchive,
        owner: &std::sync::Arc<()>,
    ) -> Option<Vec<[u8; 32]>> {
        self.browser.stage_archive(id, root, archive, owner)
    }

    /// Returns only the verified instructions for a text-only output hold.
    pub fn native_passive(&self, id: u32) -> Option<crate::PassiveView> {
        self.browser.passive_view(id)
    }

    /// Applies an authenticated engine delivery. Session controls and
    /// acknowledgments belong to the transport.
    pub fn native_deliver(&mut self, bytes: &[u8]) -> Result<()> {
        let (tag, _) = Reader::message(bytes)?;
        if !matches!(tag, 4..=7 | 0x14 | 0x25 | 0x36 | 0x44 | 0x55) {
            return Err(Error::Encoding);
        }
        // A native page always starts empty, even if the server supplied
        // bootstrap commands for a browser that adopts its first paint.
        self.deliver_message(bytes, false).map(|_| ())
    }

    /// Emits only this page's commands, including any nested mounts.
    pub fn native_tick(&mut self, id: u32, now_ms: f64) -> Result<Option<Vec<u8>>> {
        self.browser
            .tick_for_with(now_ms, Some(id), |batch| paint(batch.roots, batch.children))
            .map_err(refusal)
    }

    /// Keeps event identifiers inside the native host while a display is pending.
    pub fn native_pending(&self, subscription: u32, id: &[u8]) -> bool {
        self.browser.has_pending_event(subscription, id)
    }

    pub fn native_retire(&mut self, id: u32) {
        self.browser.retire_scope(id);
    }

    /// Resolves the same control without publishing predictions or consuming
    /// the event. A preview can be compared with a subsequent submission.
    pub fn native_preview(
        &mut self,
        id: u32,
        now_ms: f64,
        bytes: &[u8],
    ) -> Result<(Option<Vec<u8>>, Option<MountedEvent>)> {
        self.resolve_native(id, now_ms, bytes, Intent::Preview)
    }

    /// The host supplies both the subscription and clock out of band.
    pub fn native_gesture(
        &mut self,
        id: u32,
        now_ms: f64,
        bytes: &[u8],
    ) -> Result<(Option<Vec<u8>>, Option<MountedEvent>)> {
        self.resolve_native(id, now_ms, bytes, Intent::Ordinary)
    }

    /// A native confirmation applies only to the same disclosure and
    /// invocation. Recheck both before publishing any prediction.
    /// Evaluate visibility at the same wall time as the paint. Only the
    /// signed event uses the host's estimate of deployment time.
    pub fn native_confirmed(
        &mut self,
        id: u32,
        now_ms: f64,
        gesture_ms: u64,
        bytes: &[u8],
        preview: &MountedEvent,
    ) -> Result<(Option<Vec<u8>>, Option<MountedEvent>)> {
        if gesture_ms > (1 << 53) - 1 {
            return Err(Error::Encoding);
        }
        self.resolve_native(id, now_ms, bytes, Intent::Confirmed(preview, gesture_ms))
    }

    fn resolve_native(
        &mut self,
        id: u32,
        now_ms: f64,
        bytes: &[u8],
        intent: Intent<'_>,
    ) -> Result<(Option<Vec<u8>>, Option<MountedEvent>)> {
        let root = self.browser.mounted_root(id).ok_or(Error::Handle)?;
        let gesture = read_gesture(Reader::new(bytes)?)?;
        let review = self.browser.review_terms(id, &gesture);
        let preview = matches!(intent, Intent::Preview);
        match (&intent, &review) {
            (Intent::Ordinary, None) | (Intent::Preview, Some(_)) => {}
            (Intent::Confirmed(prior, _), Some(_))
                if prior.is_preview()
                    && prior.subscription == id
                    && prior.root == root
                    && prior.review == review => {}
            _ => return Err(Error::Label),
        }
        self.browser
            .gesture_for_with(gesture, now_ms, Some(id), preview, |result| {
                if result.event.is_none() && review.is_some() {
                    return Err(Refusal::Refused);
                }
                let event = result
                    .event
                    .map(|mut event| {
                        if event.subscription != id {
                            return Err(Refusal::Refused);
                        }
                        if let Intent::Confirmed(prior, gesture_ms) = intent {
                            event.created_at = prior.created_at;
                            if event_message(&event).map_err(|_| Refusal::InvalidInput)?
                                != prior.bytes
                            {
                                return Err(Refusal::Refused);
                            }
                            event.created_at = gesture_ms as f64;
                        }
                        Ok(MountedEvent {
                            created_at: event.created_at,
                            subscription: id,
                            root,
                            preview,
                            review,
                            bytes: event_message(&event).map_err(|_| Refusal::InvalidInput)?,
                        })
                    })
                    .transpose()?;
                let commands = if preview {
                    None
                } else {
                    paint(result.render, result.children)?
                };
                Ok((commands, event))
            })
            .map_err(refusal)
    }
}
