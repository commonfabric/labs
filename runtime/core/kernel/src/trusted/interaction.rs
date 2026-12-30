//! Pure CLIENT-65 and CLIENT-112 checks. Hosts supply SHA-256 and the
//! authenticated slot's IDENT-1 verifier, including in the bare Wasm build.

pub type Digest = [u8; 32];
pub type Hash = fn(&[u8]) -> Digest;

/// Canonical ABI fields keyed by the template's binding identifier.
pub struct Binding<'a> {
    pub name: &'a [u8],
    pub value: &'a [u8],
    pub label: &'a [u8],
    pub provenance: &'a [u8],
    pub threshold: &'a [u8],
}

fn blob(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u32).to_le_bytes());
    out.extend(bytes);
}

fn canonical(bindings: &[Binding<'_>], labeled: bool) -> Option<Vec<u8>> {
    let mut sorted: Vec<_> = bindings.iter().collect();
    sorted.sort_unstable_by_key(|b| b.name);
    if sorted.windows(2).any(|p| p[0].name == p[1].name) {
        return None;
    }
    let mut bytes = (sorted.len() as u32).to_le_bytes().to_vec();
    for b in sorted {
        blob(&mut bytes, b.name);
        blob(&mut bytes, b.value);
        if labeled {
            blob(&mut bytes, b.label);
            blob(&mut bytes, b.provenance);
            blob(&mut bytes, b.threshold);
        }
    }
    Some(bytes)
}

/// Canonical CLIENT-72 render slice retained alongside the authenticated invocation.
pub fn snapshot_bytes(bindings: &[Binding<'_>]) -> Option<Vec<u8>> {
    canonical(bindings, true)
}

pub fn snapshot_digest(bindings: &[Binding<'_>], hash: Hash) -> Option<Digest> {
    Some(hash(&snapshot_bytes(bindings)?))
}
pub fn discloses_digest(bindings: &[Binding<'_>], hash: Hash) -> Option<Digest> {
    Some(hash(&canonical(bindings, false)?))
}

/// The canonical terms shown to a person. Invitation terms include only the
/// digest of the secret. The caller supplies the authenticated space.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Act {
    pub space: Digest,
    pub verb: u32,
    pub terms: Vec<u8>,
}

impl Act {
    fn append(&self, out: &mut Vec<u8>) {
        out.extend(self.space);
        out.extend(self.verb.to_le_bytes());
        blob(out, &self.terms);
    }
}

/// A session signature covers these fields together with the event stamp.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SignedAct {
    pub act: Act,
    pub surface: u8,
    pub until_ms: u64,
}

pub const ACT_LIFETIME_MS: u64 = 86_400_000;

/// The space supplies the current role and authenticates the session. A
/// membership intent covers one exact change (§3.6.3).
pub fn permits(change: &Act, owner: bool, shown: &[Act]) -> Result<(), ActRefusal> {
    if !owner {
        return Err(ActRefusal::Role);
    }
    if !shown.contains(change) {
        return Err(ActRefusal::Evidence);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActRefusal {
    Role,
    Evidence,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Review {
    pub template_hash: Digest,
    pub action_node: u32,
    pub path: Vec<u8>,
    pub instance_handle: Vec<u8>,
    pub row_handle: Vec<u8>,
    pub rendered_positions: Vec<u8>,
    pub render_seq: u64,
    pub snapshot_digest: Digest,
    pub discloses_digest: Digest,
    pub inputs_digest: Digest,
    pub acts: Vec<Act>,
}

impl Review {
    pub fn payload(&self) -> Vec<u8> {
        let mut out = self.template_hash.to_vec();
        out.extend(self.action_node.to_le_bytes());
        for field in [
            &self.path,
            &self.instance_handle,
            &self.row_handle,
            &self.rendered_positions,
        ] {
            blob(&mut out, field);
        }
        out.extend(self.render_seq.to_be_bytes());
        out.extend(self.snapshot_digest);
        out.extend(self.discloses_digest);
        out.extend(self.inputs_digest);
        if !self.acts.is_empty() {
            out.extend((self.acts.len() as u32).to_le_bytes());
        }
        for act in &self.acts {
            act.append(&mut out);
        }
        out
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Invalid,
    StaleRender,
}

/// Confirmed delivery and signed handles resolved against the event target.
pub struct Delivery<'a> {
    pub expected: &'a Review,
    pub rendered_at_ms: u64,

    /// Until when the action can commit (CLIENT-68).
    pub valid_until_ms: u64,

    pub acts_for: bool,
}

impl Delivery<'_> {
    pub fn check(
        &self,
        review: &Review,
        now_ms: u64,
        current: &[Binding<'_>],
        hash: Hash,
    ) -> Result<(), Refusal> {
        if self.acts_for || self.expected != review || now_ms < self.rendered_at_ms {
            return Err(Refusal::Invalid);
        }
        // SPEC-PENDING https://github.com/commonfabric/specs/pull/177
        if now_ms > self.valid_until_ms {
            return Err(Refusal::StaleRender);
        }
        if snapshot_digest(current, hash) != Some(review.snapshot_digest)
            || discloses_digest(current, hash) != Some(review.discloses_digest)
        {
            return Err(Refusal::Invalid);
        }
        Ok(())
    }
}

pub struct Stamp<'a> {
    pub anchor: Digest,
    pub space_digest: Digest,
    pub client_event_id: &'a [u8],
    pub event_seq: u64,
    pub created_at_ms: u64,
}

impl Stamp<'_> {
    fn start(&self, domain: &[u8]) -> Vec<u8> {
        [domain, &self.anchor, &self.space_digest].concat()
    }

    fn append(&self, out: &mut Vec<u8>) {
        blob(out, self.client_event_id);
        out.extend(self.event_seq.to_be_bytes());
        out.extend(self.created_at_ms.to_be_bytes());
    }

    /// Signs a space verb for a session without the signed-acts feature.
    pub fn space_confirmation(
        &self,
        verb: u32,
        args_digest: Digest,
        surface: u8,
    ) -> Option<Vec<u8>> {
        if !(1..=3).contains(&surface) {
            return None;
        }
        let mut out = self.start(b"cf-space-gesture-v2\0");
        out.extend(verb.to_le_bytes());
        out.extend(args_digest);
        self.append(&mut out);
        out.push(surface);
        Some(out)
    }

    pub fn space_gesture(&self, signed: &SignedAct, args_digest: Digest) -> Option<Vec<u8>> {
        if !(1..=3).contains(&signed.surface)
            || signed.until_ms != self.created_at_ms.checked_add(ACT_LIFETIME_MS)?
        {
            return None;
        }
        let mut out = self.start(b"cf-space-gesture-v3\0");
        signed.act.append(&mut out);
        out.extend(args_digest);
        self.append(&mut out);
        out.push(signed.surface);
        out.extend(signed.until_ms.to_le_bytes());
        Some(out)
    }

    pub fn event(&self, fields: EventFields<'_>, kind: Evidence<'_>) -> Vec<u8> {
        let domain: &[u8] = match kind {
            Evidence::Ordinary => b"cf-event-v2\0",
            Evidence::Reviewed(_) => b"cf-gesture-v2\0",
            Evidence::Guest(_) => b"cf-guest-event-v2\0",
        };
        let mut out = self.start(domain);
        out.extend(fields.branch);
        out.extend(fields.target);
        out.extend(fields.plan_hash);
        self.append(&mut out);
        out.extend(fields.ordering_and_seal);
        out.extend(fields.data_digest);
        match kind {
            Evidence::Ordinary => (),
            Evidence::Reviewed(r) => out.extend(r.payload()),
            Evidence::Guest(label) => blob(&mut out, label),
        }
        out
    }

    pub fn save(&self, branch: &[u8], bundle_digest: Digest, condition: &[u8]) -> Vec<u8> {
        let mut out = self.start(b"cf-save-v2\0");
        out.extend(branch);
        self.append(&mut out);
        out.extend(bundle_digest);
        out.extend(condition);
        out
    }
}

/// Variable-width fields are the canonical ABI encodings of the named tuples.
pub struct EventFields<'a> {
    pub branch: &'a [u8],
    pub target: &'a [u8],
    pub plan_hash: Digest,
    pub ordering_and_seal: &'a [u8],
    pub data_digest: Digest,
}

pub enum Evidence<'a> {
    Ordinary,
    Reviewed(&'a Review),
    Guest(&'a [u8]),
}

/// Authenticated session context supplied independently of the interaction.
pub struct Verifier {
    pub slot: u16,
    pub anchor: Digest,
    pub space_digest: Digest,
}

impl Verifier {
    /// Checks a locally reconstructed transcript before invoking the host's
    /// pure ML-DSA-65 verifier for the authenticated key.
    pub fn verify(
        &self,
        slot: u16,
        payload: &[u8],
        signature: &[u8],
        verify_raw: impl FnOnce(&[u8], &[u8]) -> bool,
    ) -> bool {
        let Some(end) = payload.iter().position(|b| *b == 0) else {
            return false;
        };
        let domain = &payload[..end];
        let body = &payload[end + 1..];
        matches!(
            domain,
            b"cf-event-v2"
                | b"cf-guest-event-v2"
                | b"cf-gesture-v2"
                | b"cf-space-gesture-v2"
                | b"cf-space-gesture-v3"
                | b"cf-save-v2"
                | b"cf-batch-sig-v2"
        ) && slot == self.slot
            && signature.len() == 3309
            && body.starts_with(&self.anchor)
            && body[32..].starts_with(&self.space_digest)
            && verify_raw(payload, signature)
    }
}

#[test]
fn permitted_act_names_the_exact_change_and_needs_the_current_owner() {
    let act = Act {
        space: [1; 32],
        verb: 1,
        terms: vec![3, 4],
    };
    let mut other = act.clone();
    other.terms[1] = 5;
    let shown = [other, act.clone()];
    assert_eq!(permits(&act, true, &shown), Ok(()));
    assert_eq!(permits(&act, false, &shown), Err(ActRefusal::Role));
    assert_eq!(permits(&act, true, &[]), Err(ActRefusal::Evidence));
    for change in [
        Act {
            space: [2; 32],
            ..act.clone()
        },
        Act {
            verb: 2,
            ..act.clone()
        },
        Act {
            terms: vec![4, 4],
            ..act.clone()
        },
        Act {
            terms: vec![3, 6],
            ..act.clone()
        },
    ] {
        assert_eq!(permits(&change, true, &shown), Err(ActRefusal::Evidence));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_has_one_snapshot_for_any_order_of_distinct_bindings() {
        let binding = |name, label| Binding {
            name,
            value: b"order bread",
            label,
            provenance: b"author",
            threshold: b"one",
        };
        let original = snapshot_bytes(&[binding(b"item", b"a"), binding(b"note", b"b")]).unwrap();
        let swapped = snapshot_bytes(&[binding(b"note", b"b"), binding(b"item", b"a")]).unwrap();
        assert_eq!(swapped, original);

        let relabeled = snapshot_bytes(&[binding(b"item", b"b"), binding(b"note", b"b")]).unwrap();
        assert_ne!(relabeled, original);
        assert!(snapshot_bytes(&[binding(b"item", b"a"), binding(b"item", b"b")]).is_none());
    }
}
