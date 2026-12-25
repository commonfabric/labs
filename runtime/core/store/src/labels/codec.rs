//! Canonical encodings for the four label metadata tables.

use std::{collections::BTreeMap, io::Cursor};

use commonfabric_core_ir::plan::{
    ExecutablePlan, Header, PolicyDef, ProfileHash, decode_executable_located, encode_executable,
};
use commonfabric_core_kernel::{
    Atom, Clause, Confidentiality, FactoredLabel, IntegrityAtom, Label,
};
use rmp::{Marker, decode::RmpRead};
use serde::{Deserialize, Serialize};

use super::{
    DecodeError, Error, PolicyKey, Result,
    class::{Class, Exchange, factored},
    plane::{GrantRecord, ReplayError},
};

const VERSION: u8 = 1;

/// The two atom families share one durable ID namespace.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum StoredAtom {
    Confidentiality(Atom),
    Integrity(IntegrityAtom),
}

#[derive(Clone, Copy)]
pub(super) struct Record<'a> {
    pub table: &'static str,
    pub id: i64,
    pub bytes: &'a [u8],
}

impl Record<'_> {
    pub fn error(self, offset: usize, check: &'static str) -> Error {
        DecodeError {
            table: self.table,
            id: self.id,
            offset,
            check,
            field: None,
            detail: None,
            plan_check: None,
        }
        .into()
    }

    fn field_error(
        self,
        offset: usize,
        check: &'static str,
        field: String,
        detail: Option<String>,
    ) -> Error {
        DecodeError {
            table: self.table,
            id: self.id,
            offset,
            check,
            field: Some(field),
            detail,
            plan_check: None,
        }
        .into()
    }

    /// A decoded value must encode to the same bytes, including field order.
    fn check_canonical(self, encoded: &[u8], check: &'static str) -> Result<()> {
        if self.bytes == encoded {
            return Ok(());
        }
        self.mismatch(encoded, check)
    }

    /// As `check_canonical`, for a label. The atoms of a later version have
    /// another place in its order, so only the length has to agree. Decoding adds
    /// no atom, and a label is shorter without one that it removes.
    fn check_label(self, encoded: &[u8], check: &'static str) -> Result<()> {
        if self.bytes.len() == encoded.len() {
            return Ok(());
        }
        self.mismatch(encoded, check)
    }

    fn mismatch(self, encoded: &[u8], check: &'static str) -> Result<()> {
        let offset = self
            .bytes
            .iter()
            .zip(encoded)
            .position(|(stored, canonical)| stored != canonical)
            .unwrap_or(self.bytes.len().min(encoded.len()));
        Err(self.error(offset, check))
    }
}

fn invalid_atom(atom: &StoredAtom) -> Option<&'static str> {
    match atom {
        StoredAtom::Confidentiality(Atom::SpaceReader { .. }) => {
            return Some("access evidence in a stored label");
        }
        StoredAtom::Confidentiality(Atom::ModulePolicy(reference))
            if reference.symbol.is_empty()
                || reference.module == [0; 32]
                || reference.digest == [0; 32] =>
        {
            return Some("invalid module policy reference");
        }
        StoredAtom::Integrity(IntegrityAtom::TransformedBy(witness))
            if witness.operations().is_empty()
                || witness.operations().len()
                    > commonfabric_core_kernel::INPUT_WITNESS_MAX_DEPTH + 1
                || witness.operations().iter().any(|op| {
                    matches!(op,commonfabric_core_kernel::Operation::Verified{code_hash,operation}
                    if operation.is_empty() || *code_hash == [0;32])
                }) =>
        {
            return Some("invalid transformation witness");
        }
        _ => {}
    }
    None
}

pub(super) fn encode_atom(atom: &StoredAtom) -> Result<Vec<u8>> {
    if let Some(reason) = invalid_atom(atom) {
        return Err(Error::Write(reason));
    }
    match atom {
        StoredAtom::Confidentiality(atom) => encode_tagged(0, atom),
        StoredAtom::Integrity(atom) => encode_tagged(1, atom),
    }
}

pub(super) fn decode_atom(record: Record<'_>) -> Result<StoredAtom> {
    let mut reader = Reader::new(record)?;
    let atom = match reader.byte()? {
        0 => StoredAtom::Confidentiality(reader.payload("confidentiality atom")?),
        1 => StoredAtom::Integrity(reader.payload("integrity atom")?),
        _ => return Err(record.error(1, "unknown atom tag")),
    };
    if matches!(atom, StoredAtom::Confidentiality(Atom::Expires(time)) if time != 0) {
        return Err(record.error(2, "absolute deadline in a class atom"));
    }
    if let Some(reason) = invalid_atom(&atom) {
        return Err(record.error(2, reason));
    }
    record.check_canonical(&encode_atom(&atom)?, "noncanonical atom encoding")?;
    Ok(atom)
}

pub(super) fn encode_class(
    class: &Class,
    mut atom_id: impl FnMut(StoredAtom) -> Result<u32>,
) -> Result<Vec<u8>> {
    let mut bytes = vec![VERSION];
    write_clauses(&mut bytes, class.label.confidentiality(), &mut atom_id)?;
    write_count(&mut bytes, class.label.integrity().len())?;
    for atom in class.label.integrity() {
        bytes.extend(atom_id(StoredAtom::Integrity(atom.clone()))?.to_le_bytes());
    }
    write_count(&mut bytes, class.label.exchange_units().len())?;
    for exchange in class.label.exchange_units() {
        for clauses in exchange.components() {
            write_clauses(&mut bytes, clauses, &mut atom_id)?;
        }
    }
    Ok(bytes)
}

pub(super) fn decode_class(
    record: Record<'_>,
    atoms: &[StoredAtom],
    atom_ids: &BTreeMap<StoredAtom, u32>,
) -> Result<Class> {
    let mut reader = Reader::new(record)?;
    let confidentiality = reader.clauses(atoms)?;
    let integrity = reader.sequence(4, |reader| {
        let start = reader.offset;
        match reader.atom(atoms)? {
            StoredAtom::Integrity(atom) => Ok(atom.clone()),
            _ => Err(record.error(start, "expected integrity atom")),
        }
    })?;
    let exchanges = reader.sequence(12, |reader| {
        Ok(Exchange {
            default_ceiling: reader.clauses(atoms)?,
            lower_ceiling: reader.clauses(atoms)?,
            release_condition: reader.clauses(atoms)?,
        })
    })?;
    let label = factored(
        Label {
            confidentiality,
            integrity,
        },
        exchanges,
    )
    .map_err(|_| record.error(1, "invalid kernel class structure"))?;
    let class = Class::from_label(&label);
    let encoded = encode_class(&class, |atom| {
        atom_ids
            .get(&atom)
            .copied()
            .ok_or_else(|| record.error(1, "canonical class atom missing"))
    })?;
    record.check_label(&encoded, "noncanonical class encoding")?;
    Ok(class)
}

/// Uses a policy-only executable frame to preserve the IR's typed policy
/// representation and its located decoder errors.
pub(crate) fn encode_policy((lineage, id): PolicyKey, policy: &PolicyDef) -> Result<Vec<u8>> {
    let executable = encode_executable(&ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: ProfileHash([0; 32]),
            lineage,
        },
        types: Vec::new(),
        relations: BTreeMap::new(),
        inputs: BTreeMap::new(),
        queries: BTreeMap::new(),
        views: BTreeMap::new(),
        constants: Vec::new(),
        functions: Vec::new(),
        handlers: BTreeMap::new(),
        rules: BTreeMap::new(),
        effects: BTreeMap::new(),
        templates: BTreeMap::new(),
        sub_plans: BTreeMap::new(),
        policies: BTreeMap::from([(id, policy.clone())]),
        labels: BTreeMap::new(),
        interface: Default::default(),
    })
    .map_err(crate::binding::Error::from)?;
    let mut bytes = vec![VERSION];
    bytes.extend(executable);
    Ok(bytes)
}

pub(super) fn decode_policy(record: Record<'_>) -> Result<(PolicyKey, PolicyDef)> {
    if record.bytes.starts_with(b"CRPL") {
        return Err(record.error(0, "unscoped policy declaration has no owning lineage"));
    }
    let reader = Reader::new(record)?;
    let mut plan =
        decode_executable_located(&record.bytes[reader.offset..]).map_err(|failure| {
            DecodeError {
                table: record.table,
                id: record.id,
                offset: reader.offset + failure.offset,
                check: "policy frame",
                field: None,
                detail: None,
                plan_check: Some(failure.rule),
            }
        })?;
    if plan.policies.len() != 1 {
        return Err(record.error(reader.offset, "expected one policy declaration"));
    }
    let (id, policy) = plan.policies.pop_first().expect("one policy");
    let key = (plan.header.lineage, id);
    record.check_canonical(&encode_policy(key, &policy)?, "noncanonical policy frame")?;
    Ok((key, policy))
}

pub(super) fn encode_grant(record: &GrantRecord) -> Result<Vec<u8>> {
    match record {
        GrantRecord::Grant(grant) => encode_tagged(0, grant),
        GrantRecord::Revocation(id) => encode_tagged(1, id),
        GrantRecord::ConsumedClaim(claim) => encode_tagged(2, claim),
    }
}

pub(super) fn decode_grant(record: Record<'_>) -> Result<GrantRecord> {
    let mut reader = Reader::new(record)?;
    let value = match reader.byte()? {
        0 => GrantRecord::Grant(reader.payload("grant")?),
        1 => GrantRecord::Revocation(reader.payload("revocation.id")?),
        2 => GrantRecord::ConsumedClaim(reader.payload("consumed claim")?),
        _ => return Err(record.error(1, "unknown grant record tag")),
    };
    record.check_canonical(&encode_grant(&value)?, "noncanonical grant encoding")?;
    Ok(value)
}

/// Locates a replay violation in a grant record whose wire form was validated.
pub(super) fn grant_replay_error(record: Record<'_>, failure: ReplayError) -> Error {
    let (offset, field) = match failure {
        // Grant and claim maps write the named field first. The prefix is
        // version, tag, map marker, and the field name's marker and bytes.
        ReplayError::DuplicateGrant => (4 + "id".len(), "grant.id"),
        ReplayError::InactiveRevocation => (2, "revocation.id"),
        ReplayError::UnknownClaimClass => (4 + "class".len(), "consumed claim.class"),
        ReplayError::DuplicateClaim => (4 + "class".len(), "consumed claim.class/id"),
    };
    record.field_error(offset, failure.check(), field.into(), None)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct BoundLabel {
    plain: Label,
    exchanges: Vec<Exchange>,
}

/// Encodes the resolved expression so an expiry stays with its exact component.
pub(super) fn encode_deadlines(label: &FactoredLabel) -> Result<Vec<u8>> {
    encode_tagged(
        0,
        &BoundLabel {
            plain: Label {
                confidentiality: label.confidentiality().to_vec(),
                integrity: label.integrity().to_vec(),
            },
            exchanges: label.exchange_units().iter().map(Exchange::from).collect(),
        },
    )
}

pub(super) fn decode_deadlines(record: Record<'_>) -> Result<FactoredLabel> {
    let mut reader = Reader::new(record)?;
    if reader.byte()? != 0 {
        return Err(record.error(1, "unknown deadline binding tag"));
    }
    let BoundLabel { plain, exchanges } = reader.payload("deadline binding")?;
    let label = factored(plain, exchanges)
        .map_err(|_| record.error(2, "invalid deadline binding structure"))?;
    record.check_label(&encode_deadlines(&label)?, "noncanonical deadline binding")?;
    Ok(label)
}

/// Encodes kernel atom payloads and host records with their named fields.
fn encode_tagged(tag: u8, value: &impl Serialize) -> Result<Vec<u8>> {
    let mut bytes = vec![VERSION, tag];
    value
        .serialize(&mut rmp_serde::Serializer::new(&mut bytes).with_struct_map())
        .map_err(|_| Error::Write("label record encoding failed"))?;
    Ok(bytes)
}

fn write_count(bytes: &mut Vec<u8>, size: usize) -> Result<()> {
    let size = u32::try_from(size).map_err(|_| Error::Write("label count exceeds u32"))?;
    bytes.extend(size.to_le_bytes());
    Ok(())
}

fn write_clauses(
    bytes: &mut Vec<u8>,
    clauses: &[Clause],
    atom_id: &mut impl FnMut(StoredAtom) -> Result<u32>,
) -> Result<()> {
    write_count(bytes, clauses.len())?;
    for clause in clauses {
        write_count(bytes, clause.len())?;
        for atom in clause {
            bytes.extend(atom_id(StoredAtom::Confidentiality(atom.clone()))?.to_le_bytes());
        }
    }
    Ok(())
}

struct Reader<'a> {
    record: Record<'a>,
    offset: usize,
}

impl<'a> Reader<'a> {
    fn new(record: Record<'a>) -> Result<Self> {
        let mut reader = Self { record, offset: 0 };
        if reader.byte()? != VERSION {
            return Err(record.error(0, "unknown record version"));
        }
        Ok(reader)
    }

    fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        let remaining = &self.record.bytes[self.offset..];
        let Some((bytes, _)) = remaining.split_first_chunk::<N>() else {
            return Err(self
                .record
                .error(self.record.bytes.len(), "truncated record"));
        };
        self.offset += N;
        Ok(*bytes)
    }

    fn byte(&mut self) -> Result<u8> {
        let [byte] = self.bytes()?;
        Ok(byte)
    }

    fn number(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes()?))
    }

    fn sequence<T>(
        &mut self,
        minimum_size: usize,
        mut read: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let count_offset = self.offset;
        let count = self.number()? as usize;
        if count > (self.record.bytes.len() - self.offset) / minimum_size {
            return Err(self
                .record
                .error(count_offset, "sequence count exceeds record"));
        }
        (0..count).map(|_| read(self)).collect()
    }

    fn atom<'b>(&mut self, atoms: &'b [StoredAtom]) -> Result<&'b StoredAtom> {
        let offset = self.offset;
        atoms
            .get(self.number()? as usize)
            .ok_or_else(|| self.record.error(offset, "dangling atom ID"))
    }

    fn clauses(&mut self, atoms: &[StoredAtom]) -> Result<Confidentiality> {
        self.sequence(4, |reader| {
            reader.sequence(4, |reader| {
                let offset = reader.offset;
                match reader.atom(atoms)? {
                    StoredAtom::Confidentiality(atom) => Ok(atom.clone()),
                    _ => Err(reader.record.error(offset, "expected confidentiality atom")),
                }
            })
        })
    }

    fn payload<T: for<'de> Deserialize<'de>>(&mut self, field: &str) -> Result<T> {
        let payload = &self.record.bytes[self.offset..];
        let cursor = Cursor::new(payload);
        let mut decoder = rmp_serde::Deserializer::new(cursor);
        let value = serde_path_to_error::deserialize(&mut decoder).map_err(|error| {
            use rmp_serde::decode::Error::*;
            let check = match error.inner() {
                InvalidDataRead(_) | InvalidMarkerRead(_) => "truncated payload",
                Utf8Error(_) => "invalid payload UTF-8",
                TypeMismatch(_) => "wrong payload field type",
                OutOfRange => "payload number out of range",
                LengthMismatch(_) => "wrong payload length",
                DepthLimitExceeded => "payload nesting exceeds limit",
                Syntax(message) if message.starts_with("unknown variant") => {
                    "unknown payload variant"
                }
                Syntax(message) if message.starts_with("unknown field") => "unknown payload field",
                Syntax(message) if message.starts_with("missing field") => "missing payload field",
                Syntax(message) if message.starts_with("duplicate field") => {
                    "duplicate payload field"
                }
                Syntax(message) if message.starts_with("invalid type") => {
                    "wrong payload field type"
                }
                _ => "invalid payload value",
            };
            let path = error.path().to_string();
            let field = if path == "." {
                field.into()
            } else {
                format!("{field}.{path}")
            };
            let end = decoder.position() as usize;
            let offset = match check {
                "missing payload field" => end,
                _ if matches!(error.inner(), InvalidMarkerRead(_)) => end,
                _ => payload_value_offset(&payload[..end]),
            };
            self.record.field_error(
                self.offset + offset,
                check,
                field,
                Some(error.inner().to_string()),
            )
        })?;
        self.offset += decoder.position() as usize;
        if self.offset != self.record.bytes.len() {
            return Err(self.record.error(self.offset, "trailing bytes"));
        }
        Ok(value)
    }
}

/// Finds the last marker the decoder reached, skipping scalar bodies and
/// container headers so their bytes cannot be mistaken for value markers.
fn payload_value_offset(prefix: &[u8]) -> usize {
    let mut remaining = prefix;
    let mut offset = 0;
    while let Some((&marker, body)) = remaining.split_first() {
        offset = prefix.len() - remaining.len();
        let Some(next) = after_payload_marker(Marker::from_u8(marker), body) else {
            break;
        };
        remaining = next;
    }
    offset
}

fn after_payload_marker(marker: Marker, mut body: &[u8]) -> Option<&[u8]> {
    use Marker::*;

    let size = match marker {
        FixPos(_) | FixNeg(_) | FixMap(_) | FixArray(_) | Null | Reserved | False | True => 0,
        U8 | I8 => 1,
        U16 | I16 | Array16 | Map16 => 2,
        U32 | I32 | F32 | Array32 | Map32 => 4,
        U64 | I64 | F64 => 8,
        FixStr(size) => usize::from(size),
        Bin8 | Str8 | Ext8 => usize::from(body.read_u8().ok()?),
        Bin16 | Str16 | Ext16 => usize::from(body.read_data_u16().ok()?),
        Bin32 | Str32 | Ext32 => usize::try_from(body.read_data_u32().ok()?).ok()?,
        FixExt1 => 1,
        FixExt2 => 2,
        FixExt4 => 4,
        FixExt8 => 8,
        FixExt16 => 16,
    };
    let extension = matches!(
        marker,
        Ext8 | Ext16 | Ext32 | FixExt1 | FixExt2 | FixExt4 | FixExt8 | FixExt16
    );
    body.get(size.checked_add(usize::from(extension))?..)
}

#[cfg(test)]
mod exchange_tests {
    use super::*;
    use commonfabric_core_kernel::{
        Operation, PolicyRef, decisions::exchange::derive_transformed_label,
    };

    fn later() -> Atom {
        let body = vec![0, 127, 128, 255];
        let atom = commonfabric_core_kernel::UnknownAtom::new("group".into(), body);
        Atom::Unknown(Box::new(atom.unwrap()))
    }

    #[test]
    fn a_label_keeps_an_atom_of_a_later_version_in_any_order() {
        // The later version writes its atom before the person, and this one after.
        let atoms = [later(), Atom::User("ada".into())].map(StoredAtom::Confidentiality);
        let ids = atoms.iter().cloned().zip(0..).collect();
        let mut classes = [[0, 1], [1, 0]].map(|order: [u32; 2]| {
            let mut bytes = vec![VERSION];
            for number in [1, 2, order[0], order[1], 0, 0] {
                bytes.extend(u32::to_le_bytes(number));
            }
            let record = Record {
                table: "label_dict",
                id: 1,
                bytes: &bytes,
            };
            let class = decode_class(record, &atoms, &ids).unwrap();
            (bytes, class.label)
        });
        assert_eq!(classes[0].1, classes[1].1);
        assert_eq!(classes[0].1.confidentiality()[0].len(), 2);

        // An atom that is there twice is still an error.
        let bytes = &mut classes[0].0;
        bytes[9..13].copy_from_slice(&1u32.to_le_bytes());
        let record = Record {
            table: "label_dict",
            id: 1,
            bytes,
        };
        assert!(decode_class(record, &atoms, &ids).is_err());
    }

    #[test]
    fn an_atom_has_one_encoding() {
        let atom = StoredAtom::Confidentiality(Atom::User("ada".into()));
        let mut bytes = encode_atom(&atom).unwrap();
        let length = bytes.len() - "ada".len() - 1;
        // The same text with its length in a byte of its own.
        assert_eq!(bytes[length], 0xa3);
        bytes.splice(length..=length, [0xd9, 3]);
        let record = Record {
            table: "atoms",
            id: 1,
            bytes: &bytes,
        };
        assert_eq!(
            decode_atom(record).unwrap_err().to_string(),
            format!("`atoms` record 1 failed noncanonical atom encoding at byte {length}")
        );
    }

    #[test]
    fn module_references_and_ordered_witnesses_round_trip_but_access_facts_stay_ephemeral() {
        let policy = Atom::ModulePolicy(Box::new(PolicyRef {
            module: [1; 32],
            symbol: "rules".into(),
            digest: [2; 32],
            space: [3; 32],
        }));
        let mut input = Label {
            confidentiality: vec![vec![policy.clone()]],
            ..Default::default()
        };
        for name in ["submit", "commit", "tally"] {
            input = derive_transformed_label(
                &[input],
                &Operation::Verified {
                    code_hash: [1; 32],
                    operation: name.into(),
                },
            );
        }
        for atom in input
            .integrity
            .into_iter()
            .map(StoredAtom::Integrity)
            .chain([policy, Atom::Space([4; 32]), later()].map(StoredAtom::Confidentiality))
        {
            let bytes = encode_atom(&atom).unwrap();
            assert_eq!(
                decode_atom(Record {
                    table: "atoms",
                    id: 1,
                    bytes: &bytes
                })
                .unwrap(),
                atom
            );
        }
        assert!(
            encode_atom(&StoredAtom::Confidentiality(Atom::SpaceReader {
                space: [3; 32],
                principal: "ada".into()
            }))
            .is_err()
        );
    }
}
