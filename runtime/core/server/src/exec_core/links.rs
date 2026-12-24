//! Incremental link release for a recipient's checked window (VIEW-92).

use super::*;

/// Directory-side resolution of an authenticated recipient's destinations.
/// The caller invalidates affected sessions on a target or authority change.
pub trait LinkResolver: Send + Sync {
    fn inside(&self, actor: ActingSession, handle: [u8; 32]) -> Option<String>;
    fn outside(&self, url: &str) -> bool;
}

type ReleasedRows = BTreeMap<Id, (views::Row, views::Row)>;

/// Retains checked destinations for a single subscription.
#[derive(Default)]
pub struct LinkWindow {
    recipient: Option<(ActingSession, bool)>,
    // Store both sides of the release check. A replacement with equal bytes
    // but different provenance must pass through the kernel again.
    rows: BTreeMap<views::Slot, (Label, ReleasedRows)>,
}

impl LinkWindow {
    /// Checks changed destinations after projection and before encoding.
    pub fn release(
        &mut self,
        plan: &ExecutablePlan,
        actor: ActingSession,
        public_space: bool,
        resolver: Option<&dyn LinkResolver>,
        image: &mut views::Image,
        targets: &mut BTreeSet<Target>,
    ) {
        self.release_checked(
            plan,
            actor,
            public_space,
            resolver.is_some().then_some((
                |handle| resolver?.inside(actor, handle),
                |url: &str| resolver.is_some_and(|r| r.outside(url)),
            )),
            image,
            targets,
        );
    }

    pub(super) fn release_checked(
        &mut self,
        plan: &ExecutablePlan,
        actor: ActingSession,
        public_space: bool,
        resolver: Option<(impl Fn([u8; 32]) -> Option<String>, impl Fn(&str) -> bool)>,
        image: &mut views::Image,
        targets: &mut BTreeSet<Target>,
    ) {
        let mut previous = std::mem::take(&mut self.rows);
        let recipient = Some((actor, public_space));
        if self.recipient != recipient || resolver.is_none() {
            previous.clear();
        }
        self.recipient = recipient;
        let follower = Follower {
            viewer: &crate::auth::did(&actor.principal.0),
            public_space,
        };
        for (&slot, output) in image {
            let fields = plan
                .templates
                .values()
                .filter(|t| t.view == slot.0)
                .flat_map(|t| t.holes.values())
                .filter(|h| matches!(h.sink, SinkClass::InsideLink | SinkClass::OutsideLink))
                .map(|h| h.field.0)
                .collect::<BTreeSet<_>>();
            if fields.is_empty() {
                continue;
            }
            let mut old = previous
                .remove(&slot)
                .filter(|(label, _)| label == &output.existence)
                .map(|(_, rows)| rows)
                .unwrap_or_default();
            let mut next = BTreeMap::new();
            for row in &mut output.rows {
                for field in &fields {
                    if let Some(Stored::Ref(id)) =
                        row.fields.get(field).and_then(|f| f.value.as_ref())
                    {
                        targets.insert(Target::Handle(*id));
                    }
                }
                if let Some((raw, shown)) = old.remove(&row.id)
                    && raw == *row
                {
                    *row = shown.clone();
                    next.insert(row.id, (raw, shown));
                    continue;
                }
                let raw = row.clone();
                let mut delta = views::Output::default();
                delta.existence = output.existence.clone();
                delta.rows.push(raw.clone());
                let mut delta = views::Image::from([(slot, delta)]);
                views::release_links(
                    plan,
                    follower,
                    &mut delta,
                    |handle| (resolver.as_ref()?.0)(handle),
                    |url| resolver.as_ref().is_some_and(|r| (r.1)(url)),
                );
                *row = delta.remove(&slot).unwrap().rows.pop().unwrap();
                next.insert(row.id, (raw, row.clone()));
            }
            if resolver.is_some() {
                self.rows.insert(slot, (output.existence.clone(), next));
            }
        }
    }
}

impl ExecSpaceCore {
    /// Installs the host's authority and URL checks for projection.
    pub fn set_link_resolver(&mut self, resolver: Arc<dyn LinkResolver>) {
        self.bindings.links = Some(resolver);
        for peer in self.bindings.peers.values_mut() {
            for demand in peer.demand.values_mut() {
                demand.links = Default::default();
            }
        }
    }
}
