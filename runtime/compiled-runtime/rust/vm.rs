#![forbid(unsafe_code)]

//! Deterministic, fuel-metered `SsaVm` with CFC `(conf_id, integ_id)` sidecar
//! propagation, `pc_push`/`pc_pop` noninterference checks, and `TxOverlay`.

use std::borrow::Cow;

use crate::core_types::{
    ByteReader, ByteWriter, CapRight, CapabilityRef, CodecError, RowLabelHeader, ScalarValue,
    SlotWrite, SsaInstruction, SsaOp, SsaValueType, StoredTuple, TAG_TUPLE, TupleSlotMeta,
    TypedSsaFunction, canonicalize_f64, chars_to_string, collect_chars, decode_binary_tuple,
    decode_ssa_function, encode_binary_tuple, owned_str, read_scalar_with_tag, read_str_vec,
    read_u32_vec, write_scalar_value,
};
use crate::lthash::{blake3_hash, to_hex};
use crate::verifier::{
    compile_regex, regex_extract_all_nfa, regex_extract_nfa, regex_match_nfa, verify_ssa_function,
};

pub const MAX_VM_STRING_BYTES: usize = 262_144;

#[inline(never)]
fn str_from_utf8(bytes: &[u8]) -> &str {
    core::str::from_utf8(bytes).unwrap_or("")
}

#[inline(never)]
fn hex_str(bytes: &[u8]) -> String {
    to_hex(bytes)
}

#[inline(never)]
fn clone_tuple(t: &StoredTuple) -> StoredTuple {
    t.clone()
}

#[inline(never)]
fn clone_scalar(s: &ScalarValue) -> ScalarValue {
    s.clone()
}

#[inline(never)]
fn clone_runtime_val(v: &RuntimeVal) -> RuntimeVal {
    match v {
        RuntimeVal::Scalar(s) => RuntimeVal::Scalar(clone_scalar(s)),
        RuntimeVal::Tuple(t) => RuntimeVal::Tuple(clone_tuple(t)),
    }
}

/// Compact deterministic sorted map keyed by `(relation_id, primary_key)`
/// backed by `Vec` without pulling `alloc::collections::btree`.
#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Default)]
pub struct SortedMap<K, V> {
    entries: Vec<(K, V)>,
}

impl<V> SortedMap<(u32, String), V> {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    #[inline(never)]
    fn search_by_ref(&self, rel: u32, pk: &str) -> Result<usize, usize> {
        self.entries
            .binary_search_by(|((r, k), _)| (*r, k.as_str()).cmp(&(rel, pk)))
    }

    #[inline(never)]
    pub fn get_by_ref(&self, rel: u32, pk: &str) -> Option<&V> {
        self.search_by_ref(rel, pk)
            .ok()
            .map(|idx| &self.entries[idx].1)
    }

    pub fn get(&self, key: &(u32, String)) -> Option<&V> {
        self.get_by_ref(key.0, &key.1)
    }

    #[inline(never)]
    pub fn insert(&mut self, key: (u32, String), val: V) {
        match self.search_by_ref(key.0, &key.1) {
            Ok(idx) => self.entries[idx].1 = val,
            Err(idx) => self.entries.insert(idx, (key, val)),
        }
    }

    pub fn into_vec(self) -> Vec<((u32, String), V)> {
        self.entries
    }
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq)]
pub struct SidecarValue {
    pub conf_id: u32,
    pub integ_id: u32,
    pub value: RuntimeVal,
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq)]
pub enum RuntimeVal {
    Scalar(ScalarValue),
    Tuple(StoredTuple),
}

impl RuntimeVal {
    #[inline(never)]
    fn as_scalar(&self) -> Result<&ScalarValue, FaultId> {
        match self {
            Self::Scalar(s) => Ok(s),
            Self::Tuple(_) => Err(FaultId::ExpectedScalar),
        }
    }

    #[inline(never)]
    fn as_tuple(&self) -> Result<&StoredTuple, FaultId> {
        match self {
            Self::Tuple(t) => Ok(t),
            Self::Scalar(_) => Err(FaultId::ExpectedTuple),
        }
    }
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Default)]
pub struct LatticeTable {
    pub conf_joins: Vec<[u32; 3]>,
    pub conf_flows: Vec<[u32; 3]>,
    pub integ_meets: Vec<[u32; 3]>,
}

impl LatticeTable {
    #[inline(never)]
    pub fn join_conf(&self, a: u32, b: u32) -> Option<u32> {
        if a == 0 {
            return Some(b);
        }
        if b == 0 || a == b {
            return Some(a);
        }
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        for &[k0, k1, v] in &self.conf_joins {
            if k0 == lo && k1 == hi {
                return Some(v);
            }
        }
        None
    }

    #[inline(never)]
    fn join_conf_checked(&self, a: u32, b: u32) -> Result<u32, FaultId> {
        self.join_conf(a, b).ok_or(FaultId::MissingLatticeJoin)
    }

    #[inline(never)]
    pub fn can_flow_conf(&self, src: u32, target_max: u32) -> bool {
        if src == 0 || src == target_max {
            return true;
        }
        for &[k0, k1, allowed] in &self.conf_flows {
            if k0 == src && k1 == target_max {
                return allowed != 0;
            }
        }
        false
    }

    #[inline(never)]
    pub fn meet_integ(&self, a: u32, b: u32) -> u32 {
        if a == 0 || b == 0 {
            return 0;
        }
        if a == b {
            return a;
        }
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        for &[k0, k1, v] in &self.integ_meets {
            if k0 == lo && k1 == hi {
                return v;
            }
        }
        0
    }
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum FaultId {
    ExpectedScalar,
    ExpectedTuple,
    WriteConfLeak,
    OutboxConfLeak,
    DeleteConfLeak,
    SlotOutOfBounds,
    SlotValueMissing,
    SlotCapViolation,
    TupleDeletedInTurn,
    TupleNotFound,
    DivByZero,
    RemByZero,
    CapWidening,
    InvalidRegex,
    ArgTypeMismatch,
    FuelExhausted,
    InvalidPc,
    UnbalancedPcPop,
    UnprotectedSecretBranch,
    ArgIndexOutOfBounds,
    UninitializedRegister,
    ExpectedBool,
    ExpectedI64,
    ExpectedF64,
    ExpectedUtf8,
    ExpectedCap,
    EqTypeMismatch,
    MissingLatticeJoin,
    StringLengthExceeded,
}

#[cold]
#[inline(never)]
fn fault_id_info(id: FaultId) -> (&'static str, &'static str) {
    match id {
        FaultId::ExpectedScalar => ("TypeMismatch", "expected scalar, found tuple"),
        FaultId::ExpectedTuple => ("TypeMismatch", "expected tuple, found scalar"),
        FaultId::WriteConfLeak => (
            "ConfidentialControlFlowLeak",
            "write_tuple confidentiality cannot flow to targetMaxConfId",
        ),
        FaultId::OutboxConfLeak => (
            "ConfidentialControlFlowLeak",
            "stage_outbox confidentiality cannot flow to targetMaxConfId",
        ),
        FaultId::DeleteConfLeak => (
            "ConfidentialControlFlowLeak",
            "delete_tuple confidentiality cannot flow to targetMaxConfId",
        ),
        FaultId::SlotOutOfBounds => ("TypeMismatch", "slotId out of bounds"),
        FaultId::SlotValueMissing => ("TypeMismatch", "slotId value missing"),
        FaultId::SlotCapViolation => (
            "CapabilityViolation",
            "slot runtime value does not satisfy expectedType",
        ),
        FaultId::TupleDeletedInTurn => ("TupleNotFound", "tuple was deleted in turn"),
        FaultId::TupleNotFound => ("TupleNotFound", "tuple not found"),
        FaultId::DivByZero => ("DivisionByZero", "integer division by zero"),
        FaultId::RemByZero => ("DivisionByZero", "rem_i64 by zero"),
        FaultId::CapWidening => ("CapabilityViolation", "cannot widen capability right"),
        FaultId::InvalidRegex => ("InvalidRegex", "invalid regex"),
        FaultId::ArgTypeMismatch => (
            "TypeMismatch",
            "runtime argument does not match expectedType",
        ),
        FaultId::FuelExhausted => ("FuelExhausted", "instruction fuel exhausted"),
        FaultId::InvalidPc => ("InvalidPc", "pc out of bounds"),
        FaultId::UnbalancedPcPop => ("UnbalancedPcStack", "pc_pop on empty stack"),
        FaultId::UnprotectedSecretBranch => (
            "UnprotectedSecretBranch",
            "branch_if_not on confidential condition requires pc_push",
        ),
        FaultId::ArgIndexOutOfBounds => ("ArgIndexOutOfBounds", "argIndex out of bounds"),
        FaultId::UninitializedRegister => ("UninitializedRegister", "register uninitialized"),
        FaultId::ExpectedBool => ("TypeMismatch", "expected bool"),
        FaultId::ExpectedI64 => ("TypeMismatch", "expected i64"),
        FaultId::ExpectedF64 => ("TypeMismatch", "expected f64"),
        FaultId::ExpectedUtf8 => ("TypeMismatch", "expected utf8"),
        FaultId::ExpectedCap => ("TypeMismatch", "expected cap"),
        FaultId::EqTypeMismatch => ("TypeMismatch", "eq operand type mismatch"),
        FaultId::MissingLatticeJoin => (
            "MissingLatticeEntry",
            "missing confidentiality join entry in lattice table",
        ),
        FaultId::StringLengthExceeded => (
            "StringLengthExceeded",
            "string exceeds 262144-byte VM limit",
        ),
    }
}

#[derive(Clone, Copy)]
enum StepError {
    Fault(FaultId),
    DynamicFault,
    NeedsTuple,
    NeedsRelationKeys,
}

impl From<FaultId> for StepError {
    fn from(f: FaultId) -> Self {
        Self::Fault(f)
    }
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq)]
pub struct VmFault {
    pub code: Cow<'static, str>,
    pub message: Cow<'static, str>,
    pub conf_id: u32,
}

impl VmFault {
    const fn new(code: &'static str, message: &'static str) -> Self {
        Self {
            code: Cow::Borrowed(code),
            message: Cow::Borrowed(message),
            conf_id: 0,
        }
    }

    const fn with_conf(code: &'static str, message: &'static str, conf_id: u32) -> Self {
        Self {
            code: Cow::Borrowed(code),
            message: Cow::Borrowed(message),
            conf_id,
        }
    }

    fn dynamic(code: String, message: String, conf_id: u32) -> Self {
        Self {
            code: Cow::Owned(code),
            message: Cow::Owned(message),
            conf_id,
        }
    }
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq)]
pub struct StagedOutbox {
    pub outbox_id: String,
    pub staged_at_seq: u64,
    pub sink_name: String,
    pub destination: String,
    pub value_digest: String,
    pub payload_text: String,
    pub idempotency_key: String,
    pub payload_conf_id: u32,
    pub payload_integ_id: u32,
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone)]
pub struct VmExecutionInput {
    pub func: TypedSsaFunction,
    pub event_id: String,
    pub commit_seq: u64,
    pub args: Vec<SidecarValue>,
    pub base_tuples: SortedMap<(u32, String), StoredTuple>,
    pub lattice: LatticeTable,
    pub on_demand_reads: bool,
    pub known_missing_keys: Vec<(u32, String)>,
    pub caller_did: String,
    pub cleared_conf_ids: Vec<u32>,
    pub relation_key_scans: Vec<((u32, String, u32), (Vec<String>, u32, u32))>,
}

impl VmExecutionInput {
    #[inline(never)]
    fn is_known_missing(&self, relation_id: u32, primary_key: &str) -> bool {
        self.known_missing_keys
            .iter()
            .any(|(r, k)| *r == relation_id && k == primary_key)
    }
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone)]
pub struct VmExecutionOutput {
    pub ok: bool,
    pub fuel_used: u32,
    pub return_value: Option<SidecarValue>,
    pub written_tuples: Vec<StoredTuple>,
    pub deleted_keys: Vec<(u32, String)>,
    pub staged_outbox: Vec<StagedOutbox>,
    pub fault: Option<VmFault>,
    pub needs_tuple: Option<(u32, String)>,
    pub needs_relation_keys: Option<(u32, String, u32)>,
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone)]
enum OverlayEntry {
    Written(StoredTuple),
    Deleted { conf_id: u32, integ_id: u32 },
}

struct VmState<'a> {
    func: &'a TypedSsaFunction,
    input: &'a VmExecutionInput,
    regs: Vec<Option<SidecarValue>>,
    pc_stack: Vec<u64>,
    exit_taint_conf: u32,
    overlay: SortedMap<(u32, String), OverlayEntry>,
    staged_outbox: Vec<StagedOutbox>,
    rand_counter: u64,
    mint_counter: u64,
    op_idx_counter: u32,
    fuel_remaining: u32,
    fuel_used: u32,
    pending_dynamic_fault: Option<VmFault>,
    pending_needs_tuple: Option<(u32, String)>,
    pending_needs_relation_keys: Option<(u32, String, u32)>,
}

impl<'a> VmState<'a> {
    #[inline(never)]
    fn taint_exit_conf(&mut self, conf: u32) -> Result<(), FaultId> {
        self.exit_taint_conf = self
            .input
            .lattice
            .join_conf_checked(self.exit_taint_conf, conf)?;
        Ok(())
    }

    #[inline(never)]
    fn charge_extra_fuel(&mut self, extra_fuel: u32) -> Result<(), FaultId> {
        if extra_fuel > self.fuel_remaining {
            self.fuel_used = self.func.max_fuel;
            self.fuel_remaining = 0;
            return Err(FaultId::FuelExhausted);
        }
        self.fuel_remaining -= extra_fuel;
        self.fuel_used += extra_fuel;
        Ok(())
    }

    #[inline(never)]
    fn apply_pc(
        &self,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
        c: u32,
        i: u32,
    ) -> Result<(u32, u32), FaultId> {
        let conf = self.input.lattice.join_conf_checked(pc_conf, c)?;
        let integ = match pc_integ_opt {
            Some(pi) => self.input.lattice.meet_integ(i, pi),
            None => i,
        };
        Ok((conf, integ))
    }

    #[inline(never)]
    fn join_two(&self, a: &SidecarValue, b: &SidecarValue) -> Result<(u32, u32), FaultId> {
        Ok((
            self.input.lattice.join_conf_checked(a.conf_id, b.conf_id)?,
            self.input.lattice.meet_integ(a.integ_id, b.integ_id),
        ))
    }

    #[inline(never)]
    fn write_reg(&mut self, dst: u32, val: SidecarValue) {
        self.regs[dst as usize] = Some(val);
    }

    #[inline(never)]
    fn set_scalar(
        &mut self,
        dst: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
        c: u32,
        i: u32,
        val: ScalarValue,
    ) -> Result<(), FaultId> {
        let (conf_id, integ_id) = self.apply_pc(pc_conf, pc_integ_opt, c, i)?;
        self.write_reg(
            dst,
            SidecarValue {
                conf_id,
                integ_id,
                value: RuntimeVal::Scalar(val),
            },
        );
        Ok(())
    }

    #[inline(never)]
    fn set_bool(
        &mut self,
        dst: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
        c: u32,
        i: u32,
        b: bool,
    ) -> Result<(), FaultId> {
        self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, ScalarValue::Bool(b))
    }

    #[inline(never)]
    fn set_i64(
        &mut self,
        dst: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
        c: u32,
        i: u32,
        n: i64,
    ) -> Result<(), FaultId> {
        self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, ScalarValue::I64(n))
    }

    #[inline(never)]
    fn set_utf8(
        &mut self,
        dst: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
        c: u32,
        i: u32,
        s: String,
    ) -> Result<(), FaultId> {
        self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, ScalarValue::utf8(s))
    }

    #[cold]
    #[inline(never)]
    fn exec_str_slice(
        &mut self,
        dst: u32,
        src: u32,
        start: u32,
        end: u32,
        utf16_units: bool,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let s = get_reg(&self.regs, src)?;
        let st = get_reg(&self.regs, start)?;
        let en = get_reg(&self.regs, end)?;
        let (text, is_ascii) = as_utf8(s.value.as_scalar()?)?;
        let start_idx = as_i64(st.value.as_scalar()?)?;
        let end_idx = as_i64(en.value.as_scalar()?)?;

        let sliced = if is_ascii {
            let bytes = text.as_bytes();
            let len = bytes.len() as i64;
            let s_pos = if start_idx < 0 {
                0
            } else {
                start_idx.min(len) as usize
            };
            let e_pos = if end_idx < 0 {
                0
            } else {
                end_idx.min(len) as usize
            };
            if e_pos <= s_pos {
                String::new()
            } else {
                owned_str(str_from_utf8(&bytes[s_pos..e_pos]))
            }
        } else if utf16_units {
            let mut units = Vec::new();
            for u in text.encode_utf16() {
                units.push(u);
            }
            let len = units.len() as i64;
            let s_pos = if start_idx < 0 {
                0
            } else {
                start_idx.min(len) as usize
            };
            let e_pos = if end_idx < 0 {
                0
            } else {
                end_idx.min(len) as usize
            };
            if e_pos <= s_pos {
                String::new()
            } else {
                String::from_utf16_lossy(&units[s_pos..e_pos])
            }
        } else {
            let chars = collect_chars(text);
            let len = chars.len() as i64;
            let s_pos = if start_idx < 0 {
                0
            } else {
                start_idx.min(len) as usize
            };
            let e_pos = if end_idx < 0 {
                0
            } else {
                end_idx.min(len) as usize
            };
            if e_pos <= s_pos {
                String::new()
            } else {
                chars_to_string(&chars[s_pos..e_pos])
            }
        };

        let c1 = self
            .input
            .lattice
            .join_conf_checked(s.conf_id, st.conf_id)?;
        let c2 = self.input.lattice.join_conf_checked(c1, en.conf_id)?;
        let i1 = self.input.lattice.meet_integ(s.integ_id, st.integ_id);
        let i2 = self.input.lattice.meet_integ(i1, en.integ_id);
        self.set_scalar(
            dst,
            pc_conf,
            pc_integ_opt,
            c2,
            i2,
            ScalarValue::utf8(sliced),
        )?;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn build_tuple_from_slot_writes(
        &self,
        relation_id: u32,
        pk: &str,
        existing: Option<&StoredTuple>,
        slot_values: &[SlotWrite],
        declared_conf_opt: Option<u32>,
        op_idx: u32,
        existence_conf: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<StoredTuple, FaultId> {
        let mut max_slot = existing.map_or(0usize, |t| t.slots.len());
        for sv in slot_values {
            if (sv.slot_id as usize) + 1 > max_slot {
                max_slot = (sv.slot_id as usize) + 1;
            }
        }

        let mut slots = existing.map_or_else(Vec::new, |e| e.slots.clone());
        let mut values = existing.map_or_else(Vec::new, |e| e.values.clone());
        while slots.len() < max_slot {
            let sid = slots.len() as u16;
            slots.push(TupleSlotMeta {
                slot_id: sid,
                conf_id: 0,
                integ_id: 0,
                last_slot_write_seq: self.input.commit_seq,
                expiry_epoch_sec: None,
            });
            values.push(ScalarValue::Null);
        }

        for sv in slot_values {
            let sr = get_reg(&self.regs, sv.reg)?;
            let scalar = clone_scalar(sr.value.as_scalar()?);
            let (sc, si) = self.apply_pc(pc_conf, pc_integ_opt, sr.conf_id, sr.integ_id)?;
            let idx = sv.slot_id as usize;
            slots[idx] = TupleSlotMeta {
                slot_id: sv.slot_id,
                conf_id: sc,
                integ_id: si,
                last_slot_write_seq: self.input.commit_seq,
                expiry_epoch_sec: slots[idx].expiry_epoch_sec,
            };
            values[idx] = scalar;
        }

        let mut derived_conf = existence_conf;
        let mut derived_integ = slots.first().map_or(0, |s| s.integ_id);
        let mut link_carried = 0u32;
        for (idx, meta) in slots.iter().enumerate() {
            derived_conf = self
                .input
                .lattice
                .join_conf_checked(derived_conf, meta.conf_id)?;
            if idx > 0 {
                derived_integ = self.input.lattice.meet_integ(derived_integ, meta.integ_id);
            }
            if let ScalarValue::Cap(ref c) = values[idx] {
                link_carried = self
                    .input
                    .lattice
                    .join_conf_checked(link_carried, c.link_conf_id)?;
            }
        }

        let created_seq = existing.map_or(self.input.commit_seq, |t| t.created_seq);
        let descriptor_id = existing.map_or(1, |t| t.descriptor_id);
        let shape_conf_id = existing.map_or(existence_conf, |t| t.header.shape_conf_id);
        Ok(StoredTuple {
            relation_id,
            descriptor_id,
            primary_key: owned_str(pk),
            created_seq,
            op_idx,
            updated_seq: self.input.commit_seq,
            header: RowLabelHeader {
                declared_conf_id: declared_conf_opt.unwrap_or(derived_conf),
                declared_integ_id: derived_integ,
                derived_conf_id: derived_conf,
                derived_integ_id: derived_integ,
                shape_conf_id,
                link_carried_conf_id: link_carried,
            },
            slots,
            values,
            issuer_did: existing.and_then(|t| t.issuer_did.clone()),
            writer_plan_hash: existing.and_then(|t| t.writer_plan_hash.clone()),
        })
    }

    #[inline(never)]
    fn exec_write_tuple(
        &mut self,
        relation_id: u32,
        key_reg: u32,
        slot_values: &[SlotWrite],
        target_max_conf_id: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let kr = get_reg(&self.regs, key_reg)?;
        let (pk, _) = as_utf8(kr.value.as_scalar()?)?;
        let pk_owned = owned_str(pk);
        let (existence_conf, _) = self.apply_pc(pc_conf, pc_integ_opt, kr.conf_id, kr.integ_id)?;
        if !self
            .input
            .lattice
            .can_flow_conf(existence_conf, target_max_conf_id)
        {
            return Err(FaultId::WriteConfLeak);
        }

        let existing = match self.overlay.get_by_ref(relation_id, &pk_owned) {
            Some(OverlayEntry::Written(t)) => Some(clone_tuple(t)),
            Some(OverlayEntry::Deleted { .. }) => None,
            None => self
                .input
                .base_tuples
                .get_by_ref(relation_id, &pk_owned)
                .map(clone_tuple),
        };

        let tuple = self.build_tuple_from_slot_writes(
            relation_id,
            &pk_owned,
            existing.as_ref(),
            slot_values,
            Some(target_max_conf_id),
            self.op_idx_counter,
            existence_conf,
            pc_conf,
            pc_integ_opt,
        )?;
        self.op_idx_counter += 1;
        self.overlay
            .insert((relation_id, pk_owned), OverlayEntry::Written(tuple));
        Ok(())
    }

    #[inline(never)]
    fn exec_make_tuple(
        &mut self,
        dst: u32,
        relation_id: u32,
        key_reg: u32,
        slot_values: &[SlotWrite],
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let kr = get_reg(&self.regs, key_reg)?;
        let (pk, _) = as_utf8(kr.value.as_scalar()?)?;
        let pk_owned = owned_str(pk);
        let (existence_conf, _) = self.apply_pc(pc_conf, pc_integ_opt, kr.conf_id, kr.integ_id)?;
        let tuple = self.build_tuple_from_slot_writes(
            relation_id,
            &pk_owned,
            None,
            slot_values,
            None,
            0,
            existence_conf,
            pc_conf,
            pc_integ_opt,
        )?;
        let conf_id = tuple.header.derived_conf_id;
        let integ_id = tuple.header.derived_integ_id;
        self.write_reg(
            dst,
            SidecarValue {
                conf_id,
                integ_id,
                value: RuntimeVal::Tuple(tuple),
            },
        );
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_stage_outbox(
        &mut self,
        sink_name: &str,
        destination_reg: u32,
        payload_reg: u32,
        idempotency_key_reg: u32,
        target_max_conf_id: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let dr = get_reg(&self.regs, destination_reg)?;
        let pr = get_reg(&self.regs, payload_reg)?;
        let ir = get_reg(&self.regs, idempotency_key_reg)?;
        let (dest, _) = as_utf8(dr.value.as_scalar()?)?;
        let (payload, _) = as_utf8(pr.value.as_scalar()?)?;
        let (idemp, _) = as_utf8(ir.value.as_scalar()?)?;

        let raw_joined = self.input.lattice.join_conf_checked(
            dr.conf_id,
            self.input
                .lattice
                .join_conf_checked(pr.conf_id, ir.conf_id)?,
        )?;
        let (joined_conf, _) = self.apply_pc(pc_conf, pc_integ_opt, raw_joined, 0)?;
        if !self
            .input
            .lattice
            .can_flow_conf(joined_conf, target_max_conf_id)
        {
            return Err(FaultId::OutboxConfLeak);
        }
        let (payload_conf_id, payload_integ_id) =
            self.apply_pc(pc_conf, pc_integ_opt, pr.conf_id, pr.integ_id)?;
        let mut digest = owned_str("blake3:");
        digest.push_str(&hex_str(&blake3_hash(payload.as_bytes())));
        let mut outbox_id = owned_str("outbox:");
        push_u64_dec(&mut outbox_id, self.input.commit_seq);
        outbox_id.push(':');
        push_u64_dec(&mut outbox_id, self.staged_outbox.len() as u64);
        self.staged_outbox.push(StagedOutbox {
            outbox_id,
            staged_at_seq: self.input.commit_seq,
            sink_name: owned_str(sink_name),
            destination: owned_str(dest),
            value_digest: digest,
            payload_text: owned_str(payload),
            idempotency_key: owned_str(idemp),
            payload_conf_id,
            payload_integ_id,
        });
        Ok(())
    }

    #[inline(never)]
    fn exec_tuple_get(
        &mut self,
        dst: u32,
        tuple_reg: u32,
        slot_id: u16,
        expected_type: Option<SsaValueType>,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let tr = get_reg(&self.regs, tuple_reg)?;
        let tuple = tr.value.as_tuple()?;
        let idx = slot_id as usize;
        let slot_meta = tuple.slots.get(idx).ok_or(FaultId::SlotOutOfBounds)?;
        let slot_val = tuple.values.get(idx).ok_or(FaultId::SlotValueMissing)?;
        let c = self.input.lattice.join_conf_checked(
            self.input
                .lattice
                .join_conf_checked(tr.conf_id, slot_meta.conf_id)?,
            tuple.header.link_carried_conf_id,
        )?;
        let i = self
            .input
            .lattice
            .meet_integ(tr.integ_id, slot_meta.integ_id);
        if let Some(exp) = expected_type {
            if !slot_val.matches_ssa_type(exp) {
                return Err(FaultId::SlotCapViolation);
            }
            let val_clone = match (slot_val, exp) {
                (ScalarValue::CrdtText(text), SsaValueType::Utf8) => {
                    ScalarValue::utf8(owned_str(text))
                }
                _ => clone_scalar(slot_val),
            };
            self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, val_clone)?;
        } else {
            let is_null = matches!(slot_val, ScalarValue::Null);
            self.set_bool(dst, pc_conf, pc_integ_opt, c, i, is_null)?;
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_keyed_tuple_op(
        &mut self,
        mode: u8, // 0 = read_tuple, 1 = tuple_exists, 2 = tuple_author_did
        dst: u32,
        relation_id: u32,
        key_reg: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), StepError> {
        let kr = get_reg(&self.regs, key_reg)?;
        let (pk, _) = as_utf8(kr.value.as_scalar()?)?;
        let key_conf = kr.conf_id;
        let key_integ = kr.integ_id;

        match self.overlay.get_by_ref(relation_id, pk) {
            Some(OverlayEntry::Written(t)) => {
                let tuple = clone_tuple(t);
                if mode == 0 {
                    let (conf_id, integ_id) = self.apply_pc(
                        pc_conf,
                        pc_integ_opt,
                        self.input
                            .lattice
                            .join_conf_checked(key_conf, tuple.header.derived_conf_id)?,
                        self.input
                            .lattice
                            .meet_integ(key_integ, tuple.header.derived_integ_id),
                    )?;
                    self.write_reg(
                        dst,
                        SidecarValue {
                            conf_id,
                            integ_id,
                            value: RuntimeVal::Tuple(tuple),
                        },
                    );
                } else {
                    let c = self
                        .input
                        .lattice
                        .join_conf_checked(key_conf, tuple.header.shape_conf_id)?;
                    let i = self
                        .input
                        .lattice
                        .meet_integ(key_integ, tuple.header.derived_integ_id);
                    if mode == 1 {
                        self.set_bool(dst, pc_conf, pc_integ_opt, c, i, true)?;
                    } else {
                        let author = owned_str(&self.input.caller_did);
                        self.set_utf8(dst, pc_conf, pc_integ_opt, c, i, author)?;
                    }
                }
            }
            Some(OverlayEntry::Deleted { conf_id, integ_id }) => {
                if mode == 0 {
                    return Err(StepError::Fault(FaultId::TupleDeletedInTurn));
                } else if mode == 1 {
                    self.set_bool(dst, pc_conf, pc_integ_opt, key_conf, key_integ, false)?;
                } else {
                    let c = self.input.lattice.join_conf_checked(key_conf, *conf_id)?;
                    let i = self.input.lattice.meet_integ(key_integ, *integ_id);
                    self.set_utf8(dst, pc_conf, pc_integ_opt, c, i, String::new())?;
                }
            }
            None => match self.input.base_tuples.get_by_ref(relation_id, pk) {
                Some(t) => {
                    let tuple = clone_tuple(t);
                    if mode == 0 {
                        let (conf_id, integ_id) = self.apply_pc(
                            pc_conf,
                            pc_integ_opt,
                            self.input
                                .lattice
                                .join_conf_checked(key_conf, tuple.header.derived_conf_id)?,
                            self.input
                                .lattice
                                .meet_integ(key_integ, tuple.header.derived_integ_id),
                        )?;
                        self.write_reg(
                            dst,
                            SidecarValue {
                                conf_id,
                                integ_id,
                                value: RuntimeVal::Tuple(tuple),
                            },
                        );
                    } else {
                        let c = self
                            .input
                            .lattice
                            .join_conf_checked(key_conf, tuple.header.shape_conf_id)?;
                        let i = self
                            .input
                            .lattice
                            .meet_integ(key_integ, tuple.header.derived_integ_id);
                        if mode == 1 {
                            self.set_bool(dst, pc_conf, pc_integ_opt, c, i, true)?;
                        } else {
                            let author = tuple.issuer_did.unwrap_or_default();
                            self.set_utf8(dst, pc_conf, pc_integ_opt, c, i, author)?;
                        }
                    }
                }
                None => {
                    if self.input.on_demand_reads && !self.input.is_known_missing(relation_id, pk) {
                        self.pending_needs_tuple = Some((relation_id, owned_str(pk)));
                        return Err(StepError::NeedsTuple);
                    }
                    if mode == 0 {
                        return Err(StepError::Fault(FaultId::TupleNotFound));
                    } else if mode == 1 {
                        self.set_bool(dst, pc_conf, pc_integ_opt, key_conf, key_integ, false)?;
                    } else {
                        self.set_utf8(
                            dst,
                            pc_conf,
                            pc_integ_opt,
                            key_conf,
                            key_integ,
                            String::new(),
                        )?;
                    }
                }
            },
        }
        Ok(())
    }

    #[inline(never)]
    fn exec_i64_binop(
        &mut self,
        op: SsaOp,
        dst: u32,
        lhs: u32,
        rhs: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let l = get_reg(&self.regs, lhs)?;
        let r = get_reg(&self.regs, rhs)?;
        let lv = as_i64(l.value.as_scalar()?)?;
        let rv = as_i64(r.value.as_scalar()?)?;
        let (c, i) = self.join_two(l, r)?;
        let val = match op {
            SsaOp::AddI64 => ScalarValue::I64(lv.wrapping_add(rv)),
            SsaOp::SubI64 => ScalarValue::I64(lv.wrapping_sub(rv)),
            SsaOp::MulI64 => ScalarValue::I64(lv.wrapping_mul(rv)),
            SsaOp::DivI64 => {
                if rv == 0 {
                    return Err(FaultId::DivByZero);
                }
                ScalarValue::I64(lv.wrapping_div(rv))
            }
            SsaOp::RemI64 => {
                if rv == 0 {
                    return Err(FaultId::RemByZero);
                }
                ScalarValue::I64(lv.wrapping_rem(rv))
            }
            SsaOp::LtI64 => ScalarValue::Bool(lv < rv),
            _ => ScalarValue::Bool(lv <= rv),
        };
        self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, val)?;
        Ok(())
    }

    #[inline(never)]
    fn exec_f64_binop(
        &mut self,
        op: SsaOp,
        dst: u32,
        lhs: u32,
        rhs: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let l = get_reg(&self.regs, lhs)?;
        let r = get_reg(&self.regs, rhs)?;
        let lv = canonicalize_f64(as_f64(l.value.as_scalar()?)?);
        let rv = canonicalize_f64(as_f64(r.value.as_scalar()?)?);
        let (c, i) = self.join_two(l, r)?;
        let val = match op {
            SsaOp::LtF64 => ScalarValue::Bool(lv < rv),
            SsaOp::LeF64 => ScalarValue::Bool(lv <= rv),
            SsaOp::AddF64 => ScalarValue::F64(canonicalize_f64(lv + rv)),
            SsaOp::SubF64 => ScalarValue::F64(canonicalize_f64(lv - rv)),
            SsaOp::MulF64 => ScalarValue::F64(canonicalize_f64(lv * rv)),
            _ => ScalarValue::F64(canonicalize_f64(lv / rv)),
        };
        self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, val)?;
        Ok(())
    }

    #[inline(never)]
    fn exec_cap_eq(
        &mut self,
        dst: u32,
        lhs: u32,
        rhs: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let l = get_reg(&self.regs, lhs)?;
        let r = get_reg(&self.regs, rhs)?;
        let lc = as_cap(l.value.as_scalar()?)?;
        let rc = as_cap(r.value.as_scalar()?)?;
        let eq = lc.handle_id == rc.handle_id
            && lc.target_space_did == rc.target_space_did
            && lc.grant_id == rc.grant_id;
        let c = self.input.lattice.join_conf_checked(
            self.input.lattice.join_conf_checked(l.conf_id, r.conf_id)?,
            self.input
                .lattice
                .join_conf_checked(lc.link_conf_id, rc.link_conf_id)?,
        )?;
        let i = self.input.lattice.meet_integ(
            self.input.lattice.meet_integ(l.integ_id, r.integ_id),
            self.input
                .lattice
                .meet_integ(lc.link_integ_id, rc.link_integ_id),
        );
        self.set_bool(dst, pc_conf, pc_integ_opt, c, i, eq)?;
        Ok(())
    }

    #[inline(never)]
    fn exec_cap_narrow(
        &mut self,
        dst: u32,
        src: u32,
        target_right: CapRight,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let s = get_reg(&self.regs, src)?;
        let cap = as_cap(s.value.as_scalar()?)?;
        if !cap.right.allows_narrow_to(target_right) {
            return Err(FaultId::CapWidening);
        }
        let mut narrowed = cap.clone();
        narrowed.right = target_right;
        let (c, i) = (s.conf_id, s.integ_id);
        self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, ScalarValue::Cap(narrowed))?;
        Ok(())
    }

    #[inline(never)]
    fn exec_str_concat(
        &mut self,
        dst: u32,
        lhs: u32,
        rhs: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let (out_bytes, la, ra) = {
            let l = get_reg(&self.regs, lhs)?;
            let r = get_reg(&self.regs, rhs)?;
            let (lt, la) = as_utf8(l.value.as_scalar()?)?;
            let (rt, ra) = as_utf8(r.value.as_scalar()?)?;
            (lt.len().saturating_add(rt.len()), la, ra)
        };
        if out_bytes > MAX_VM_STRING_BYTES {
            return Err(FaultId::StringLengthExceeded);
        }
        let (c, i) = {
            let l = get_reg(&self.regs, lhs)?;
            let r = get_reg(&self.regs, rhs)?;
            self.join_two(l, r)?
        };
        self.charge_extra_fuel((out_bytes / 1024) as u32)?;
        let joined = {
            let l = get_reg(&self.regs, lhs)?;
            let r = get_reg(&self.regs, rhs)?;
            let (lt, _) = as_utf8(l.value.as_scalar()?)?;
            let (rt, _) = as_utf8(r.value.as_scalar()?)?;
            let mut buf = String::with_capacity(out_bytes);
            buf.push_str(lt);
            buf.push_str(rt);
            buf
        };
        self.set_scalar(
            dst,
            pc_conf,
            pc_integ_opt,
            c,
            i,
            ScalarValue::Utf8 {
                text: joined,
                is_ascii: la && ra,
            },
        )?;
        Ok(())
    }

    #[inline(never)]
    fn exec_select(
        &mut self,
        dst: u32,
        cond_reg: u32,
        when_true_reg: u32,
        when_false_reg: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let cr = get_reg(&self.regs, cond_reg)?;
        let cond = as_bool(cr.value.as_scalar()?)?;
        let tr = get_reg(&self.regs, when_true_reg)?;
        let fr = get_reg(&self.regs, when_false_reg)?;
        let chosen = if cond { tr } else { fr };
        let (c, i) = self.join_two(cr, chosen)?;
        let (conf_id, integ_id) = self.apply_pc(pc_conf, pc_integ_opt, c, i)?;
        self.write_reg(
            dst,
            SidecarValue {
                conf_id,
                integ_id,
                value: clone_runtime_val(&chosen.value),
            },
        );
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_mint_cap(
        &mut self,
        dst: u32,
        target_space_reg: u32,
        domain_tag: &str,
        right: CapRight,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let ts = get_reg(&self.regs, target_space_reg)?;
        let (target_space_did, _) = as_utf8(ts.value.as_scalar()?)?;
        let target_owned = owned_str(target_space_did);
        let (joined_conf, joined_integ) =
            self.apply_pc(pc_conf, pc_integ_opt, ts.conf_id, ts.integ_id)?;

        let mut w = ByteWriter::new();
        w.write_raw(b"cf-entity-v1\0");
        w.write_raw(self.input.event_id.as_bytes());
        w.write_u8(0);
        w.write_raw(domain_tag.as_bytes());
        w.write_u8(0);
        w.write_u64(self.mint_counter);
        self.mint_counter += 1;

        let hash = blake3_hash(&w.into_vec());
        let mut handle_id = owned_str("of:fid1:");
        handle_id.push_str(&hex_str(&hash[..16]));

        self.write_reg(
            dst,
            SidecarValue {
                conf_id: joined_conf,
                integ_id: joined_integ,
                value: RuntimeVal::Scalar(ScalarValue::Cap(CapabilityRef {
                    right,
                    handle_id,
                    target_space_did: target_owned,
                    grant_id: None,
                    link_conf_id: joined_conf,
                    link_integ_id: joined_integ,
                })),
            },
        );
        Ok(())
    }

    #[inline(never)]
    fn exec_cap_field(
        &mut self,
        dst: u32,
        src: u32,
        extract_handle: bool,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let s = get_reg(&self.regs, src)?;
        let cap = as_cap(s.value.as_scalar()?)?;
        let text = if extract_handle {
            owned_str(&cap.handle_id)
        } else {
            owned_str(&cap.target_space_did)
        };
        let c = self
            .input
            .lattice
            .join_conf_checked(s.conf_id, cap.link_conf_id)?;
        let i = self.input.lattice.meet_integ(s.integ_id, cap.link_integ_id);
        self.set_utf8(dst, pc_conf, pc_integ_opt, c, i, text)?;
        Ok(())
    }

    #[inline(never)]
    fn exec_utf8_unary(
        &mut self,
        inst: &SsaInstruction,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let (dst, src) = (inst.a, inst.b);
        let (in_bytes, is_ascii, c, i) = {
            let s = get_reg(&self.regs, src)?;
            let (text, is_ascii) = as_utf8(s.value.as_scalar()?)?;
            (text.len(), is_ascii, s.conf_id, s.integ_id)
        };
        if matches!(
            inst.op,
            SsaOp::RegexExtract | SsaOp::RegexExtractAll | SsaOp::RegexMatch
        ) {
            self.charge_extra_fuel((in_bytes / 1024) as u32)?;
        }
        let s = get_reg(&self.regs, src)?;
        let (text, _) = as_utf8(s.value.as_scalar()?)?;
        match inst.op {
            SsaOp::StrLenUtf16 => {
                let len = if is_ascii {
                    text.len() as i64
                } else {
                    text.encode_utf16().count() as i64
                };
                self.set_i64(dst, pc_conf, pc_integ_opt, c, i, len)?;
            }
            SsaOp::RegexExtract => {
                let prog = compile_regex(inst.extra.as_str()).map_err(|_| FaultId::InvalidRegex)?;
                let matched = regex_extract_nfa(&prog, text);
                self.set_utf8(dst, pc_conf, pc_integ_opt, c, i, matched)?;
            }
            SsaOp::RegexExtractAll => {
                let prog = compile_regex(inst.extra.as_str()).map_err(|_| FaultId::InvalidRegex)?;
                let matched = regex_extract_all_nfa(&prog, text);
                self.set_utf8(dst, pc_conf, pc_integ_opt, c, i, matched)?;
            }
            SsaOp::RegexMatch => {
                let prog = compile_regex(inst.extra.as_str()).map_err(|_| FaultId::InvalidRegex)?;
                let matched = regex_match_nfa(&prog, text);
                self.set_bool(dst, pc_conf, pc_integ_opt, c, i, matched)?;
            }
            SsaOp::StrTrim => {
                let trimmed = owned_str(trim_js_whitespace(text));
                self.set_utf8(dst, pc_conf, pc_integ_opt, c, i, trimmed)?;
            }
            SsaOp::StrToLower => {
                let lowered = lowercase_utf8(text);
                self.set_utf8(dst, pc_conf, pc_integ_opt, c, i, lowered)?;
            }
            SsaOp::Utf8ToI64 => {
                let parsed = parse_i64_dec(trim_js_whitespace(text));
                self.set_i64(dst, pc_conf, pc_integ_opt, c, i, parsed)?;
            }
            SsaOp::StrSplitCount => {
                let (count, _) = split_utf8_bytes(text, inst.extra.as_str(), None);
                self.set_i64(dst, pc_conf, pc_integ_opt, c, i, count)?;
            }
            _ => {
                let (count, _) = grapheme_scan(text, None);
                self.set_i64(dst, pc_conf, pc_integ_opt, c, i, count)?;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn exec_load_arg(
        &mut self,
        dst: u32,
        arg_index: u32,
        expected_type: SsaValueType,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let arg = &self.input.args[arg_index as usize];
        match (&arg.value, expected_type) {
            (RuntimeVal::Tuple(_), SsaValueType::Tuple) => {}
            (RuntimeVal::Scalar(s), ty) if s.matches_ssa_type(ty) => {}
            _ => {
                return Err(FaultId::ArgTypeMismatch);
            }
        }
        let (conf_id, integ_id) =
            self.apply_pc(pc_conf, pc_integ_opt, arg.conf_id, arg.integ_id)?;
        let value = match (&arg.value, expected_type) {
            (RuntimeVal::Scalar(ScalarValue::CrdtText(text)), SsaValueType::Utf8) => {
                RuntimeVal::Scalar(ScalarValue::utf8(owned_str(text)))
            }
            _ => clone_runtime_val(&arg.value),
        };
        self.write_reg(
            dst,
            SidecarValue {
                conf_id,
                integ_id,
                value,
            },
        );
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_str_part_at(
        &mut self,
        dst: u32,
        src: u32,
        sep: Option<&str>,
        index_reg: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let s = get_reg(&self.regs, src)?;
        let ir = get_reg(&self.regs, index_reg)?;
        let (text, _) = as_utf8(s.value.as_scalar()?)?;
        let idx = as_i64(ir.value.as_scalar()?)?;
        let part = if text.is_empty() || idx < 0 {
            String::new()
        } else if let Ok(u) = usize::try_from(idx) {
            match sep {
                Some(sp) => split_utf8_bytes(text, sp, Some(u)).1,
                None => grapheme_scan(text, Some(u)).1,
            }
        } else {
            String::new()
        };
        let (c, i) = self.join_two(s, ir)?;
        self.set_utf8(dst, pc_conf, pc_integ_opt, c, i, part)?;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_str_index_of(
        &mut self,
        dst: u32,
        src: u32,
        needle_reg: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let s = get_reg(&self.regs, src)?;
        let nr = get_reg(&self.regs, needle_reg)?;
        let (hay, _) = as_utf8(s.value.as_scalar()?)?;
        let (needle, _) = as_utf8(nr.value.as_scalar()?)?;
        let idx = find_utf8_char_index(hay, needle);
        let (c, i) = self.join_two(s, nr)?;
        self.set_i64(dst, pc_conf, pc_integ_opt, c, i, idx)?;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_str_replace_all(
        &mut self,
        dst: u32,
        src: u32,
        from_reg: u32,
        to_reg: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), FaultId> {
        let out_bytes = {
            let s = get_reg(&self.regs, src)?;
            let fr = get_reg(&self.regs, from_reg)?;
            let tr = get_reg(&self.regs, to_reg)?;
            let (src_text, _) = as_utf8(s.value.as_scalar()?)?;
            let (from_text, _) = as_utf8(fr.value.as_scalar()?)?;
            let (to_text, _) = as_utf8(tr.value.as_scalar()?)?;
            checked_replace_all_len(src_text, from_text, to_text)
                .ok_or(FaultId::StringLengthExceeded)?
        };
        if out_bytes > MAX_VM_STRING_BYTES {
            return Err(FaultId::StringLengthExceeded);
        }
        let (c2, i2) = {
            let s = get_reg(&self.regs, src)?;
            let fr = get_reg(&self.regs, from_reg)?;
            let tr = get_reg(&self.regs, to_reg)?;
            let c1 = self
                .input
                .lattice
                .join_conf_checked(s.conf_id, fr.conf_id)?;
            let c2 = self.input.lattice.join_conf_checked(c1, tr.conf_id)?;
            let i1 = self.input.lattice.meet_integ(s.integ_id, fr.integ_id);
            let i2 = self.input.lattice.meet_integ(i1, tr.integ_id);
            (c2, i2)
        };
        self.charge_extra_fuel((out_bytes / 1024) as u32)?;
        let replaced = {
            let s = get_reg(&self.regs, src)?;
            let fr = get_reg(&self.regs, from_reg)?;
            let tr = get_reg(&self.regs, to_reg)?;
            let (src_text, _) = as_utf8(s.value.as_scalar()?)?;
            let (from_text, _) = as_utf8(fr.value.as_scalar()?)?;
            let (to_text, _) = as_utf8(tr.value.as_scalar()?)?;
            replace_all_utf8(src_text, from_text, to_text, out_bytes)
        };
        self.set_utf8(dst, pc_conf, pc_integ_opt, c2, i2, replaced)?;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_relation_keys(
        &mut self,
        dst: u32,
        relation_id: u32,
        prefix_reg: u32,
        limit: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), StepError> {
        let pr = get_reg(&self.regs, prefix_reg)?;
        let (prefix, _) = as_utf8(pr.value.as_scalar()?)?;
        let prefix_conf = pr.conf_id;
        let prefix_integ = pr.integ_id;

        let mut found_scan = None;
        for ((r, p, l), val) in &self.input.relation_key_scans {
            if *r == relation_id && p == prefix && *l == limit {
                found_scan = Some(val);
                break;
            }
        }
        let Some((base_keys, base_conf, base_integ)) = found_scan else {
            self.pending_needs_relation_keys = Some((relation_id, owned_str(prefix), limit));
            return Err(StepError::NeedsRelationKeys);
        };

        let extra_fuel = base_keys
            .len()
            .saturating_add(self.overlay.entries.len())
            .min(u32::MAX as usize) as u32;
        if extra_fuel > self.fuel_remaining {
            self.fuel_used = self.func.max_fuel;
            self.fuel_remaining = 0;
            return Err(StepError::Fault(FaultId::FuelExhausted));
        }
        self.fuel_remaining -= extra_fuel;
        self.fuel_used += extra_fuel;

        let mut conf = self
            .input
            .lattice
            .join_conf_checked(*base_conf, prefix_conf)?;
        let mut integ = self.input.lattice.meet_integ(*base_integ, prefix_integ);
        let mut result_keys: Vec<String> = Vec::new();
        for k in base_keys {
            if k.as_bytes().starts_with(prefix.as_bytes())
                && !matches!(
                    self.overlay.get_by_ref(relation_id, k),
                    Some(OverlayEntry::Deleted { .. })
                )
            {
                result_keys.push(owned_str(k));
            }
        }
        for ((rel, pk), entry) in &self.overlay.entries {
            if *rel == relation_id && pk.as_bytes().starts_with(prefix.as_bytes()) {
                match entry {
                    OverlayEntry::Written(t) => {
                        conf = self
                            .input
                            .lattice
                            .join_conf_checked(conf, t.header.shape_conf_id)?;
                        integ = self
                            .input
                            .lattice
                            .meet_integ(integ, t.header.derived_integ_id);
                        result_keys.push(owned_str(pk));
                    }
                    OverlayEntry::Deleted { conf_id, integ_id } => {
                        conf = self.input.lattice.join_conf_checked(conf, *conf_id)?;
                        integ = self.input.lattice.meet_integ(integ, *integ_id);
                    }
                }
            }
        }
        sort_dedup_strings(&mut result_keys);
        if result_keys.len() > limit as usize {
            result_keys.truncate(limit as usize);
        }

        let mut joined = String::new();
        for (idx, item) in result_keys.iter().enumerate() {
            if idx > 0 {
                joined.push('\n');
            }
            joined.push_str(item);
        }
        self.set_utf8(dst, pc_conf, pc_integ_opt, conf, integ, joined)?;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn step(&mut self, pc: usize) -> Result<u32, StepError> {
        let inst = self.func.instructions.get(pc).ok_or(FaultId::InvalidPc)?;

        let (pc_conf, pc_integ_opt) =
            current_pc_label(&self.pc_stack, self.exit_taint_conf, &self.input.lattice)?;
        let mut next_pc = (pc + 1) as u32;
        let (a, b, c, d) = (inst.a, inst.b, inst.c, inst.d);
        match inst.op {
            SsaOp::ConstNull => {
                self.set_scalar(a, pc_conf, pc_integ_opt, 0, 0, ScalarValue::Null)?;
            }
            SsaOp::ConstBool => {
                self.set_bool(a, pc_conf, pc_integ_opt, 0, 0, b != 0)?;
            }
            SsaOp::ConstI64 => {
                self.set_i64(a, pc_conf, pc_integ_opt, 0, 0, inst.extra.as_i64())?;
            }
            SsaOp::ConstF64 => {
                self.set_scalar(
                    a,
                    pc_conf,
                    pc_integ_opt,
                    0,
                    0,
                    ScalarValue::F64(canonicalize_f64(inst.extra.as_f64())),
                )?;
            }
            SsaOp::ConstUtf8 => {
                self.set_utf8(
                    a,
                    pc_conf,
                    pc_integ_opt,
                    0,
                    0,
                    owned_str(inst.extra.as_str()),
                )?;
            }
            SsaOp::LoadArg => {
                self.exec_load_arg(a, b, inst.ty, pc_conf, pc_integ_opt)?;
            }
            SsaOp::AddI64
            | SsaOp::SubI64
            | SsaOp::MulI64
            | SsaOp::DivI64
            | SsaOp::RemI64
            | SsaOp::LtI64
            | SsaOp::LeI64 => {
                self.exec_i64_binop(inst.op, a, b, c, pc_conf, pc_integ_opt)?;
            }
            SsaOp::AddF64
            | SsaOp::SubF64
            | SsaOp::MulF64
            | SsaOp::DivF64
            | SsaOp::LtF64
            | SsaOp::LeF64 => {
                self.exec_f64_binop(inst.op, a, b, c, pc_conf, pc_integ_opt)?;
            }
            SsaOp::Eq => {
                let l = get_reg(&self.regs, b)?;
                let r = get_reg(&self.regs, c)?;
                let eq = scalar_eq(l.value.as_scalar()?, r.value.as_scalar()?)?;
                let (jc, ji) = self.join_two(l, r)?;
                self.set_bool(a, pc_conf, pc_integ_opt, jc, ji, eq)?;
            }
            SsaOp::AndBool | SsaOp::OrBool => {
                let l = get_reg(&self.regs, b)?;
                let r = get_reg(&self.regs, c)?;
                let lv = as_bool(l.value.as_scalar()?)?;
                let rv = as_bool(r.value.as_scalar()?)?;
                let res = if inst.op == SsaOp::AndBool {
                    lv && rv
                } else {
                    lv || rv
                };
                let (jc, ji) = self.join_two(l, r)?;
                self.set_bool(a, pc_conf, pc_integ_opt, jc, ji, res)?;
            }
            SsaOp::NotBool => {
                let s = get_reg(&self.regs, b)?;
                let sv = as_bool(s.value.as_scalar()?)?;
                let (sc, si) = (s.conf_id, s.integ_id);
                self.set_bool(a, pc_conf, pc_integ_opt, sc, si, !sv)?;
            }
            SsaOp::StrConcat => {
                self.exec_str_concat(a, b, c, pc_conf, pc_integ_opt)?;
            }
            SsaOp::StrSliceUtf16 => {
                self.exec_str_slice(a, b, c, d, true, pc_conf, pc_integ_opt)?;
            }
            SsaOp::StrLenUtf16
            | SsaOp::RegexExtract
            | SsaOp::RegexExtractAll
            | SsaOp::RegexMatch
            | SsaOp::StrTrim
            | SsaOp::StrToLower
            | SsaOp::Utf8ToI64
            | SsaOp::StrSplitCount
            | SsaOp::StrGraphemeCount => {
                self.exec_utf8_unary(inst, pc_conf, pc_integ_opt)?;
            }
            SsaOp::CapEq => {
                self.exec_cap_eq(a, b, c, pc_conf, pc_integ_opt)?;
            }
            SsaOp::CapNarrow => {
                self.exec_cap_narrow(a, b, inst.right, pc_conf, pc_integ_opt)?;
            }
            SsaOp::SeededRandU64 => {
                let val = derive_seeded_rand(
                    &self.input.event_id,
                    inst.extra.as_str(),
                    self.rand_counter,
                );
                self.rand_counter += 1;
                self.set_i64(a, pc_conf, pc_integ_opt, 0, 0, val)?;
            }
            SsaOp::TupleGet => {
                self.exec_tuple_get(a, b, c as u16, Some(inst.ty), pc_conf, pc_integ_opt)?;
            }
            SsaOp::ReadTuple => {
                self.exec_keyed_tuple_op(0, a, b, c, pc_conf, pc_integ_opt)?;
            }
            SsaOp::WriteTuple => {
                self.exec_write_tuple(a, b, inst.extra.as_slots(), c, pc_conf, pc_integ_opt)?;
            }
            SsaOp::DeleteTuple => {
                let kr = get_reg(&self.regs, b)?;
                let (pk, _) = as_utf8(kr.value.as_scalar()?)?;
                let (existence_conf, existence_integ) =
                    self.apply_pc(pc_conf, pc_integ_opt, kr.conf_id, kr.integ_id)?;
                if !self.input.lattice.can_flow_conf(existence_conf, c) {
                    return Err(StepError::Fault(FaultId::DeleteConfLeak));
                }
                self.overlay.insert(
                    (a, owned_str(pk)),
                    OverlayEntry::Deleted {
                        conf_id: existence_conf,
                        integ_id: existence_integ,
                    },
                );
            }
            SsaOp::StageOutbox => {
                self.exec_stage_outbox(inst.extra.as_str(), a, b, c, d, pc_conf, pc_integ_opt)?;
            }
            SsaOp::PcPush => {
                let cr = get_reg(&self.regs, a)?;
                let _ = as_bool(cr.value.as_scalar()?)?;
                self.pc_stack
                    .push(((cr.conf_id as u64) << 32) | (cr.integ_id as u64));
            }
            SsaOp::PcPop => {
                if self.pc_stack.pop().is_none() {
                    return Err(StepError::Fault(FaultId::UnbalancedPcPop));
                }
            }
            SsaOp::Select => {
                self.exec_select(a, b, c, d, pc_conf, pc_integ_opt)?;
            }
            SsaOp::BranchIfNot => {
                let (cond, cond_conf) = {
                    let cr = get_reg(&self.regs, a)?;
                    (as_bool(cr.value.as_scalar()?)?, cr.conf_id)
                };
                if !self.input.lattice.can_flow_conf(cond_conf, pc_conf) {
                    return Err(StepError::Fault(FaultId::UnprotectedSecretBranch));
                }
                if branch_spans_exit(&self.func.instructions, pc, b as usize) {
                    let (eff_conf, _) = self.apply_pc(pc_conf, pc_integ_opt, cond_conf, 0)?;
                    self.taint_exit_conf(eff_conf)?;
                }
                if !cond {
                    next_pc = b;
                }
            }
            SsaOp::Ret => {
                next_pc = u32::MAX;
            }
            SsaOp::TupleExists => {
                self.exec_keyed_tuple_op(1, a, b, c, pc_conf, pc_integ_opt)?;
            }
            SsaOp::TupleSlotIsNull => {
                self.exec_tuple_get(a, b, c as u16, None, pc_conf, pc_integ_opt)?;
            }
            SsaOp::ArgIsNull => {
                let arg = self
                    .input
                    .args
                    .get(b as usize)
                    .ok_or(FaultId::ArgIndexOutOfBounds)?;
                let is_null = matches!(arg.value, RuntimeVal::Scalar(ScalarValue::Null));
                self.set_bool(a, pc_conf, pc_integ_opt, arg.conf_id, arg.integ_id, is_null)?;
            }
            SsaOp::AssertTrue => {
                let (cond, cond_conf) = {
                    let cr = get_reg(&self.regs, a)?;
                    (as_bool(cr.value.as_scalar()?)?, cr.conf_id)
                };
                let (eff_conf, _) = self.apply_pc(pc_conf, pc_integ_opt, cond_conf, 0)?;
                self.taint_exit_conf(eff_conf)?;
                if !cond {
                    let (error_code, message) = inst.extra.as_str_pair();
                    self.pending_dynamic_fault = Some(VmFault::dynamic(
                        owned_str(error_code),
                        owned_str(message),
                        eff_conf,
                    ));
                    return Err(StepError::DynamicFault);
                }
            }
            SsaOp::I64ToUtf8 => {
                let s = get_reg(&self.regs, b)?;
                let n = as_i64(s.value.as_scalar()?)?;
                let (sc, si) = (s.conf_id, s.integ_id);
                self.set_utf8(a, pc_conf, pc_integ_opt, sc, si, format_i64_dec(n))?;
            }
            SsaOp::I64ToF64 => {
                let s = get_reg(&self.regs, b)?;
                let n = as_i64(s.value.as_scalar()?)?;
                let (sc, si) = (s.conf_id, s.integ_id);
                self.set_scalar(
                    a,
                    pc_conf,
                    pc_integ_opt,
                    sc,
                    si,
                    ScalarValue::F64(canonicalize_f64(n as f64)),
                )?;
            }
            SsaOp::F64ToI64 => {
                let s = get_reg(&self.regs, b)?;
                let f = canonicalize_f64(as_f64(s.value.as_scalar()?)?);
                let (sc, si) = (s.conf_id, s.integ_id);
                self.set_i64(a, pc_conf, pc_integ_opt, sc, si, f64_to_i64_sat(f))?;
            }
            SsaOp::StrSplitAt => {
                self.exec_str_part_at(a, b, Some(inst.extra.as_str()), c, pc_conf, pc_integ_opt)?;
            }
            SsaOp::StrGraphemeAt => {
                self.exec_str_part_at(a, b, None, c, pc_conf, pc_integ_opt)?;
            }
            SsaOp::StrCodepointSlice => {
                self.exec_str_slice(a, b, c, d, false, pc_conf, pc_integ_opt)?;
            }
            SsaOp::StrIndexOf => {
                self.exec_str_index_of(a, b, c, pc_conf, pc_integ_opt)?;
            }
            SsaOp::StrReplaceAll => {
                self.exec_str_replace_all(a, b, c, d, pc_conf, pc_integ_opt)?;
            }
            SsaOp::RelationKeys => {
                self.exec_relation_keys(a, b, c, d, pc_conf, pc_integ_opt)?;
            }
            SsaOp::TupleAuthorDid => {
                self.exec_keyed_tuple_op(2, a, b, c, pc_conf, pc_integ_opt)?;
            }
            SsaOp::CallerHasClearance => {
                let cleared = b == 0 || self.input.cleared_conf_ids.contains(&b);
                self.write_reg(
                    a,
                    SidecarValue {
                        conf_id: pc_conf,
                        integ_id: pc_integ_opt.unwrap_or(0),
                        value: RuntimeVal::Scalar(ScalarValue::Bool(cleared)),
                    },
                );
            }
            SsaOp::MintCap => {
                self.exec_mint_cap(a, b, inst.extra.as_str(), inst.right, pc_conf, pc_integ_opt)?;
            }
            SsaOp::CapHandleId => {
                self.exec_cap_field(a, b, true, pc_conf, pc_integ_opt)?;
            }
            SsaOp::CapTargetSpace => {
                self.exec_cap_field(a, b, false, pc_conf, pc_integ_opt)?;
            }
            SsaOp::MakeTuple => {
                self.exec_make_tuple(a, b, c, inst.extra.as_slots(), pc_conf, pc_integ_opt)?;
            }
        }
        Ok(next_pc)
    }
}

#[inline(never)]
fn make_fault_output(fault: VmFault, fuel_used: u32) -> VmExecutionOutput {
    VmExecutionOutput {
        ok: false,
        fuel_used,
        return_value: None,
        written_tuples: vec![],
        deleted_keys: vec![],
        staged_outbox: vec![],
        fault: Some(fault),
        needs_tuple: None,
        needs_relation_keys: None,
    }
}

#[inline(never)]
fn make_needs_tuple_output(
    relation_id: u32,
    primary_key: String,
    fuel_used: u32,
) -> VmExecutionOutput {
    VmExecutionOutput {
        ok: false,
        fuel_used,
        return_value: None,
        written_tuples: vec![],
        deleted_keys: vec![],
        staged_outbox: vec![],
        fault: None,
        needs_tuple: Some((relation_id, primary_key)),
        needs_relation_keys: None,
    }
}

#[inline(never)]
fn make_needs_relation_keys_output(
    relation_id: u32,
    prefix: String,
    limit: u32,
    fuel_used: u32,
) -> VmExecutionOutput {
    VmExecutionOutput {
        ok: false,
        fuel_used,
        return_value: None,
        written_tuples: vec![],
        deleted_keys: vec![],
        staged_outbox: vec![],
        fault: None,
        needs_tuple: None,
        needs_relation_keys: Some((relation_id, prefix, limit)),
    }
}

#[cold]
#[inline(never)]
pub fn execute_ssa_function(input: &VmExecutionInput) -> VmExecutionOutput {
    if let Err(verr) = verify_ssa_function(&input.func) {
        return make_fault_output(VmFault::new(verr.code, verr.message), 0);
    }
    execute_preverified_ssa_function(&input.func, input)
}

pub fn execute_preverified_ssa_function(
    func: &TypedSsaFunction,
    input: &VmExecutionInput,
) -> VmExecutionOutput {
    if input.args.len() != func.param_types.len() {
        return make_fault_output(VmFault::new("TypeMismatch", "argument count mismatch"), 0);
    }

    let mut state = VmState {
        func,
        input,
        regs: vec![None; func.register_count as usize],
        pc_stack: Vec::new(),
        exit_taint_conf: 0,
        overlay: SortedMap::new(),
        staged_outbox: Vec::new(),
        rand_counter: 0,
        mint_counter: 0,
        op_idx_counter: 0,
        fuel_remaining: func.max_fuel,
        fuel_used: 0,
        pending_dynamic_fault: None,
        pending_needs_tuple: None,
        pending_needs_relation_keys: None,
    };

    let mut pc: usize = 0;

    loop {
        if state.fuel_remaining == 0 {
            let fault_conf =
                current_pc_label(&state.pc_stack, state.exit_taint_conf, &input.lattice)
                    .map_or(state.exit_taint_conf, |(c, _)| c);
            return make_fault_output(
                VmFault::with_conf("FuelExhausted", "instruction fuel exhausted", fault_conf),
                state.fuel_used,
            );
        }
        state.fuel_remaining -= 1;
        state.fuel_used += 1;

        match state.step(pc) {
            Err(StepError::Fault(fid)) => {
                let (c, m) = fault_id_info(fid);
                let fault_conf =
                    current_pc_label(&state.pc_stack, state.exit_taint_conf, &input.lattice)
                        .map_or(state.exit_taint_conf, |(fc, _)| fc);
                return make_fault_output(VmFault::with_conf(c, m, fault_conf), state.fuel_used);
            }
            Err(StepError::DynamicFault) => {
                let fault = state
                    .pending_dynamic_fault
                    .unwrap_or_else(|| VmFault::new("AssertionFailed", "assert_true failed"));
                return make_fault_output(fault, state.fuel_used);
            }
            Err(StepError::NeedsTuple) => {
                let (rel, pk) = state.pending_needs_tuple.unwrap_or((0, String::new()));
                return make_needs_tuple_output(rel, pk, state.fuel_used);
            }
            Err(StepError::NeedsRelationKeys) => {
                let (rel, prefix, lim) =
                    state
                        .pending_needs_relation_keys
                        .unwrap_or((0, String::new(), 0));
                return make_needs_relation_keys_output(rel, prefix, lim, state.fuel_used);
            }
            Ok(next_pc) if next_pc != u32::MAX => pc = next_pc as usize,
            Ok(_) => {
                let ret_inst = &func.instructions[pc];
                if ret_inst.op != SsaOp::Ret {
                    return make_fault_output(
                        VmFault::new("InvalidState", "expected ret"),
                        state.fuel_used,
                    );
                }
                let (pc_conf, pc_integ_opt) = match current_pc_label(
                    &state.pc_stack,
                    state.exit_taint_conf,
                    &input.lattice,
                ) {
                    Ok(pair) => pair,
                    Err(fid) => {
                        let (c, m) = fault_id_info(fid);
                        return make_fault_output(
                            VmFault::with_conf(c, m, state.exit_taint_conf),
                            state.fuel_used,
                        );
                    }
                };
                let ret_val = match get_reg(&state.regs, ret_inst.a) {
                    Ok(v) => match state.apply_pc(pc_conf, pc_integ_opt, v.conf_id, v.integ_id) {
                        Ok((conf_id, integ_id)) => SidecarValue {
                            conf_id,
                            integ_id,
                            value: clone_runtime_val(&v.value),
                        },
                        Err(fid) => {
                            let (c, m) = fault_id_info(fid);
                            return make_fault_output(
                                VmFault::with_conf(c, m, pc_conf),
                                state.fuel_used,
                            );
                        }
                    },
                    Err(fid) => {
                        let (c, m) = fault_id_info(fid);
                        return make_fault_output(
                            VmFault::with_conf(c, m, pc_conf),
                            state.fuel_used,
                        );
                    }
                };
                let mut written_tuples = Vec::new();
                let mut deleted_keys = Vec::new();
                for (key, entry) in state.overlay.into_vec() {
                    match entry {
                        OverlayEntry::Written(t) => written_tuples.push(t),
                        OverlayEntry::Deleted { .. } => deleted_keys.push(key),
                    }
                }
                return VmExecutionOutput {
                    ok: true,
                    fuel_used: state.fuel_used,
                    return_value: Some(ret_val),
                    written_tuples,
                    deleted_keys,
                    staged_outbox: state.staged_outbox,
                    fault: None,
                    needs_tuple: None,
                    needs_relation_keys: None,
                };
            }
        }
    }
}

#[inline(never)]
fn branch_spans_exit(instructions: &[SsaInstruction], pc: usize, target_pc: usize) -> bool {
    if target_pc <= pc + 1 || target_pc > instructions.len() {
        return false;
    }
    let mut scan_end = target_pc;
    let last_in_then = &instructions[target_pc - 1];
    if last_in_then.op == SsaOp::BranchIfNot {
        let else_end = last_in_then.b as usize;
        if else_end > target_pc && else_end <= instructions.len() {
            scan_end = else_end;
        }
    }
    for inst in &instructions[pc + 1..scan_end] {
        if matches!(inst.op, SsaOp::Ret | SsaOp::AssertTrue) {
            return true;
        }
    }
    false
}

#[inline(never)]
fn current_pc_label(
    pc_stack: &[u64],
    exit_taint_conf: u32,
    lattice: &LatticeTable,
) -> Result<(u32, Option<u32>), FaultId> {
    let mut conf = exit_taint_conf;
    let mut integ: Option<u32> = None;
    for &packed in pc_stack {
        let c = (packed >> 32) as u32;
        let i = packed as u32;
        conf = lattice.join_conf_checked(conf, c)?;
        integ = Some(match integ {
            None => i,
            Some(prev) => lattice.meet_integ(prev, i),
        });
    }
    Ok((conf, integ))
}

#[inline(never)]
pub fn derive_seeded_rand(event_id: &str, domain_tag: &str, rand_counter: u64) -> i64 {
    let mut w = ByteWriter::with_capacity(16 + event_id.len() + domain_tag.len());
    w.write_str(event_id);
    w.write_str(domain_tag);
    w.write_u64(rand_counter);
    let hash = blake3_hash(&w.into_vec());
    let mut z = u64::from_le_bytes([
        hash[0], hash[1], hash[2], hash[3], hash[4], hash[5], hash[6], hash[7],
    ]);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;
    z as i64
}

#[inline(never)]
fn get_reg(regs: &[Option<SidecarValue>], reg: u32) -> Result<&SidecarValue, FaultId> {
    regs.get(reg as usize)
        .and_then(|o| o.as_ref())
        .ok_or(FaultId::UninitializedRegister)
}

#[cold]
#[inline(never)]
fn lowercase_utf8(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        for lower in ch.to_lowercase() {
            out.push(lower);
        }
    }
    out
}

#[inline(never)]
fn div_mod_10(v: u64) -> (u64, u8) {
    (v / 10, (v % 10) as u8)
}

#[cold]
#[inline(never)]
fn push_u64_dec(out: &mut String, mut val: u64) {
    if val == 0 {
        out.push('0');
        return;
    }
    let mut buf = [b'0'; 20];
    let mut pos = 20usize;
    while val > 0 {
        pos -= 1;
        let (q, rem) = div_mod_10(val);
        buf[pos] = b'0' + rem;
        val = q;
    }
    out.push_str(str_from_utf8(&buf[pos..]));
}

#[inline(never)]
fn format_i64_dec(val: i64) -> String {
    let mut out = String::new();
    if val < 0 {
        out.push('-');
    }
    push_u64_dec(&mut out, val.unsigned_abs());
    out
}

#[inline(never)]
fn parse_i64_dec(trimmed: &str) -> i64 {
    let bytes = trimmed.as_bytes();
    if bytes.is_empty() {
        return 0;
    }
    let (neg, start) = match bytes[0] {
        b'-' => (true, 1usize),
        b'+' => (false, 1usize),
        _ => (false, 0usize),
    };
    if start >= bytes.len() {
        return 0;
    }
    let mut acc: u64 = 0;
    for &b in &bytes[start..] {
        if !b.is_ascii_digit() {
            return 0;
        }
        let Some(next) = acc
            .checked_mul(10)
            .and_then(|v| v.checked_add((b - b'0') as u64))
        else {
            return 0;
        };
        acc = next;
    }
    if neg {
        const MIN_MAG: u64 = (i64::MAX as u64) + 1;
        if acc == MIN_MAG {
            i64::MIN
        } else if acc < MIN_MAG {
            -(acc as i64)
        } else {
            0
        }
    } else if acc <= i64::MAX as u64 {
        acc as i64
    } else {
        0
    }
}

fn is_js_trim_whitespace_cp(cp: u32) -> bool {
    matches!(
        cp,
        0x0009..=0x000D
            | 0x0020
            | 0x00A0
            | 0x1680
            | 0x2000..=0x200A
            | 0x2028
            | 0x2029
            | 0x202F
            | 0x205F
            | 0x3000
            | 0xFEFF
    )
}

#[inline(never)]
fn trim_js_whitespace(text: &str) -> &str {
    for (start, ch) in text.char_indices() {
        if !is_js_trim_whitespace_cp(ch as u32) {
            let mut end = text.len();
            for (ridx, rch) in text.char_indices().rev() {
                if !is_js_trim_whitespace_cp(rch as u32) {
                    end = ridx + rch.len_utf8();
                    break;
                }
            }
            return str_from_utf8(&text.as_bytes()[start..end]);
        }
    }
    ""
}

#[inline(never)]
fn split_utf8_bytes(text: &str, sep: &str, target_idx: Option<usize>) -> (i64, String) {
    if text.is_empty() {
        return (0, String::new());
    }
    let hay = text.as_bytes();
    let needle = sep.as_bytes();
    if needle.is_empty() {
        return (0, String::new());
    }
    let mut count: usize = 0;
    let mut start: usize = 0;
    let mut cursor: usize = 0;
    while cursor + needle.len() <= hay.len() {
        if &hay[cursor..cursor + needle.len()] == needle {
            if target_idx == Some(count) {
                let s = owned_str(str_from_utf8(&hay[start..cursor]));
                return ((count + 1) as i64, s);
            }
            count += 1;
            cursor += needle.len();
            start = cursor;
        } else {
            cursor += 1;
        }
    }
    let found = if target_idx == Some(count) {
        owned_str(str_from_utf8(&hay[start..]))
    } else {
        String::new()
    };
    ((count + 1) as i64, found)
}

#[inline(never)]
fn f64_to_i64_sat(v: f64) -> i64 {
    if v.is_nan() {
        0
    } else if v >= 9_223_372_036_854_775_808.0 {
        i64::MAX
    } else if v <= -9_223_372_036_854_775_808.0 {
        i64::MIN
    } else {
        v as i64
    }
}

fn is_regional_indicator(cp: u32) -> bool {
    (0x1F1E6..=0x1F1FF).contains(&cp)
}

fn is_grapheme_extend(cp: u32) -> bool {
    matches!(
        cp,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0x1F3FB..=0x1F3FF
            | 0xE0020..=0xE007F
            | 0xE0100..=0xE01EF
    )
}

/// Segments `text` deterministically into extended Unicode grapheme clusters,
/// returning `(total_count, cluster_at_target_idx)` when `target_idx` is `None`
/// or `(idx + 1, cluster)` upon hitting `Some(idx)`.
#[cold]
#[inline(never)]
pub fn grapheme_scan(text: &str, target_idx: Option<usize>) -> (i64, String) {
    let chars = collect_chars(text);
    let n = chars.len();
    let mut i = 0usize;
    let mut count = 0usize;
    while i < n {
        let start = i;
        let cp = chars[i] as u32;
        i += 1;
        if cp == 0x000D {
            if i < n && (chars[i] as u32) == 0x000A {
                i += 1;
            }
        } else if cp == 0x000A {
            // Standalone LF forms a single cluster.
        } else if is_regional_indicator(cp) {
            if i < n && is_regional_indicator(chars[i] as u32) {
                i += 1;
            }
        } else {
            loop {
                while i < n && is_grapheme_extend(chars[i] as u32) {
                    i += 1;
                }
                if i + 1 < n && (chars[i] as u32) == 0x200D && !matches!(chars[i + 1], '\r' | '\n')
                {
                    let next_cp = chars[i + 1] as u32;
                    i += 2;
                    if is_regional_indicator(next_cp)
                        && i < n
                        && is_regional_indicator(chars[i] as u32)
                    {
                        i += 1;
                    }
                    continue;
                }
                break;
            }
        }
        if target_idx == Some(count) {
            return ((count + 1) as i64, chars_to_string(&chars[start..i]));
        }
        count += 1;
    }
    (count as i64, String::new())
}

#[inline(never)]
fn find_utf8_char_index(hay: &str, needle: &str) -> i64 {
    let nb = needle.as_bytes();
    if nb.is_empty() {
        return 0;
    }
    let hb = hay.as_bytes();
    if nb.len() > hb.len() {
        return -1;
    }
    let mut char_idx: i64 = 0;
    let end = hb.len() - nb.len();
    for i in 0..=end {
        if (hb[i] & 0xC0) != 0x80 {
            if &hb[i..i + nb.len()] == nb {
                return char_idx;
            }
            char_idx += 1;
        }
    }
    -1
}

#[inline(never)]
fn checked_replace_all_len(src: &str, from: &str, to: &str) -> Option<usize> {
    let fb = from.as_bytes();
    let sb = src.as_bytes();
    if fb.is_empty() {
        return Some(sb.len());
    }
    let mut match_count = 0usize;
    let mut cursor = 0usize;
    while cursor + fb.len() <= sb.len() {
        if &sb[cursor..cursor + fb.len()] == fb {
            match_count += 1;
            cursor += fb.len();
        } else {
            cursor += 1;
        }
    }
    let retained = sb.len() - match_count * fb.len();
    let added = match_count.checked_mul(to.len())?;
    retained.checked_add(added)
}

#[inline(never)]
fn replace_all_utf8(src: &str, from: &str, to: &str, capacity: usize) -> String {
    let fb = from.as_bytes();
    if fb.is_empty() {
        return owned_str(src);
    }
    let sb = src.as_bytes();
    let mut out = String::with_capacity(capacity);
    let mut start = 0usize;
    let mut cursor = 0usize;
    while cursor + fb.len() <= sb.len() {
        if &sb[cursor..cursor + fb.len()] == fb {
            out.push_str(str_from_utf8(&sb[start..cursor]));
            out.push_str(to);
            cursor += fb.len();
            start = cursor;
        } else {
            cursor += 1;
        }
    }
    out.push_str(str_from_utf8(&sb[start..]));
    out
}

#[cold]
#[inline(never)]
fn sort_dedup_strings(keys: &mut Vec<String>) {
    let n = keys.len();
    let mut gap = n / 2;
    while gap > 0 {
        for i in gap..n {
            let mut j = i;
            while j >= gap && keys[j - gap].as_bytes() > keys[j].as_bytes() {
                keys.swap(j - gap, j);
                j -= gap;
            }
        }
        gap /= 2;
    }
    let mut write = 0usize;
    for read in 0..keys.len() {
        if write == 0 || keys[read] != keys[write - 1] {
            if read != write {
                keys.swap(write, read);
            }
            write += 1;
        }
    }
    keys.truncate(write);
}

#[inline(never)]
fn as_bool(s: &ScalarValue) -> Result<bool, FaultId> {
    match s {
        ScalarValue::Bool(b) => Ok(*b),
        _ => Err(FaultId::ExpectedBool),
    }
}

#[inline(never)]
fn as_i64(s: &ScalarValue) -> Result<i64, FaultId> {
    match s {
        ScalarValue::I64(n) => Ok(*n),
        _ => Err(FaultId::ExpectedI64),
    }
}

#[inline(never)]
fn as_f64(s: &ScalarValue) -> Result<f64, FaultId> {
    match s {
        ScalarValue::F64(f) => Ok(*f),
        _ => Err(FaultId::ExpectedF64),
    }
}

#[inline(never)]
fn as_utf8(s: &ScalarValue) -> Result<(&str, bool), FaultId> {
    match s {
        ScalarValue::Utf8 { text, is_ascii } => Ok((text.as_str(), *is_ascii)),
        ScalarValue::CrdtText(text) => Ok((text.as_str(), text.is_ascii())),
        _ => Err(FaultId::ExpectedUtf8),
    }
}

#[inline(never)]
fn as_cap(s: &ScalarValue) -> Result<&CapabilityRef, FaultId> {
    match s {
        ScalarValue::Cap(c) => Ok(c),
        _ => Err(FaultId::ExpectedCap),
    }
}

#[inline(never)]
fn scalar_eq(a: &ScalarValue, b: &ScalarValue) -> Result<bool, FaultId> {
    match (a, b) {
        (ScalarValue::Null, ScalarValue::Null) => Ok(true),
        (ScalarValue::Bool(x), ScalarValue::Bool(y)) => Ok(x == y),
        (ScalarValue::I64(x), ScalarValue::I64(y)) => Ok(x == y),
        (ScalarValue::F64(x), ScalarValue::F64(y)) => Ok(x == y),
        (
            ScalarValue::Decimal128 {
                mantissa: xm,
                scale: xs,
            },
            ScalarValue::Decimal128 {
                mantissa: ym,
                scale: ys,
            },
        ) => Ok(xm == ym && xs == ys),
        (
            ScalarValue::Utf8 { text: x, .. } | ScalarValue::CrdtText(x),
            ScalarValue::Utf8 { text: y, .. } | ScalarValue::CrdtText(y),
        ) => Ok(x == y),
        (ScalarValue::Bytes(x), ScalarValue::Bytes(y)) => Ok(x == y),
        _ => Err(FaultId::EqTypeMismatch),
    }
}

//
// Wire codecs for VmExecutionInput / VmExecutionOutput
//

#[cold]
#[inline(never)]
fn read_lattice_triples(
    r: &mut ByteReader<'_>,
    canonical_order: bool,
    bool_third: bool,
) -> Result<Vec<[u32; 3]>, CodecError> {
    let count = r.read_u32()? as usize;
    let mut out = Vec::new();
    for _ in 0..count {
        let a = r.read_u32()?;
        let b = r.read_u32()?;
        let c = if bool_third {
            u32::from(r.read_u8()? != 0)
        } else {
            r.read_u32()?
        };
        let (k0, k1) = if canonical_order && a >= b {
            (b, a)
        } else {
            (a, b)
        };
        out.push([k0, k1, c]);
    }
    Ok(out)
}

#[cold]
#[inline(never)]
fn read_lattice_table(r: &mut ByteReader<'_>) -> Result<LatticeTable, CodecError> {
    Ok(LatticeTable {
        conf_joins: read_lattice_triples(r, true, false)?,
        conf_flows: read_lattice_triples(r, false, true)?,
        integ_meets: read_lattice_triples(r, true, false)?,
    })
}

#[cold]
#[inline(never)]
pub fn decode_vm_execution_input(bytes: &[u8]) -> Result<VmExecutionInput, CodecError> {
    let mut r = ByteReader::new(bytes);
    let func = decode_ssa_function(&mut r)?;
    decode_vm_execution_tail(func, &mut r)
}

fn decode_vm_execution_tail(
    func: TypedSsaFunction,
    r: &mut ByteReader<'_>,
) -> Result<VmExecutionInput, CodecError> {
    let mut out = VmExecutionInput {
        func,
        event_id: String::new(),
        commit_seq: 0,
        args: Vec::new(),
        base_tuples: SortedMap::new(),
        lattice: LatticeTable::default(),
        on_demand_reads: false,
        known_missing_keys: Vec::new(),
        caller_did: String::new(),
        cleared_conf_ids: Vec::new(),
        relation_key_scans: Vec::new(),
    };
    out.event_id = r.read_str()?;
    out.commit_seq = r.read_u64()?;

    let arg_count = r.read_u32()? as usize;
    for _ in 0..arg_count {
        out.args.push(read_sidecar_value(r)?);
    }

    let tuple_count = r.read_u32()? as usize;
    for _ in 0..tuple_count {
        let raw = r.read_bytes()?;
        let tuple = decode_binary_tuple(&raw)?;
        out.base_tuples
            .insert((tuple.relation_id, tuple.primary_key.clone()), tuple);
    }

    out.lattice = read_lattice_table(r)?;

    if !r.is_eof() {
        out.on_demand_reads = r.read_u8()? != 0;
        let missing_count = r.read_u32()? as usize;
        for _ in 0..missing_count {
            out.known_missing_keys.push((r.read_u32()?, r.read_str()?));
        }
    }

    if !r.is_eof() {
        out.caller_did = r.read_str()?;
        out.cleared_conf_ids = read_u32_vec(r)?;
        let scan_count = r.read_u32()? as usize;
        for _ in 0..scan_count {
            let rel_id = r.read_u32()?;
            let prefix = r.read_str()?;
            let limit = r.read_u32()?;
            let keys = read_str_vec(r)?;
            let conf_id = r.read_u32()?;
            let integ_id = r.read_u32()?;
            out.relation_key_scans
                .push(((rel_id, prefix, limit), (keys, conf_id, integ_id)));
        }
    }

    Ok(out)
}

const MAX_CACHED_VERIFIED_FUNCS: usize = 16;

fn empty_placeholder_func() -> TypedSsaFunction {
    TypedSsaFunction {
        name: String::new(),
        role: crate::core_types::FunctionRole::Kernel,
        param_types: Vec::new(),
        return_type: SsaValueType::Null,
        register_count: 0,
        max_fuel: 0,
        declared_read_relations: Vec::new(),
        declared_write_relations: Vec::new(),
        instructions: Vec::new(),
    }
}

pub fn decode_and_execute_cached(
    bytes: &[u8],
    cache: &mut Vec<(Vec<u8>, TypedSsaFunction)>,
) -> Result<VmExecutionOutput, CodecError> {
    for (func_wire, cached_func) in cache.iter() {
        if bytes.starts_with(func_wire) {
            let mut r = ByteReader::at(bytes, func_wire.len())?;
            let input = decode_vm_execution_tail(empty_placeholder_func(), &mut r)?;
            return Ok(execute_preverified_ssa_function(cached_func, &input));
        }
    }

    let mut r = ByteReader::new(bytes);
    let func = decode_ssa_function(&mut r)?;
    let func_end = r.position();
    if let Err(verr) = verify_ssa_function(&func) {
        let _ = decode_vm_execution_tail(empty_placeholder_func(), &mut r)?;
        return Ok(make_fault_output(VmFault::new(verr.code, verr.message), 0));
    }
    if cache.len() >= MAX_CACHED_VERIFIED_FUNCS {
        cache.remove(0);
    }
    cache.push((bytes[..func_end].to_vec(), func));
    let input = decode_vm_execution_tail(empty_placeholder_func(), &mut r)?;
    let (_, cached_func) = &cache[cache.len() - 1];
    Ok(execute_preverified_ssa_function(cached_func, &input))
}

#[cold]
#[inline(never)]
pub fn encode_vm_execution_output(out: &VmExecutionOutput) -> Result<Vec<u8>, CodecError> {
    let mut w = ByteWriter::new();
    if let Some((rel_id, pk)) = &out.needs_tuple {
        w.write_u8(2);
        w.write_u32(out.fuel_used);
        w.write_u32(*rel_id);
        w.write_str(pk);
        return Ok(w.into_vec());
    }
    if let Some((rel_id, prefix, limit)) = &out.needs_relation_keys {
        w.write_u8(3);
        w.write_u32(out.fuel_used);
        w.write_u32(*rel_id);
        w.write_str(prefix);
        w.write_u32(*limit);
        return Ok(w.into_vec());
    }
    w.write_u8(if out.ok { 1 } else { 0 });
    w.write_u32(out.fuel_used);
    if out.ok {
        let ret = out
            .return_value
            .as_ref()
            .ok_or(CodecError("missing VM return value"))?;
        write_sidecar_value(&mut w, ret)?;

        w.write_u32(out.written_tuples.len() as u32);
        for t in &out.written_tuples {
            let encoded = encode_binary_tuple(t)?;
            w.write_bytes(&encoded);
        }

        w.write_u32(out.deleted_keys.len() as u32);
        for (rel_id, pk) in &out.deleted_keys {
            w.write_u32(*rel_id);
            w.write_str(pk);
        }

        w.write_u32(out.staged_outbox.len() as u32);
        for ob in &out.staged_outbox {
            w.write_str(&ob.outbox_id);
            w.write_u64(ob.staged_at_seq);
            w.write_str(&ob.sink_name);
            w.write_str(&ob.destination);
            w.write_str(&ob.value_digest);
            w.write_str(&ob.payload_text);
            w.write_str(&ob.idempotency_key);
            w.write_u32(ob.payload_conf_id);
            w.write_u32(ob.payload_integ_id);
        }
    } else {
        let fault = out
            .fault
            .as_ref()
            .ok_or(CodecError("missing VM fault record"))?;
        w.write_str(&fault.code);
        w.write_str(&fault.message);
        w.write_u32(fault.conf_id);
    }
    Ok(w.into_vec())
}

#[inline(never)]
fn read_sidecar_value(r: &mut ByteReader<'_>) -> Result<SidecarValue, CodecError> {
    let conf_id = r.read_u32()?;
    let integ_id = r.read_u32()?;
    let peek = r.read_u8()?;
    if peek == TAG_TUPLE {
        let raw = r.read_bytes()?;
        let tuple = decode_binary_tuple(&raw)?;
        Ok(SidecarValue {
            conf_id,
            integ_id,
            value: RuntimeVal::Tuple(tuple),
        })
    } else {
        read_scalar_with_tag(r, peek).map(|s| SidecarValue {
            conf_id,
            integ_id,
            value: RuntimeVal::Scalar(s),
        })
    }
}

#[inline(never)]
fn write_sidecar_value(w: &mut ByteWriter, sv: &SidecarValue) -> Result<(), CodecError> {
    w.write_u32(sv.conf_id);
    w.write_u32(sv.integ_id);
    match &sv.value {
        RuntimeVal::Scalar(s) => write_scalar_value(w, s),
        RuntimeVal::Tuple(t) => {
            w.write_u8(TAG_TUPLE);
            let encoded = encode_binary_tuple(t)?;
            w.write_bytes(&encoded);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_types::{CANONICAL_NAN_BITS, FunctionRole, InstExtra, SlotWrite};

    #[test]
    fn enforces_secret_branch_noninterference_and_tx_overlay() {
        let func = TypedSsaFunction {
            name: "secret_branch_leak".to_string(),
            role: FunctionRole::Handler,
            param_types: vec![SsaValueType::Bool],
            return_type: SsaValueType::I64,
            register_count: 4,
            max_fuel: 100,
            declared_read_relations: vec![1],
            declared_write_relations: vec![1],
            instructions: vec![
                SsaInstruction {
                    ty: SsaValueType::Bool,
                    ..SsaInstruction::op2(SsaOp::LoadArg, 0, 0)
                },
                SsaInstruction {
                    extra: InstExtra::Str("pk-1".to_string()),
                    ..SsaInstruction::op1(SsaOp::ConstUtf8, 1)
                },
                SsaInstruction {
                    extra: InstExtra::I64(99),
                    ..SsaInstruction::op1(SsaOp::ConstI64, 2)
                },
                SsaInstruction::op1(SsaOp::PcPush, 0),
                SsaInstruction {
                    extra: InstExtra::Slots(vec![SlotWrite { slot_id: 0, reg: 2 }]),
                    ..SsaInstruction::op3(SsaOp::WriteTuple, 1, 1, 0)
                },
                SsaInstruction::empty(SsaOp::PcPop),
                SsaInstruction::op1(SsaOp::Ret, 2),
            ],
        };

        let out = execute_ssa_function(&VmExecutionInput {
            func,
            event_id: "ev-1".to_string(),
            commit_seq: 1,
            args: vec![SidecarValue {
                conf_id: 2, // Secret condition!
                integ_id: 1,
                value: RuntimeVal::Scalar(ScalarValue::Bool(true)),
            }],
            base_tuples: SortedMap::new(),
            lattice: LatticeTable::default(),
            on_demand_reads: false,
            known_missing_keys: vec![],
            caller_did: String::new(),
            cleared_conf_ids: vec![],
            relation_key_scans: vec![],
        });

        assert!(!out.ok);
        assert_eq!(out.fault.unwrap().code, "ConfidentialControlFlowLeak");
        assert!(out.written_tuples.is_empty());
    }

    #[test]
    fn canonicalizes_nan_and_computes_astral_utf16_slices() {
        let func = TypedSsaFunction {
            name: "nan_and_utf16".to_string(),
            role: FunctionRole::Kernel,
            param_types: vec![],
            return_type: SsaValueType::F64,
            register_count: 4,
            max_fuel: 100,
            declared_read_relations: vec![],
            declared_write_relations: vec![],
            instructions: vec![
                SsaInstruction {
                    extra: InstExtra::F64(0.0),
                    ..SsaInstruction::op1(SsaOp::ConstF64, 0)
                },
                SsaInstruction::op3(SsaOp::DivF64, 1, 0, 0),
                SsaInstruction::op1(SsaOp::Ret, 1),
            ],
        };
        let out = execute_ssa_function(&VmExecutionInput {
            func,
            event_id: "ev-nan".to_string(),
            commit_seq: 1,
            args: vec![],
            base_tuples: SortedMap::new(),
            lattice: LatticeTable::default(),
            on_demand_reads: false,
            known_missing_keys: vec![],
            caller_did: String::new(),
            cleared_conf_ids: vec![],
            relation_key_scans: vec![],
        });
        assert!(out.ok);
        match out.return_value.unwrap().value {
            RuntimeVal::Scalar(ScalarValue::F64(v)) => assert_eq!(v.to_bits(), CANONICAL_NAN_BITS),
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn segments_grapheme_clusters_and_suspends_on_demand_reads() {
        for single in ["👍", "❤️", "😂", "🎉", "👍🏽", "👨‍👩‍👧", "🇺🇸", "1️⃣"]
        {
            assert_eq!(
                grapheme_scan(single, None).0,
                1,
                "expected 1 cluster: {single}"
            );
            assert_eq!(grapheme_scan(single, Some(0)).1, single);
        }
        assert_eq!(grapheme_scan("a\r\n🇺🇸👨‍👩‍👧", None).0, 4);
        assert_eq!(grapheme_scan("👍\u{200D}", None).0, 2);

        let func = TypedSsaFunction {
            name: "check_exists".to_string(),
            role: FunctionRole::Kernel,
            param_types: vec![],
            return_type: SsaValueType::Bool,
            register_count: 2,
            max_fuel: 20,
            declared_read_relations: vec![7],
            declared_write_relations: vec![],
            instructions: vec![
                SsaInstruction {
                    extra: InstExtra::Str("missing-pk".to_string()),
                    ..SsaInstruction::op1(SsaOp::ConstUtf8, 0)
                },
                SsaInstruction::op3(SsaOp::TupleExists, 1, 7, 0),
                SsaInstruction::op1(SsaOp::Ret, 1),
            ],
        };

        let suspended = execute_ssa_function(&VmExecutionInput {
            func: func.clone(),
            event_id: "ev-od".to_string(),
            commit_seq: 1,
            args: vec![],
            base_tuples: SortedMap::new(),
            lattice: LatticeTable::default(),
            on_demand_reads: true,
            known_missing_keys: vec![],
            caller_did: String::new(),
            cleared_conf_ids: vec![],
            relation_key_scans: vec![],
        });
        assert!(!suspended.ok);
        assert_eq!(suspended.needs_tuple, Some((7, "missing-pk".to_string())));

        let resolved_missing = execute_ssa_function(&VmExecutionInput {
            func,
            event_id: "ev-od".to_string(),
            commit_seq: 1,
            args: vec![],
            base_tuples: SortedMap::new(),
            lattice: LatticeTable::default(),
            on_demand_reads: true,
            known_missing_keys: vec![(7, "missing-pk".to_string())],
            caller_did: String::new(),
            cleared_conf_ids: vec![],
            relation_key_scans: vec![],
        });
        assert!(resolved_missing.ok);
        assert_eq!(
            resolved_missing.return_value.unwrap().value,
            RuntimeVal::Scalar(ScalarValue::Bool(false))
        );
    }

    #[test]
    fn fails_closed_on_missing_lattice_entries_and_incomparable_secret_branches() {
        let lattice = LatticeTable::default();
        assert!(lattice.can_flow_conf(0, 5));
        assert!(lattice.can_flow_conf(3, 3));
        assert!(!lattice.can_flow_conf(1, 2));
        assert!(!lattice.can_flow_conf(2, 1));
        assert_eq!(lattice.join_conf(0, 4), Some(4));
        assert_eq!(lattice.join_conf(4, 0), Some(4));
        assert_eq!(lattice.join_conf(4, 4), Some(4));
        assert_eq!(lattice.join_conf(1, 2), None);

        // Even inside `PcPush` of `conf_id = 2`, branching on incomparable `conf_id = 1`
        // (`1 < 2` numerically) without `PcPush(cond)` faults fail-closed.
        let branch_fn = TypedSsaFunction {
            name: "incomparable_secret_branch".to_string(),
            role: FunctionRole::Kernel,
            param_types: vec![SsaValueType::Bool, SsaValueType::Bool],
            return_type: SsaValueType::I64,
            register_count: 4,
            max_fuel: 40,
            declared_read_relations: vec![],
            declared_write_relations: vec![],
            instructions: vec![
                SsaInstruction {
                    ty: SsaValueType::Bool,
                    ..SsaInstruction::op2(SsaOp::LoadArg, 0, 0)
                },
                SsaInstruction {
                    ty: SsaValueType::Bool,
                    ..SsaInstruction::op2(SsaOp::LoadArg, 1, 1)
                },
                SsaInstruction {
                    extra: InstExtra::I64(1),
                    ..SsaInstruction::op1(SsaOp::ConstI64, 2)
                },
                SsaInstruction::op1(SsaOp::PcPush, 0),
                SsaInstruction::op2(SsaOp::BranchIfNot, 1, 6),
                SsaInstruction {
                    extra: InstExtra::I64(2),
                    ..SsaInstruction::op1(SsaOp::ConstI64, 2)
                },
                SsaInstruction::empty(SsaOp::PcPop),
                SsaInstruction::op1(SsaOp::Ret, 2),
            ],
        };
        let branch_out = execute_ssa_function(&VmExecutionInput {
            func: branch_fn,
            event_id: "ev-incomp".to_string(),
            commit_seq: 1,
            args: vec![
                SidecarValue {
                    conf_id: 2,
                    integ_id: 1,
                    value: RuntimeVal::Scalar(ScalarValue::Bool(true)),
                },
                SidecarValue {
                    conf_id: 1,
                    integ_id: 1,
                    value: RuntimeVal::Scalar(ScalarValue::Bool(true)),
                },
            ],
            base_tuples: SortedMap::new(),
            lattice: LatticeTable::default(),
            on_demand_reads: false,
            known_missing_keys: vec![],
            caller_did: String::new(),
            cleared_conf_ids: vec![],
            relation_key_scans: vec![],
        });
        assert!(!branch_out.ok);
        assert_eq!(branch_out.fault.unwrap().code, "UnprotectedSecretBranch");

        // Missing non-public join pair faults with `MissingLatticeEntry` rather than `max(a, b)`.
        let join_fn = TypedSsaFunction {
            name: "unmapped_join".to_string(),
            role: FunctionRole::Kernel,
            param_types: vec![SsaValueType::I64, SsaValueType::I64],
            return_type: SsaValueType::I64,
            register_count: 3,
            max_fuel: 20,
            declared_read_relations: vec![],
            declared_write_relations: vec![],
            instructions: vec![
                SsaInstruction {
                    ty: SsaValueType::I64,
                    ..SsaInstruction::op2(SsaOp::LoadArg, 0, 0)
                },
                SsaInstruction {
                    ty: SsaValueType::I64,
                    ..SsaInstruction::op2(SsaOp::LoadArg, 1, 1)
                },
                SsaInstruction::op3(SsaOp::AddI64, 2, 0, 1),
                SsaInstruction::op1(SsaOp::Ret, 2),
            ],
        };
        let join_out = execute_ssa_function(&VmExecutionInput {
            func: join_fn,
            event_id: "ev-join-miss".to_string(),
            commit_seq: 1,
            args: vec![
                SidecarValue {
                    conf_id: 1,
                    integ_id: 1,
                    value: RuntimeVal::Scalar(ScalarValue::I64(10)),
                },
                SidecarValue {
                    conf_id: 2,
                    integ_id: 1,
                    value: RuntimeVal::Scalar(ScalarValue::I64(20)),
                },
            ],
            base_tuples: SortedMap::new(),
            lattice: LatticeTable::default(),
            on_demand_reads: false,
            known_missing_keys: vec![],
            caller_did: String::new(),
            cleared_conf_ids: vec![],
            relation_key_scans: vec![],
        });
        assert!(!join_out.ok);
        assert_eq!(join_out.fault.unwrap().code, "MissingLatticeEntry");
    }

    #[test]
    fn supports_full_unicode_tolower_crdt_text_tuple_get_and_examined_key_fuel() {
        assert_eq!(lowercase_utf8("\u{10400} İ Σ"), "\u{10428} i\u{0307} σ");

        // `TupleGet` reads `ScalarValue::CrdtText` slots into `SsaValueType::Utf8` registers.
        let mut base_tuples = SortedMap::new();
        base_tuples.insert(
            (1, "doc-1".to_string()),
            StoredTuple {
                relation_id: 1,
                descriptor_id: 1,
                primary_key: "doc-1".to_string(),
                created_seq: 1,
                op_idx: 0,
                updated_seq: 1,
                header: RowLabelHeader {
                    declared_conf_id: 0,
                    declared_integ_id: 0,
                    derived_conf_id: 0,
                    derived_integ_id: 0,
                    shape_conf_id: 0,
                    link_carried_conf_id: 0,
                },
                slots: vec![TupleSlotMeta {
                    slot_id: 0,
                    conf_id: 0,
                    integ_id: 0,
                    last_slot_write_seq: 1,
                    expiry_epoch_sec: None,
                }],
                values: vec![ScalarValue::CrdtText("HELLO \u{10400}".to_string())],
                issuer_did: None,
                writer_plan_hash: None,
            },
        );
        let crdt_fn = TypedSsaFunction {
            name: "read_crdt_text".to_string(),
            role: FunctionRole::Kernel,
            param_types: vec![],
            return_type: SsaValueType::Utf8,
            register_count: 4,
            max_fuel: 30,
            declared_read_relations: vec![1],
            declared_write_relations: vec![],
            instructions: vec![
                SsaInstruction {
                    extra: InstExtra::Str("doc-1".to_string()),
                    ..SsaInstruction::op1(SsaOp::ConstUtf8, 0)
                },
                SsaInstruction::op3(SsaOp::ReadTuple, 1, 1, 0),
                SsaInstruction {
                    ty: SsaValueType::Utf8,
                    ..SsaInstruction::op3(SsaOp::TupleGet, 2, 1, 0)
                },
                SsaInstruction::op2(SsaOp::StrToLower, 3, 2),
                SsaInstruction::op1(SsaOp::Ret, 3),
            ],
        };
        let crdt_out = execute_ssa_function(&VmExecutionInput {
            func: crdt_fn,
            event_id: "ev-crdt".to_string(),
            commit_seq: 1,
            args: vec![],
            base_tuples,
            lattice: LatticeTable::default(),
            on_demand_reads: false,
            known_missing_keys: vec![],
            caller_did: String::new(),
            cleared_conf_ids: vec![],
            relation_key_scans: vec![],
        });
        assert!(crdt_out.ok);
        assert_eq!(
            crdt_out.return_value.unwrap().value,
            RuntimeVal::Scalar(ScalarValue::utf8("hello \u{10428}".to_string()))
        );

        // `RelationKeys` with `limit = 0` charges fuel for examined entries so large
        // scans or overlays cannot execute for free.
        let zero_limit_fn = TypedSsaFunction {
            name: "scan_zero_limit".to_string(),
            role: FunctionRole::Handler,
            param_types: vec![],
            return_type: SsaValueType::Utf8,
            register_count: 3,
            max_fuel: 5,
            declared_read_relations: vec![1],
            declared_write_relations: vec![1],
            instructions: vec![
                SsaInstruction {
                    extra: InstExtra::Str("k:1".to_string()),
                    ..SsaInstruction::op1(SsaOp::ConstUtf8, 0)
                },
                SsaInstruction {
                    extra: InstExtra::Slots(vec![SlotWrite { slot_id: 0, reg: 0 }]),
                    ..SsaInstruction::op3(SsaOp::WriteTuple, 1, 0, 0)
                },
                SsaInstruction {
                    extra: InstExtra::Str("k:".to_string()),
                    ..SsaInstruction::op1(SsaOp::ConstUtf8, 1)
                },
                SsaInstruction::op4(SsaOp::RelationKeys, 2, 1, 1, 0),
                SsaInstruction::op1(SsaOp::Ret, 2),
            ],
        };
        let zero_limit_out = execute_ssa_function(&VmExecutionInput {
            func: zero_limit_fn,
            event_id: "ev-zero-lim".to_string(),
            commit_seq: 1,
            args: vec![],
            base_tuples: SortedMap::new(),
            lattice: LatticeTable::default(),
            on_demand_reads: false,
            known_missing_keys: vec![],
            caller_did: String::new(),
            cleared_conf_ids: vec![],
            relation_key_scans: vec![(
                (1, "k:".to_string(), 0),
                (vec!["k:a".to_string(), "k:b".to_string()], 0, 0),
            )],
        });
        assert!(!zero_limit_out.ok);
        assert_eq!(zero_limit_out.fault.unwrap().code, "FuelExhausted");
    }

    #[test]
    fn enforces_early_return_taint_assert_oracle_labels_and_string_caps() {
        // `if (secret) return yesArg; return noArg;` taints `noArg` (conf + integ)
        // even when `noArg` was loaded into a register prior to the early-return guard.
        let early_ret_fn = TypedSsaFunction {
            name: "early_return_guard".to_string(),
            role: FunctionRole::Kernel,
            param_types: vec![SsaValueType::Bool, SsaValueType::Utf8, SsaValueType::Utf8],
            return_type: SsaValueType::Utf8,
            register_count: 3,
            max_fuel: 40,
            declared_read_relations: vec![],
            declared_write_relations: vec![],
            instructions: vec![
                SsaInstruction {
                    ty: SsaValueType::Bool,
                    ..SsaInstruction::op2(SsaOp::LoadArg, 0, 0)
                },
                SsaInstruction {
                    ty: SsaValueType::Utf8,
                    ..SsaInstruction::op2(SsaOp::LoadArg, 1, 1)
                },
                SsaInstruction {
                    ty: SsaValueType::Utf8,
                    ..SsaInstruction::op2(SsaOp::LoadArg, 2, 2)
                },
                SsaInstruction::op1(SsaOp::PcPush, 0),
                SsaInstruction::op2(SsaOp::BranchIfNot, 0, 7),
                SsaInstruction::empty(SsaOp::PcPop),
                SsaInstruction::op1(SsaOp::Ret, 1),
                SsaInstruction::empty(SsaOp::PcPop),
                SsaInstruction::op1(SsaOp::Ret, 2),
            ],
        };
        let lattice = LatticeTable {
            conf_joins: vec![],
            conf_flows: vec![],
            integ_meets: vec![[5, 7, 5]],
        };
        for flag in [true, false] {
            let out = execute_ssa_function(&VmExecutionInput {
                func: early_ret_fn.clone(),
                event_id: "ev-early-ret".to_string(),
                commit_seq: 1,
                args: vec![
                    SidecarValue {
                        conf_id: 2,
                        integ_id: 5,
                        value: RuntimeVal::Scalar(ScalarValue::Bool(flag)),
                    },
                    SidecarValue {
                        conf_id: 0,
                        integ_id: 7,
                        value: RuntimeVal::Scalar(ScalarValue::utf8("yes".to_string())),
                    },
                    SidecarValue {
                        conf_id: 0,
                        integ_id: 7,
                        value: RuntimeVal::Scalar(ScalarValue::utf8("no".to_string())),
                    },
                ],
                base_tuples: SortedMap::new(),
                lattice: lattice.clone(),
                on_demand_reads: false,
                known_missing_keys: vec![],
                caller_did: String::new(),
                cleared_conf_ids: vec![],
                relation_key_scans: vec![],
            });
            assert!(out.ok);
            let ret = out.return_value.unwrap();
            assert_eq!(ret.conf_id, 2);
            assert_eq!(ret.integ_id, 7);
        }

        // `AssertTrue` taints subsequent execution on pass and stamps `fault.conf_id` on failure.
        let assert_fn = TypedSsaFunction {
            name: "secret_assert".to_string(),
            role: FunctionRole::Kernel,
            param_types: vec![SsaValueType::Bool],
            return_type: SsaValueType::Utf8,
            register_count: 2,
            max_fuel: 20,
            declared_read_relations: vec![],
            declared_write_relations: vec![],
            instructions: vec![
                SsaInstruction {
                    extra: InstExtra::Str("ok".to_string()),
                    ..SsaInstruction::op1(SsaOp::ConstUtf8, 1)
                },
                SsaInstruction {
                    ty: SsaValueType::Bool,
                    ..SsaInstruction::op2(SsaOp::LoadArg, 0, 0)
                },
                SsaInstruction {
                    extra: InstExtra::StrPair("GUESS_WRONG".to_string(), "mismatch".to_string()),
                    ..SsaInstruction::op1(SsaOp::AssertTrue, 0)
                },
                SsaInstruction::op1(SsaOp::Ret, 1),
            ],
        };
        let pass_out = execute_ssa_function(&VmExecutionInput {
            func: assert_fn.clone(),
            event_id: "ev-assert-pass".to_string(),
            commit_seq: 1,
            args: vec![SidecarValue {
                conf_id: 3,
                integ_id: 0,
                value: RuntimeVal::Scalar(ScalarValue::Bool(true)),
            }],
            base_tuples: SortedMap::new(),
            lattice: LatticeTable::default(),
            on_demand_reads: false,
            known_missing_keys: vec![],
            caller_did: String::new(),
            cleared_conf_ids: vec![],
            relation_key_scans: vec![],
        });
        assert!(pass_out.ok);
        assert_eq!(pass_out.return_value.unwrap().conf_id, 3);

        let fail_out = execute_ssa_function(&VmExecutionInput {
            func: assert_fn,
            event_id: "ev-assert-fail".to_string(),
            commit_seq: 1,
            args: vec![SidecarValue {
                conf_id: 3,
                integ_id: 0,
                value: RuntimeVal::Scalar(ScalarValue::Bool(false)),
            }],
            base_tuples: SortedMap::new(),
            lattice: LatticeTable::default(),
            on_demand_reads: false,
            known_missing_keys: vec![],
            caller_did: String::new(),
            cleared_conf_ids: vec![],
            relation_key_scans: vec![],
        });
        assert!(!fail_out.ok);
        let fault = fail_out.fault.unwrap();
        assert_eq!(fault.code, "GUESS_WRONG");
        assert_eq!(fault.conf_id, 3);

        // 29 doublings via `StrConcat` fault cleanly at doubling 19 (`524,288 > 262,144` bytes).
        let mut concat_insts = vec![SsaInstruction {
            extra: InstExtra::Str("a".to_string()),
            ..SsaInstruction::op1(SsaOp::ConstUtf8, 0)
        }];
        for _ in 0..29 {
            concat_insts.push(SsaInstruction::op3(SsaOp::StrConcat, 0, 0, 0));
        }
        concat_insts.push(SsaInstruction::op1(SsaOp::Ret, 0));
        let bomb_fn = TypedSsaFunction {
            name: "concat_bomb".to_string(),
            role: FunctionRole::Kernel,
            param_types: vec![],
            return_type: SsaValueType::Utf8,
            register_count: 1,
            max_fuel: 5_000,
            declared_read_relations: vec![],
            declared_write_relations: vec![],
            instructions: concat_insts,
        };
        let bomb_out = execute_ssa_function(&VmExecutionInput {
            func: bomb_fn,
            event_id: "ev-bomb".to_string(),
            commit_seq: 1,
            args: vec![],
            base_tuples: SortedMap::new(),
            lattice: LatticeTable::default(),
            on_demand_reads: false,
            known_missing_keys: vec![],
            caller_did: String::new(),
            cleared_conf_ids: vec![],
            relation_key_scans: vec![],
        });
        assert!(!bomb_out.ok);
        assert_eq!(bomb_out.fault.unwrap().code, "StringLengthExceeded");
    }
}
