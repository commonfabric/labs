//! Incremental link release for a recipient's checked window (VIEW-92).

use super::*;

/// Directory-side resolution of an authenticated recipient's destinations.
/// The caller invalidates affected sessions on a target or authority change.
pub trait LinkResolver: Send + Sync {
    fn inside(&self, actor: ActingSession, handle: [u8; 32]) -> Option<String>;
}

type ReleasedRows = BTreeMap<Id, (views::Row, views::Row)>;

/// Retains checked destinations for a single subscription.
#[derive(Default)]
pub struct LinkWindow {
    recipient: Option<ActingSession>,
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
        resolver: Option<&dyn LinkResolver>,
        image: &mut views::Image,
        targets: &mut BTreeSet<Target>,
    ) {
        self.release_checked(
            plan,
            actor,
            resolver.map(|resolver| move |handle| resolver.inside(actor, handle)),
            image,
            targets,
        );
    }

    pub(crate) fn release_checked(
        &mut self,
        plan: &ExecutablePlan,
        actor: ActingSession,
        resolver: Option<impl Fn([u8; 32]) -> Option<String>>,
        image: &mut views::Image,
        targets: &mut BTreeSet<Target>,
    ) {
        let mut previous = std::mem::take(&mut self.rows);
        if self.recipient.replace(actor) != Some(actor) || resolver.is_none() {
            previous.clear();
        }
        let viewer = crate::auth::did(&actor.principal.0);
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
                views::release_links(plan, &viewer, &mut delta, |handle| {
                    resolver.as_ref()?(handle)
                });
                *row = delta.remove(&slot).unwrap().rows.pop().unwrap();
                next.insert(row.id, (raw, row.clone()));
            }
            if resolver.is_some() {
                self.rows.insert(slot, (output.existence.clone(), next));
            }
        }
    }

    /// The addresses of the rows and instances to which the links lead that the
    /// page draws in the views of `holds`. Only the server knows them.
    pub(crate) fn addresses(&self, holds: &holds::Holds) -> views::Links {
        let computed = self
            .rows
            .iter()
            .filter(|((view, _), _)| holds.contains(*view));
        let rows = computed.flat_map(|(_, (_, rows))| rows.values());
        rows.flat_map(|(raw, shown)| {
            raw.fields.iter().filter_map(|(field, raw)| {
                let (Some(Stored::Ref(id)), Some(Stored::Opaque(address))) =
                    (&raw.value, &shown.fields.get(field)?.value)
                else {
                    return None;
                };
                let address = String::from_utf8(address.clone()).ok()?;
                (!address.is_empty()).then_some((Id::from_bytes(*id), address))
            })
        })
        .collect()
    }
}

impl ExecSpaceCore {
    /// Installs the host's authority checks for projection.
    pub fn set_link_resolver(&mut self, resolver: Arc<dyn LinkResolver>) {
        self.bindings.links = Some(resolver);
        for peer in self.bindings.peers.values_mut() {
            for demand in peer.demand.values_mut() {
                demand.links = Default::default();
            }
        }
    }
}
