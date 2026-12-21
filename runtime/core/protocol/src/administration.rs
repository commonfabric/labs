//! Optional administration fields on CRAB requests and replies (LIFE-63..70).
//! The base source result remains a refusal for a check, so an older reader
//! cannot mistake a preview for a durable installation.

use crate::{
    describe::DESCRIBE,
    payload::{
        count, list, optional,
        source::{Diagnostic, diagnostic, string, write_diagnostics, write_string},
    },
    resolve::RESOLVE,
    wire::{Reader, Writer},
};

pub const BRANCH: u8 = 6;
const LOCK_EDITS: u8 = 14;
const GUESTS: u8 = 15;
const CHECK_NOTICES: u8 = 17;

/// A missing destination retires the name and reserves its ID.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LockEdit {
    pub section: String,
    pub name: String,
    pub rename_to: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Condition {
    First,
    ExpectedRevision(u64),
    ExpectedPlan([u8; 32]),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Options {
    pub branch: Option<u64>,
    pub condition: Option<Condition>,
    pub edits: Vec<LockEdit>,
    pub check: bool,
    pub client_event_id: Option<Vec<u8>>,
    pub revision: Option<u64>,
    pub bundle_id: Option<[u8; 32]>,
    pub report: Option<Report>,
    pub guests: Vec<String>,
    /// Only a successful preview uses this field. An install carries
    /// diagnostics in its accepted result.
    pub check_notices: Vec<Diagnostic>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Report {
    pub plan_hash: Option<[u8; 32]>,
    pub refusal: Option<String>,
    pub changes: Vec<String>,
}

impl Options {
    /// A refusal with these fields describes a successful check with no install.
    pub fn checked(&self) -> bool {
        self.check
            && self
                .report
                .as_ref()
                .is_some_and(|r| r.refusal.is_none() && r.plan_hash.is_some())
    }

    pub(crate) fn write(&self, kind: u8, mut w: Writer) -> Option<Vec<u8>> {
        let mut fields = Vec::new();
        if let Some(branch) = self.branch {
            fields.push((BRANCH, branch.to_le_bytes().to_vec()));
        }
        if let Some(c) = self.condition {
            fields.push((
                7,
                match c {
                    Condition::First => vec![0],
                    Condition::ExpectedRevision(n) => [&[1][..], &n.to_le_bytes()].concat(),
                    Condition::ExpectedPlan(h) => [&[2][..], &h].concat(),
                },
            ));
        }
        if self.check {
            fields.push((8, vec![1]));
        }
        if let Some(id) = &self.client_event_id {
            fields.push((9, id.clone()));
        }
        if let Some(n) = self.revision {
            fields.push((10, n.to_le_bytes().to_vec()));
        }
        if let Some(h) = self.bundle_id {
            fields.push((11, h.to_vec()));
        }
        if let Some(report) = &self.report {
            let mut v = Writer::payload();
            v.byte(report.plan_hash.is_some().into()).ok()?;
            if let Some(h) = report.plan_hash {
                v.bytes(&h).ok()?;
            }
            v.text(
                &report
                    .refusal
                    .as_deref()
                    .unwrap_or_default()
                    .encode_utf16()
                    .collect::<Vec<_>>(),
            )
            .ok()?;
            v.len(report.changes.len()).ok()?;
            for change in &report.changes {
                v.text(&change.encode_utf16().collect::<Vec<_>>()).ok()?;
            }
            fields.push((12, v.finish()));
        }
        if !self.edits.is_empty() {
            let mut v = Writer::payload();
            count(&mut v, self.edits.len()).ok()?;
            for edit in &self.edits {
                write_string(&mut v, &edit.section).ok()?;
                write_string(&mut v, &edit.name).ok()?;
                v.byte(edit.rename_to.is_some().into()).ok()?;
                if let Some(to) = &edit.rename_to {
                    write_string(&mut v, to).ok()?;
                }
            }
            fields.push((LOCK_EDITS, v.finish()));
        }
        if !self.guests.is_empty() {
            let mut v = Writer::payload();
            count(&mut v, self.guests.len()).ok()?;
            for guest in &self.guests {
                write_string(&mut v, guest).ok()?;
            }
            fields.push((GUESTS, v.finish()));
        }
        if !self.check_notices.is_empty() {
            let mut v = Writer::payload();
            write_diagnostics(&mut v, &self.check_notices).ok()?;
            fields.push((CHECK_NOTICES, v.finish()));
        }
        w.len(fields.len()).ok()?;
        for (tag, bytes) in fields {
            if !valid(kind, tag)
                || (tag == 9 && !(16..=crate::MAX_IDENTIFIER_BYTES).contains(&bytes.len()))
            {
                return None;
            }
            w.byte(tag).ok()?;
            w.len(bytes.len()).ok()?;
            w.bytes(&bytes).ok()?;
        }
        Some(w.finish_fields())
    }

    pub(crate) fn read(kind: u8, mut r: Reader<'_>) -> Option<Self> {
        let mut out = Self::default();
        let mut seen = 0u32;
        for _ in 0..r.count(65536, 5).ok()? {
            let tag = r.byte().ok()?;
            let size = r.u32().ok()? as usize;
            let b = r.take(size).ok()?;
            if !valid(kind, tag) {
                continue;
            }
            if seen & (1 << tag) != 0 {
                return None;
            }
            seen |= 1 << tag;
            match tag {
                BRANCH => out.branch = Some(u64::from_le_bytes(b.try_into().ok()?)),
                7 => {
                    out.condition = Some(match b {
                        [0] => Condition::First,
                        [1, rest @ ..] => {
                            Condition::ExpectedRevision(u64::from_le_bytes(rest.try_into().ok()?))
                        }
                        [2, rest @ ..] => Condition::ExpectedPlan(rest.try_into().ok()?),
                        _ => return None,
                    })
                }
                8 => {
                    out.check = match b {
                        [0] => false,
                        [1] => true,
                        _ => return None,
                    }
                }
                9 if (16..=crate::MAX_IDENTIFIER_BYTES).contains(&size) => {
                    out.client_event_id = Some(b.to_vec())
                }
                10 => out.revision = Some(u64::from_le_bytes(b.try_into().ok()?)),
                11 => out.bundle_id = Some(b.try_into().ok()?),
                GUESTS => {
                    let mut v = Reader::payload(b);
                    out.guests = list(&mut v, string).ok()?;
                    if out.guests.is_empty() {
                        return None;
                    }
                    v.finish().ok()?;
                }
                CHECK_NOTICES => {
                    let mut v = Reader::payload(b);
                    out.check_notices = list(&mut v, diagnostic).ok()?;
                    if out.check_notices.is_empty() {
                        return None;
                    }
                    v.finish().ok()?;
                }
                LOCK_EDITS => {
                    let mut v = Reader::payload(b);
                    out.edits = list(&mut v, |r| {
                        Ok(LockEdit {
                            section: string(r)?,
                            name: string(r)?,
                            rename_to: optional(r, string)?,
                        })
                    })
                    .ok()?;
                    if out.edits.is_empty() {
                        return None;
                    }
                    v.finish().ok()?;
                }
                12 => {
                    let mut v = Reader::payload(b);
                    let plan_hash = match v.byte().ok()? {
                        0 => None,
                        1 => Some(v.fixed().ok()?),
                        _ => return None,
                    };
                    let text = |r: &mut Reader<'_>| {
                        String::from_utf16(&crate::wire::text(r.text_bytes().ok()?)).ok()
                    };
                    let refusal = text(&mut v)?;
                    let mut changes = vec![];
                    for _ in 0..v.count(65536, 4).ok()? {
                        changes.push(text(&mut v)?);
                    }
                    v.finish().ok()?;
                    out.report = Some(Report {
                        plan_hash,
                        refusal: (!refusal.is_empty()).then_some(refusal),
                        changes,
                    });
                }
                _ => return None,
            }
        }
        r.finish().ok()?;
        Some(out)
    }
}

fn valid(kind: u8, tag: u8) -> bool {
    matches!(
        (kind, tag),
        (DESCRIBE | RESOLVE, BRANCH)
            | (8, 6..=9 | LOCK_EDITS)
            | (10, 8..=12 | GUESTS | CHECK_NOTICES)
            | (11, 10)
    )
}

/// Extracts the branch from a tagged describe or resolve request.
pub fn branch(bytes: &[u8]) -> Option<Option<u64>> {
    let (kind @ (DESCRIBE | RESOLVE), r) = Reader::message(bytes).ok()? else {
        return None;
    };
    Some(Options::read(kind, r)?.branch)
}

/// Appends a branch to a canonical describe or resolve request.
pub fn on_branch(mut bytes: Vec<u8>, id: u64) -> Option<Vec<u8>> {
    if branch(&bytes)?.is_some() {
        return None;
    }
    let count = u32::from_le_bytes(bytes.get(10..14)?.try_into().ok()?);
    bytes[10..14].copy_from_slice(&count.checked_add(1)?.to_le_bytes());
    bytes.push(BRANCH);
    bytes.extend(8u32.to_le_bytes());
    bytes.extend(id.to_le_bytes());
    let len = (bytes.len() - 10) as u32;
    bytes[6..10].copy_from_slice(&len.to_le_bytes());
    (bytes.len() <= crate::MAX_FRAME_BYTES).then_some(bytes)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::{
        source::SourceMessage,
        space::{invitation_arguments, space_verb},
    };

    fn bytes(v: &serde_json::Value) -> Vec<u8> {
        let s = v.as_str().unwrap();
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn shared_administration_vectors() {
        let corpus: serde_json::Value =
            serde_json::from_str(include_str!("../../abi/vectors/messages.json")).unwrap();
        let v = &corpus["administration"];
        let mut options = vec![];
        for vector in v["frames"].as_array().unwrap() {
            let data = bytes(vector);
            let (frame, o) = SourceMessage::decode_with(&data).unwrap();
            assert_eq!(frame.encode_with(&o).unwrap(), data);
            options.push(o);
        }
        assert_eq!(options[0].condition, Some(Condition::First));
        assert_eq!(options[1].condition, Some(Condition::ExpectedRevision(9)));
        assert!(options[1].check);
        assert_eq!(options[1].branch, Some(42));
        assert_eq!(options[2].condition, Some(Condition::ExpectedPlan([8; 32])));
        assert_eq!(options[3].revision, Some(10));
        assert_eq!(options[4].report.as_ref().unwrap().changes, ["field π"]);
        assert_eq!(
            options[5].edits,
            [
                LockEdit {
                    section: "fields/42".into(),
                    name: "profile".into(),
                    rename_to: Some("principal".into())
                },
                LockEdit {
                    section: "exports".into(),
                    name: "output:π".into(),
                    rename_to: None
                },
            ]
        );
        assert!(options[6].checked());
        assert_eq!(
            options[6].check_notices,
            [Diagnostic {
                file: "a.ts".into(),
                line: 12,
                column: 4,
                rule: "D18".into(),
                severity: crate::source::Severity::Notice,
                message: "Mixed π".into(),
            }]
        );
        for vector in v["invalid"].as_array().unwrap() {
            assert!(SourceMessage::decode_with(&bytes(vector)).is_none());
        }
        let args = bytes(&v["invite"]);
        let commonfabric_core_store::schema::admin::SpaceVerb::Invite(invite) =
            space_verb(5, &args).unwrap()
        else {
            panic!("Expected invite")
        };
        assert_eq!((invite.space_name, invite.inviter_name), (None, None));
        assert_eq!(invite.args_digest().as_slice(), bytes(&v["inviteDigest"]));
        let named = bytes(&v["namedInvite"]);
        let commonfabric_core_store::schema::admin::SpaceVerb::Invite(terms) =
            space_verb(5, &named).unwrap()
        else {
            panic!("Expected named invite")
        };
        assert_eq!(
            (terms.space_name, terms.inviter_name),
            (Some("Café"), Some("Renée"))
        );
        assert_eq!(
            terms.args_digest().as_slice(),
            bytes(&v["namedInviteDigest"])
        );
        for (space_name, inviter_name) in [(Some(""), None), (None, Some("Renée"))] {
            use commonfabric_core_store::schema::admin::{Invite, SpaceVerb};
            let partial = SpaceVerb::Invite(Invite {
                space_name,
                inviter_name,
                ..invite
            });
            let wire = invitation_arguments(partial).unwrap();
            assert_eq!(space_verb(5, &wire), Some(partial));
            assert_ne!(partial.args_digest(), invite.args_digest());
        }
        let mut invalid = named;
        *invalid.last_mut().unwrap() = 0xff;
        assert!(space_verb(5, &invalid).is_none());
        assert_eq!(
            invitation_arguments(space_verb(5, &args).unwrap()).unwrap(),
            args
        );
    }
}
