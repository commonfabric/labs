//! Bounded stage payloads for the authenticated transport. The first occurrence
//! of each label defines a message-local slot, including its exact deadlines.

use std::collections::HashMap;

use commonfabric_core_kernel::{
    Atom, CommandCapture, ExchangeUnit, ExternalIngest, IngestKind, IntegrityAtom, Label,
    PinnedSource, RuntimeEnvironment, UNKNOWN_LABEL_BYTES, UnknownAtom,
};
use commonfabric_core_store::schema::{key::Kind, packed::Layout};

use super::*;
use crate::mirror::{Delta, Dependency, Edit, Lease, RepairRequest};
use Failure::Refusal;

const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_COUNT: usize = 65536;
const ATOM_LIMIT: Failure = Failure::Limit("an unknown atom of a label has more than 512 bytes");
const LABEL_LIMIT: Failure =
    Failure::Limit("the unknown atoms of a label have more than 16,384 bytes");

fn within_limit(label: &FactoredLabel) -> Outcome<()> {
    if label.unknown_bytes() > UNKNOWN_LABEL_BYTES {
        return Err(LABEL_LIMIT);
    }
    Ok(())
}

#[derive(Default)]
struct Writer {
    bytes: Vec<u8>,
    labels: HashMap<Evidence, u32>,
}

struct Reader<'a> {
    bytes: &'a [u8],
    labels: Vec<Evidence>,
}

impl Writer {
    fn put(&mut self, bytes: &[u8]) -> Outcome<()> {
        if bytes.len() > MAX_BYTES - self.bytes.len() {
            return Err(Refusal);
        }
        self.bytes.extend(bytes);
        Ok(())
    }

    fn count(&mut self, n: usize) -> Outcome<()> {
        if n > MAX_COUNT {
            return Err(Refusal);
        }
        (n as u32).write(self)
    }

    fn blob(&mut self, bytes: &[u8]) -> Outcome<()> {
        u32::try_from(bytes.len())
            .map_err(|_| Refusal)?
            .write(self)?;
        self.put(bytes)
    }
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Outcome<&'a [u8]> {
        let (value, rest) = self.bytes.split_at_checked(n).ok_or(Refusal)?;
        self.bytes = rest;
        Ok(value)
    }

    fn count(&mut self) -> Outcome<usize> {
        let n = u32::read(self)? as usize;
        if n > MAX_COUNT || n > self.bytes.len() {
            return Err(Refusal);
        }
        Ok(n)
    }

    fn blob(&mut self) -> Outcome<&'a [u8]> {
        let n = u32::read(self)?;
        self.take(n as usize)
    }
}

trait Wire: Sized {
    fn write(&self, w: &mut Writer) -> Outcome<()>;
    fn read(r: &mut Reader<'_>) -> Outcome<Self>;
}

macro_rules! frame {
    ($ty:ty,$magic:expr) => {
        impl $ty {
            /// Encodes a canonical payload independently of any transport framing.
            pub fn encode(&self) -> Outcome<Vec<u8>> {
                let mut w = Writer::default();
                w.put($magic)?;
                self.write(&mut w)?;
                Ok(w.bytes)
            }

            /// Rejects trailing bytes, duplicate keys and noncanonical dictionaries.
            pub fn decode(bytes: &[u8]) -> Outcome<Self> {
                if bytes.len() > MAX_BYTES {
                    return Err(Refusal);
                }
                let mut r = Reader {
                    bytes: bytes.strip_prefix($magic).ok_or(Refusal)?,
                    labels: vec![],
                };
                let result = Self::read(&mut r)?;
                if !r.bytes.is_empty() || result.encode()? != bytes {
                    return Err(Refusal);
                }
                Ok(result)
            }
        }
    };
}

frame!(RemoteStageRequest, b"CRRQ\x01");
frame!(RemoteStageResponse, b"CRRS\x01");

frame!(Lease, b"CRLS\x01");
frame!(Delta<Lease>, b"CRDL\x01");
frame!(RepairRequest, b"CRRP\x01");

macro_rules! record {
    ($ty:ty, $($field:ident),+) => {
        impl Wire for $ty {
            fn write(&self, w: &mut Writer) -> Outcome<()> {
                $(self.$field.write(w)?;)+
                Ok(())
            }

            fn read(r: &mut Reader<'_>) -> Outcome<Self> {
                Ok(Self { $($field: Wire::read(r)?),+ })
            }
        }
    };
}

record!(
    Lease,
    id,
    source_space,
    generation,
    grantee,
    resource,
    grant,
    projection,
    ceiling,
    issued_at_ms,
    expires_at_ms,
    skew_allowance_ms,
    position
);
record!(Delta<Lease>, lease, from, labels, edits);
record!(Dependency, source_space, generation, mirror_position);
record!(
    CommandCapture,
    kernel_name,
    subject,
    surface,
    event_id,
    value_digest
);
record!(RepairRequest, previous, lease, projection, after, through);

impl Wire for Edit {
    fn write(&self, w: &mut Writer) -> Outcome<()> {
        match self {
            Self::Put { at, row } => {
                w.put(&[0])?;
                w.count(*at)?;
                row.write(w)
            }
            Self::Remove(id) => {
                w.put(&[1])?;
                id.write(w)
            }
        }
    }

    fn read(r: &mut Reader<'_>) -> Outcome<Self> {
        match u8::read(r)? {
            0 => {
                let at = u32::read(r)? as usize;
                Ok(Self::Put {
                    at,
                    row: Box::new(RemoteRow::read(r)?),
                })
            }
            1 => Ok(Self::Remove(Id::read(r)?)),
            _ => Err(Refusal),
        }
    }
}

record!(
    RemoteStageRequest,
    source_space,
    generation,
    export_view,
    parameters,
    projected_fields,
    window,
    viewer_clearance
);
record!(
    RemoteStageResponse,
    source_space,
    generation,
    resource,
    projection,
    viewer_clearance,
    source_position,
    labels,
    rows
);
record!(
    RemoteRow, id, owner, issuer, header, label, references, fields
);
record!(RemoteField, value, labels, references, wrapped);
record!(Label, confidentiality, integrity);
record!(PinnedSource, url, commit_sha);

macro_rules! numbers {
    ($($ty:ty),+) => {$(
        impl Wire for $ty {
            fn write(&self, w: &mut Writer) -> Outcome<()> {
                w.put(&self.to_le_bytes())
            }

            fn read(r: &mut Reader<'_>) -> Outcome<Self> {
                let bytes = r.take(size_of::<Self>())?;
                Ok(Self::from_le_bytes(bytes.try_into().map_err(|_| Refusal)?))
            }
        }
    )+};
}

numbers!(u8, u32, u64);

macro_rules! ids {
    ($($ty:ty),+) => {$(
        impl Wire for $ty {
            fn write(&self, w: &mut Writer) -> Outcome<()> {
                self.0.write(w)
            }

            fn read(r: &mut Reader<'_>) -> Outcome<Self> {
                Ok(Self(Wire::read(r)?))
            }
        }
    )+};
}

ids!(ViewId, ParameterId, RelationId, FieldId);

impl Wire for Id {
    fn write(&self, w: &mut Writer) -> Outcome<()> {
        w.put(self.as_bytes())
    }
    fn read(r: &mut Reader<'_>) -> Outcome<Self> {
        Ok(Self::from_bytes(Wire::read(r)?))
    }
}

impl Wire for Key {
    fn write(&self, w: &mut Writer) -> Outcome<()> {
        w.put(self)
    }
    fn read(r: &mut Reader<'_>) -> Outcome<Self> {
        r.take(32)?.try_into().map_err(|_| Refusal)
    }
}

impl Wire for bool {
    fn write(&self, w: &mut Writer) -> Outcome<()> {
        u8::from(*self).write(w)
    }
    fn read(r: &mut Reader<'_>) -> Outcome<Self> {
        match u8::read(r)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Refusal),
        }
    }
}

impl Wire for String {
    fn write(&self, w: &mut Writer) -> Outcome<()> {
        w.blob(self.as_bytes())
    }
    fn read(r: &mut Reader<'_>) -> Outcome<Self> {
        String::from_utf8(r.blob()?.to_vec()).map_err(|_| Refusal)
    }
}

impl<T: Wire> Wire for Option<T> {
    fn write(&self, w: &mut Writer) -> Outcome<()> {
        self.is_some().write(w)?;
        if let Some(value) = self {
            value.write(w)?;
        }
        Ok(())
    }
    fn read(r: &mut Reader<'_>) -> Outcome<Self> {
        bool::read(r)?.then(|| T::read(r)).transpose()
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn write(&self, w: &mut Writer) -> Outcome<()> {
        w.count(self.len())?;
        self.iter().try_for_each(|item| item.write(w))
    }
    fn read(r: &mut Reader<'_>) -> Outcome<Self> {
        (0..r.count()?).map(|_| T::read(r)).collect()
    }
}

impl<K: Wire + Ord, V: Wire> Wire for BTreeMap<K, V> {
    fn write(&self, w: &mut Writer) -> Outcome<()> {
        w.count(self.len())?;
        for (key, value) in self {
            key.write(w)?;
            value.write(w)?;
        }
        Ok(())
    }
    fn read(r: &mut Reader<'_>) -> Outcome<Self> {
        (0..r.count()?)
            .map(|_| Ok((K::read(r)?, V::read(r)?)))
            .collect()
    }
}

impl Wire for BTreeSet<FieldId> {
    fn write(&self, w: &mut Writer) -> Outcome<()> {
        w.count(self.len())?;
        self.iter().try_for_each(|id| id.write(w))
    }
    fn read(r: &mut Reader<'_>) -> Outcome<Self> {
        (0..r.count()?).map(|_| FieldId::read(r)).collect()
    }
}

// One fixed packed record delegates all durable value tags to the store codec.
fn layout() -> Layout {
    Layout::new(1, [(0, Kind::Compound)].into_iter().collect())
}

impl Wire for Stored {
    fn write(&self, w: &mut Writer) -> Outcome<()> {
        let record = Stored::Record([(0, self.clone())].into());
        w.blob(
            &layout()
                .encode(&[(0, record)].into_iter().collect(), |_| None)
                .map_err(|_| Refusal)?,
        )
    }
    fn read(r: &mut Reader<'_>) -> Outcome<Self> {
        let mut values = layout().decode(r.blob()?, |_| None).map_err(|_| Refusal)?;
        let Some(Stored::Record(mut record)) = values.remove(&0) else {
            return Err(Refusal);
        };
        record.remove(&0).ok_or(Refusal)
    }
}

impl<const N: usize> Wire for [Evidence; N] {
    fn write(&self, w: &mut Writer) -> Outcome<()> {
        self.iter().try_for_each(|label| label.write(w))
    }
    fn read(r: &mut Reader<'_>) -> Outcome<Self> {
        (0..N)
            .map(|_| Evidence::read(r))
            .collect::<Outcome<Vec<_>>>()?
            .try_into()
            .map_err(|_| Refusal)
    }
}

impl Wire for Evidence {
    fn write(&self, w: &mut Writer) -> Outcome<()> {
        if let Some(&slot) = w.labels.get(self) {
            return slot.write(w);
        }
        within_limit(self)?;
        let slot = w.labels.len();
        w.count(slot)?;
        w.labels.insert(self.clone(), slot as u32);
        self.confidentiality().to_vec().write(w)?;
        self.integrity().to_vec().write(w)?;
        w.count(self.exchange_units().len())?;
        for unit in self.exchange_units() {
            for part in unit.components() {
                part.to_vec().write(w)?;
            }
        }
        Ok(())
    }
    fn read(r: &mut Reader<'_>) -> Outcome<Self> {
        let slot = u32::read(r)? as usize;
        if slot == r.labels.len() && slot <= MAX_COUNT {
            let plain = Label::read(r)?;
            let mut units = Vec::new();
            for _ in 0..r.count()? {
                units.push(
                    ExchangeUnit::new(Wire::read(r)?, Wire::read(r)?, Wire::read(r)?)
                        .map_err(|_| Refusal)?,
                );
            }
            let label = FactoredLabel::new(plain, units).map_err(|_| Refusal)?;
            within_limit(&label)?;
            r.labels.push(Arc::new(label));
        }
        r.labels.get(slot).cloned().ok_or(Refusal)
    }
}

macro_rules! variants {
    ($ty:ty, $($tag:literal => $name:ident { $($field:ident),+ }),+) => {
        impl Wire for $ty {
            fn write(&self, w: &mut Writer) -> Outcome<()> {
                match self {
                    $(Self::$name { $($field),+ } => {
                        w.put(&[$tag])?;
                        $($field.write(w)?;)+
                    }),+
                }
                Ok(())
            }

            fn read(r: &mut Reader<'_>) -> Outcome<Self> {
                match u8::read(r)? {
                    $($tag => Ok(Self::$name { $($field: Wire::read(r)?),+ }),)+
                    _ => Err(Refusal),
                }
            }
        }
    };
}

variants!(RuntimeEnvironment,
    0 => Local { device_id, platform, app_id, attestation },
    1 => Confidential { tee, provider, image_hash, attestation },
    2 => Server { operator, image_hash, attestation }
);

// RULING-PENDING(LABEL-102)
variants!(ExternalIngest,
    0 => Channel { channel, audience, received_at, value_digest },
    1 => Fetch { kind, pinned_source, received_at, value_digest },
    2 => UrlFetch { url, final_url, received_at, value_digest },
    3 => Tool { skill, endpoint, audience, received_at, value_digest }
);

impl Wire for IngestKind {
    fn write(&self, w: &mut Writer) -> Outcome<()> {
        match self {
            Self::Fetch => w.put(&[0]),
        }
    }
    fn read(r: &mut Reader<'_>) -> Outcome<Self> {
        match u8::read(r)? {
            0 => Ok(Self::Fetch),
            _ => Err(Refusal),
        }
    }
}

impl Wire for Atom {
    fn write(&self, w: &mut Writer) -> Outcome<()> {
        match self {
            Self::Redacted { .. }
            | Self::ModulePolicy(_)
            | Self::SpaceReader { .. }
            | Self::CustodySeal => Err(Refusal),
            Self::User(x) => {
                w.put(&[0])?;
                x.write(w)
            }
            Self::Service(x) => {
                w.put(&[1])?;
                x.write(w)
            }
            Self::DisplayableToUser(x) => {
                w.put(&[2])?;
                x.write(w)
            }
            Self::Expires(x) => {
                w.put(&[3])?;
                x.write(w)
            }
            Self::Ttl(x) => {
                w.put(&[4])?;
                x.write(w)
            }
            Self::Runtime { environment } => {
                w.put(&[5])?;
                environment.write(w)
            }
            Self::Space(x) => {
                w.put(&[6])?;
                x.write(w)
            }
            Self::Unknown(atom) => {
                w.put(&[8])?;
                w.blob(atom.name().as_bytes())?;
                w.blob(atom.body())
            }
        }
    }
    fn read(r: &mut Reader<'_>) -> Outcome<Self> {
        Ok(match u8::read(r)? {
            0 => Self::User(Wire::read(r)?),
            1 => Self::Service(Wire::read(r)?),
            2 => Self::DisplayableToUser(Wire::read(r)?),
            3 => Self::Expires(Wire::read(r)?),
            4 => Self::Ttl(Wire::read(r)?),
            5 => Self::Runtime {
                environment: Wire::read(r)?,
            },
            6 => Self::Space(Wire::read(r)?),
            8 => {
                let atom = UnknownAtom::new(Wire::read(r)?, r.blob()?.to_vec());
                Self::Unknown(Box::new(atom.ok_or(ATOM_LIMIT)?))
            }
            _ => return Err(Refusal),
        })
    }
}

fn remote_ingest(ingest: &ExternalIngest) -> Outcome<()> {
    if matches!(ingest, ExternalIngest::Channel { channel, value_digest, .. }
        if channel == crate::runtime::DIRECT_EVENT || value_digest.is_empty())
    {
        return Err(Refusal);
    }
    Ok(())
}

impl Wire for IntegrityAtom {
    fn write(&self, w: &mut Writer) -> Outcome<()> {
        match self {
            // RULING-PENDING(LABEL-101) Local invocation evidence stays local.
            #[cfg(not(target_arch = "wasm32"))]
            Self::PromptSlotInfluence(_) => Err(Refusal),
            Self::TransformedBy(_) => Err(Refusal),
            Self::PolicyCertified {
                policy_id,
                enforcer,
            } => {
                w.put(&[0])?;
                policy_id.write(w)?;
                enforcer.write(w)
            }
            Self::AuthoredBy { sender, message_id } => {
                w.put(&[1])?;
                sender.write(w)?;
                message_id.write(w)
            }
            Self::ExternalIngest(x) => {
                remote_ingest(x)?;
                w.put(&[2])?;
                x.write(w)
            }
            Self::RuntimeImage { image_hash } => {
                w.put(&[3])?;
                image_hash.write(w)
            }
            Self::RepresentsPrincipal { subject } => {
                w.put(&[4])?;
                subject.write(w)
            }
            Self::AuthoredFor {
                principal,
                delegate,
            } => {
                w.put(&[5])?;
                principal.write(w)?;
                delegate.write(w)
            }
            Self::PromptSlotBound(capture) => {
                w.put(&[6])?;
                capture.write(w)
            }
        }
    }
    fn read(r: &mut Reader<'_>) -> Outcome<Self> {
        Ok(match u8::read(r)? {
            0 => Self::PolicyCertified {
                policy_id: Wire::read(r)?,
                enforcer: Wire::read(r)?,
            },
            1 => Self::AuthoredBy {
                sender: Wire::read(r)?,
                message_id: Wire::read(r)?,
            },
            2 => {
                let ingest = Wire::read(r)?;
                remote_ingest(&ingest)?;
                Self::ExternalIngest(ingest)
            }
            3 => Self::RuntimeImage {
                image_hash: Wire::read(r)?,
            },
            4 => Self::RepresentsPrincipal {
                subject: Wire::read(r)?,
            },
            5 => Self::AuthoredFor {
                principal: Wire::read(r)?,
                delegate: Wire::read(r)?,
            },
            6 => Self::PromptSlotBound(Box::new(Wire::read(r)?)),
            _ => return Err(Refusal),
        })
    }
}

#[test]
fn local_control_markers_cannot_travel_as_ingest_evidence() {
    use crate::runtime::{DIRECT_EVENT, direct_event};
    let mut labels = LabelDictionary::new();
    let mut label = client::supplied_label("did:alice".into());
    let authored = label.integrity.clone();
    label.integrity.push(direct_event("did:alice".into()));
    let handle = labels.intern(label).unwrap();
    assert_eq!(resolve(&labels, &handle).unwrap().integrity(), authored);
    for (channel, digest, accepted) in [
        (DIRECT_EVENT, "", false),
        (DIRECT_EVENT, "digest", false),
        ("upload", "", false),
        ("upload", "digest", true),
    ] {
        let ingest = ExternalIngest::Channel {
            channel: channel.into(),
            audience: "did:alice".into(),
            received_at: String::new(),
            value_digest: digest.into(),
        };
        let mut writer = Writer::default();
        writer.put(&[2]).unwrap();
        ingest.write(&mut writer).unwrap();
        let mut reader = Reader {
            bytes: &writer.bytes,
            labels: vec![],
        };
        assert_eq!(IntegrityAtom::read(&mut reader).is_ok(), accepted);
        assert_eq!(
            IntegrityAtom::ExternalIngest(ingest)
                .write(&mut Writer::default())
                .is_ok(),
            accepted
        );
    }
}

#[test]
fn every_claim_that_may_travel_arrives_unchanged() {
    let text = || String::from("text");
    let ingest = [
        ExternalIngest::Fetch {
            kind: IngestKind::Fetch,
            pinned_source: PinnedSource {
                url: text(),
                commit_sha: text(),
            },
            received_at: text(),
            value_digest: text(),
        },
        ExternalIngest::UrlFetch {
            url: text(),
            final_url: text(),
            received_at: text(),
            value_digest: text(),
        },
    ];
    let mut integrity: Vec<_> = ingest.map(IntegrityAtom::ExternalIngest).into();
    integrity.extend([
        IntegrityAtom::PolicyCertified {
            policy_id: text(),
            enforcer: Some(Atom::Service(text())),
        },
        IntegrityAtom::AuthoredBy {
            sender: "did:alice".into(),
            message_id: Some(text()),
        },
        IntegrityAtom::AuthoredFor {
            principal: "did:alice".into(),
            delegate: "did:agent".into(),
        },
        IntegrityAtom::RepresentsPrincipal {
            subject: "did:alice".into(),
        },
        IntegrityAtom::RuntimeImage { image_hash: text() },
        IntegrityAtom::PromptSlotBound(Box::new(CommandCapture {
            kernel_name: "did:server".into(),
            subject: "did:alice".into(),
            surface: text(),
            event_id: text(),
            value_digest: [1; 32],
        })),
    ]);
    let readers = [
        Atom::User("did:alice".into()),
        Atom::Service(text()),
        Atom::DisplayableToUser("did:bob".into()),
        Atom::Expires(7),
        Atom::Ttl(9),
        Atom::Runtime {
            environment: RuntimeEnvironment::Server {
                operator: text(),
                image_hash: None,
                attestation: Some(text()),
            },
        },
        Atom::Space([4; 32]),
        Atom::Unknown(Box::new(UnknownAtom::new(text(), vec![0, 255]).unwrap())),
    ];
    let label = Label {
        confidentiality: readers.map(|atom| vec![atom]).into(),
        integrity,
    };
    let clause = |name: &str| vec![vec![Atom::User(name.into())]];
    let unit = ExchangeUnit::new(clause("did:alice"), clause("did:bob"), vec![]).unwrap();
    let sent = Arc::new(FactoredLabel::new(label.clone(), vec![unit]).unwrap());
    assert_eq!(sent.integrity().len(), label.integrity.len());

    let mut writer = Writer::default();
    sent.write(&mut writer).unwrap();
    let mut reader = Reader {
        bytes: &writer.bytes,
        labels: vec![],
    };
    assert_eq!(Evidence::read(&mut reader), Ok(sent));
    assert!(reader.bytes.is_empty());
}

#[test]
fn a_label_with_too_many_bytes_of_unknown_atoms_is_refused() {
    let atom = |n: usize| {
        let name = format!("{n:02}");
        Atom::Unknown(Box::new(UnknownAtom::new(name, vec![7; 510]).unwrap()))
    };
    let label = |atoms: usize| -> Evidence {
        let label = Label {
            confidentiality: (0..atoms).map(|n| vec![atom(n)]).collect(),
            ..Label::default()
        };
        Arc::new(FactoredLabel::try_from(label).unwrap())
    };
    let send = |label: &Evidence| {
        let mut w = Writer::default();
        label.write(&mut w).map(|()| w.bytes)
    };
    fn read<T: Wire>(bytes: &[u8]) -> Outcome<T> {
        T::read(&mut Reader {
            bytes,
            labels: vec![],
        })
    }

    let largest = label(32);
    let bytes = send(&largest).unwrap();
    assert_eq!(read::<Evidence>(&bytes).unwrap(), largest);
    assert_eq!(send(&label(33)), Err(LABEL_LIMIT));

    // A server that does not keep the limit sends the same form with one more.
    let mut w = Writer::default();
    0u32.write(&mut w).unwrap();
    label(33).confidentiality().to_vec().write(&mut w).unwrap();
    for _ in 0..2 {
        w.count(0).unwrap();
    }
    assert_eq!(read::<Evidence>(&w.bytes), Err(LABEL_LIMIT));

    let mut w = Writer::default();
    w.put(&[8]).unwrap();
    w.blob(b"name").unwrap();
    w.blob(&[7; 509]).unwrap();
    assert_eq!(read::<Atom>(&w.bytes), Err(ATOM_LIMIT));
}

#[test]
fn a_claim_that_only_its_own_server_can_check_does_not_travel() {
    for atom in [
        Atom::CustodySeal,
        Atom::Redacted { digest: [1; 32] },
        Atom::SpaceReader {
            space: [1; 32],
            principal: "did:alice".into(),
        },
    ] {
        assert_eq!(atom.write(&mut Writer::default()), Err(Refusal));
    }
}

#[test]
fn an_unknown_claim_is_refused() {
    fn refused<T: Wire>() -> bool {
        let mut reader = Reader {
            bytes: &[255],
            labels: vec![],
        };
        T::read(&mut reader).is_err()
    }
    assert!(refused::<Atom>());
    assert!(refused::<IntegrityAtom>());
    assert!(refused::<IngestKind>());
    assert!(refused::<ExternalIngest>());
}
