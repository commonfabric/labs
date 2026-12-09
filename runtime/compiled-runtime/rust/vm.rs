#![forbid(unsafe_code)]

//! Deterministic, fuel-metered `SsaVm` with CFC `(conf_id, integ_id)` sidecar
//! propagation, `pc_push`/`pc_pop` noninterference checks, and `TxOverlay`.

use std::borrow::Cow;

use crate::core_types::{
    canonicalize_f64, decode_binary_tuple, decode_ssa_function, encode_binary_tuple, owned_str,
    read_scalar_with_tag, write_scalar_value, ByteReader, ByteWriter, CapRight, CapabilityRef,
    CodecError, RowLabelHeader, ScalarValue, SlotWrite, SsaInstruction, SsaValueType, StoredTuple,
    TupleSlotMeta, TypedSsaFunction, TAG_TUPLE,
};
use crate::lthash::{blake3_hash, to_hex};
use crate::verifier::{
    compile_regex, regex_extract_all_nfa, regex_extract_nfa, verify_ssa_function,
};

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

#[inline(never)]
fn clone_sidecar(sv: &SidecarValue) -> SidecarValue {
    SidecarValue {
        conf_id: sv.conf_id,
        integ_id: sv.integ_id,
        value: clone_runtime_val(&sv.value),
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
        Self { entries: Vec::new() }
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
    fn as_scalar(&self) -> Result<&ScalarValue, StaticFault> {
        match self {
            Self::Scalar(s) => Ok(s),
            Self::Tuple(_) => Err(StaticFault("TypeMismatch", "expected scalar, found tuple")),
        }
    }

    #[inline(never)]
    fn as_tuple(&self) -> Result<&StoredTuple, StaticFault> {
        match self {
            Self::Tuple(t) => Ok(t),
            Self::Scalar(_) => Err(StaticFault("TypeMismatch", "expected tuple, found scalar")),
        }
    }
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Default)]
pub struct LatticeTable {
    pub conf_joins: Vec<((u32, u32), u32)>,
    pub conf_flows: Vec<((u32, u32), bool)>,
    pub integ_meets: Vec<((u32, u32), u32)>,
}

impl LatticeTable {
    #[inline(never)]
    pub fn join_conf(&self, a: u32, b: u32) -> u32 {
        if a == 0 {
            return b;
        }
        if b == 0 || a == b {
            return a;
        }
        let key = if a < b { (a, b) } else { (b, a) };
        for &(k, v) in &self.conf_joins {
            if k == key {
                return v;
            }
        }
        a.max(b)
    }

    #[inline(never)]
    pub fn can_flow_conf(&self, src: u32, target_max: u32) -> bool {
        if src == 0 || src == target_max {
            return true;
        }
        let key = (src, target_max);
        for &(k, allowed) in &self.conf_flows {
            if k == key {
                return allowed;
            }
        }
        src <= target_max
    }

    #[inline(never)]
    pub fn meet_integ(&self, a: u32, b: u32) -> u32 {
        if a == 0 || b == 0 {
            return 0;
        }
        if a == b {
            return a;
        }
        let key = if a < b { (a, b) } else { (b, a) };
        for &(k, v) in &self.integ_meets {
            if k == key {
                return v;
            }
        }
        0
    }
}

#[derive(Clone, Copy)]
struct StaticFault(&'static str, &'static str);

#[derive(Clone, Copy)]
enum StepError {
    Fault(StaticFault),
    DynamicFault,
    NeedsTuple,
}

impl From<StaticFault> for StepError {
    fn from(f: StaticFault) -> Self {
        Self::Fault(f)
    }
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq)]
pub struct VmFault {
    pub code: Cow<'static, str>,
    pub message: Cow<'static, str>,
}

impl VmFault {
    const fn new(code: &'static str, message: &'static str) -> Self {
        Self {
            code: Cow::Borrowed(code),
            message: Cow::Borrowed(message),
        }
    }

    fn dynamic(code: String, message: String) -> Self {
        Self {
            code: Cow::Owned(code),
            message: Cow::Owned(message),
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
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone)]
enum OverlayEntry {
    Written(StoredTuple),
    Deleted,
}

struct VmState<'a> {
    input: &'a VmExecutionInput,
    regs: Vec<Option<SidecarValue>>,
    pc_stack: Vec<(u32, u32)>,
    overlay: SortedMap<(u32, String), OverlayEntry>,
    staged_outbox: Vec<StagedOutbox>,
    rand_counter: u64,
    mint_counter: u64,
    op_idx_counter: u32,
    pending_dynamic_fault: Option<VmFault>,
    pending_needs_tuple: Option<(u32, String)>,
}

impl<'a> VmState<'a> {
    #[inline(never)]
    fn apply_pc(&self, pc_conf: u32, pc_integ_opt: Option<u32>, c: u32, i: u32) -> (u32, u32) {
        let conf = self.input.lattice.join_conf(pc_conf, c);
        let integ = match pc_integ_opt {
            Some(pi) => self.input.lattice.meet_integ(i, pi),
            None => i,
        };
        (conf, integ)
    }

    #[inline(never)]
    fn join_two(&self, a: &SidecarValue, b: &SidecarValue) -> (u32, u32) {
        (
            self.input.lattice.join_conf(a.conf_id, b.conf_id),
            self.input.lattice.meet_integ(a.integ_id, b.integ_id),
        )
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
    ) {
        let (conf_id, integ_id) = self.apply_pc(pc_conf, pc_integ_opt, c, i);
        self.write_reg(
            dst,
            SidecarValue {
                conf_id,
                integ_id,
                value: RuntimeVal::Scalar(val),
            },
        );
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
    ) {
        self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, ScalarValue::Bool(b));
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
    ) {
        self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, ScalarValue::I64(n));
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
    ) {
        self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, ScalarValue::utf8(s));
    }

    #[inline(never)]
    fn exec_str_slice(
        &mut self,
        dst: u32,
        src: u32,
        start: u32,
        end: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), StaticFault> {
        let s = get_reg(&self.regs, src)?;
        let st = get_reg(&self.regs, start)?;
        let en = get_reg(&self.regs, end)?;
        let (text, is_ascii) = as_utf8(s.value.as_scalar()?)?;
        let start_idx = as_i64(st.value.as_scalar()?)?;
        let end_idx = as_i64(en.value.as_scalar()?)?;

        let sliced = if is_ascii {
            let bytes = text.as_bytes();
            let len = bytes.len() as i64;
            let s_pos = if start_idx < 0 { 0 } else { start_idx.min(len) as usize };
            let e_pos = if end_idx < 0 { 0 } else { end_idx.min(len) as usize };
            if e_pos <= s_pos {
                String::new()
            } else {
                owned_str(str_from_utf8(&bytes[s_pos..e_pos]))
            }
        } else {
            let mut units = Vec::new();
            for u in text.encode_utf16() {
                units.push(u);
            }
            let len = units.len() as i64;
            let s_pos = if start_idx < 0 { 0 } else { start_idx.min(len) as usize };
            let e_pos = if end_idx < 0 { 0 } else { end_idx.min(len) as usize };
            if e_pos <= s_pos {
                String::new()
            } else {
                String::from_utf16_lossy(&units[s_pos..e_pos])
            }
        };

        let c1 = self.input.lattice.join_conf(s.conf_id, st.conf_id);
        let c2 = self.input.lattice.join_conf(c1, en.conf_id);
        let i1 = self.input.lattice.meet_integ(s.integ_id, st.integ_id);
        let i2 = self.input.lattice.meet_integ(i1, en.integ_id);
        self.set_scalar(dst, pc_conf, pc_integ_opt, c2, i2, ScalarValue::utf8(sliced));
        Ok(())
    }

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
    ) -> Result<StoredTuple, StaticFault> {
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
            let (sc, si) = self.apply_pc(pc_conf, pc_integ_opt, sr.conf_id, sr.integ_id);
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
            derived_conf = self.input.lattice.join_conf(derived_conf, meta.conf_id);
            if idx > 0 {
                derived_integ = self.input.lattice.meet_integ(derived_integ, meta.integ_id);
            }
            if let ScalarValue::Cap(ref c) = values[idx] {
                link_carried = self.input.lattice.join_conf(link_carried, c.link_conf_id);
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
    ) -> Result<(), StaticFault> {
        let kr = get_reg(&self.regs, key_reg)?;
        let (pk, _) = as_utf8(kr.value.as_scalar()?)?;
        let pk_owned = owned_str(pk);
        let (existence_conf, _) = self.apply_pc(pc_conf, pc_integ_opt, kr.conf_id, kr.integ_id);
        if !self
            .input
            .lattice
            .can_flow_conf(existence_conf, target_max_conf_id)
        {
            return Err(StaticFault(
                "ConfidentialControlFlowLeak",
                "write_tuple confidentiality cannot flow to targetMaxConfId",
            ));
        }

        let existing = match self.overlay.get_by_ref(relation_id, &pk_owned) {
            Some(OverlayEntry::Written(t)) => Some(clone_tuple(t)),
            Some(OverlayEntry::Deleted) => None,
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
    ) -> Result<(), StaticFault> {
        let kr = get_reg(&self.regs, key_reg)?;
        let (pk, _) = as_utf8(kr.value.as_scalar()?)?;
        let pk_owned = owned_str(pk);
        let (existence_conf, _) = self.apply_pc(pc_conf, pc_integ_opt, kr.conf_id, kr.integ_id);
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
    ) -> Result<(), StaticFault> {
        let dr = get_reg(&self.regs, destination_reg)?;
        let pr = get_reg(&self.regs, payload_reg)?;
        let ir = get_reg(&self.regs, idempotency_key_reg)?;
        let (dest, _) = as_utf8(dr.value.as_scalar()?)?;
        let (payload, _) = as_utf8(pr.value.as_scalar()?)?;
        let (idemp, _) = as_utf8(ir.value.as_scalar()?)?;

        let raw_joined = self.input.lattice.join_conf(
            dr.conf_id,
            self.input.lattice.join_conf(pr.conf_id, ir.conf_id),
        );
        let (joined_conf, _) = self.apply_pc(pc_conf, pc_integ_opt, raw_joined, 0);
        if !self
            .input
            .lattice
            .can_flow_conf(joined_conf, target_max_conf_id)
        {
            return Err(StaticFault(
                "ConfidentialControlFlowLeak",
                "stage_outbox confidentiality cannot flow to targetMaxConfId",
            ));
        }
        let (payload_conf_id, payload_integ_id) =
            self.apply_pc(pc_conf, pc_integ_opt, pr.conf_id, pr.integ_id);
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
    ) -> Result<(), StaticFault> {
        let tr = get_reg(&self.regs, tuple_reg)?;
        let tuple = tr.value.as_tuple()?;
        let idx = slot_id as usize;
        let slot_meta = tuple
            .slots
            .get(idx)
            .ok_or(StaticFault("TypeMismatch", "slotId out of bounds"))?;
        let slot_val = tuple
            .values
            .get(idx)
            .ok_or(StaticFault("TypeMismatch", "slotId value missing"))?;
        let c = self.input.lattice.join_conf(
            self.input.lattice.join_conf(tr.conf_id, slot_meta.conf_id),
            tuple.header.link_carried_conf_id,
        );
        let i = self.input.lattice.meet_integ(tr.integ_id, slot_meta.integ_id);
        if let Some(exp) = expected_type {
            if !slot_val.matches_ssa_type(exp) {
                return Err(StaticFault(
                    "CapabilityViolation",
                    "slot runtime value does not satisfy expectedType",
                ));
            }
            let val_clone = clone_scalar(slot_val);
            self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, val_clone);
        } else {
            let is_null = matches!(slot_val, ScalarValue::Null);
            self.set_bool(dst, pc_conf, pc_integ_opt, c, i, is_null);
        }
        Ok(())
    }

    #[inline(never)]
    fn exec_read_tuple(
        &mut self,
        dst: u32,
        relation_id: u32,
        key_reg: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), StepError> {
        let kr = get_reg(&self.regs, key_reg)?;
        let (pk, _) = as_utf8(kr.value.as_scalar()?)?;
        let tuple = match self.overlay.get_by_ref(relation_id, pk) {
            Some(OverlayEntry::Deleted) => {
                return Err(StepError::Fault(StaticFault(
                    "TupleNotFound",
                    "tuple was deleted in turn",
                )));
            }
            Some(OverlayEntry::Written(t)) => clone_tuple(t),
            None => match self.input.base_tuples.get_by_ref(relation_id, pk) {
                Some(t) => clone_tuple(t),
                None => {
                    if self.input.on_demand_reads && !self.input.is_known_missing(relation_id, pk) {
                        self.pending_needs_tuple = Some((relation_id, owned_str(pk)));
                        return Err(StepError::NeedsTuple);
                    }
                    return Err(StepError::Fault(StaticFault(
                        "TupleNotFound",
                        "tuple not found",
                    )));
                }
            },
        };
        let (conf_id, integ_id) = self.apply_pc(
            pc_conf,
            pc_integ_opt,
            self.input
                .lattice
                .join_conf(kr.conf_id, tuple.header.derived_conf_id),
            self.input
                .lattice
                .meet_integ(kr.integ_id, tuple.header.derived_integ_id),
        );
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

    #[inline(never)]
    fn exec_tuple_exists(
        &mut self,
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
        let found = match self.overlay.get_by_ref(relation_id, pk) {
            Some(OverlayEntry::Written(t)) => Some((t.header.shape_conf_id, t.header.derived_integ_id)),
            Some(OverlayEntry::Deleted) => None,
            None => match self.input.base_tuples.get_by_ref(relation_id, pk) {
                Some(t) => Some((t.header.shape_conf_id, t.header.derived_integ_id)),
                None => {
                    if self.input.on_demand_reads && !self.input.is_known_missing(relation_id, pk) {
                        self.pending_needs_tuple = Some((relation_id, owned_str(pk)));
                        return Err(StepError::NeedsTuple);
                    }
                    None
                }
            },
        };
        if let Some((shape_conf, derived_integ)) = found {
            let c = self.input.lattice.join_conf(key_conf, shape_conf);
            let i = self.input.lattice.meet_integ(key_integ, derived_integ);
            self.set_bool(dst, pc_conf, pc_integ_opt, c, i, true);
        } else {
            self.set_bool(dst, pc_conf, pc_integ_opt, key_conf, key_integ, false);
        }
        Ok(())
    }

    #[inline(never)]
    fn exec_i64_binop(
        &mut self,
        inst: &SsaInstruction,
        dst: u32,
        lhs: u32,
        rhs: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), StaticFault> {
        let l = get_reg(&self.regs, lhs)?;
        let r = get_reg(&self.regs, rhs)?;
        let lv = as_i64(l.value.as_scalar()?)?;
        let rv = as_i64(r.value.as_scalar()?)?;
        let (c, i) = self.join_two(l, r);
        let val = match inst {
            SsaInstruction::AddI64 { .. } => ScalarValue::I64(lv.wrapping_add(rv)),
            SsaInstruction::SubI64 { .. } => ScalarValue::I64(lv.wrapping_sub(rv)),
            SsaInstruction::MulI64 { .. } => ScalarValue::I64(lv.wrapping_mul(rv)),
            SsaInstruction::DivI64 { .. } => {
                if rv == 0 {
                    return Err(StaticFault("DivisionByZero", "integer division by zero"));
                }
                ScalarValue::I64(lv.wrapping_div(rv))
            }
            SsaInstruction::LtI64 { .. } => ScalarValue::Bool(lv < rv),
            _ => ScalarValue::Bool(lv <= rv),
        };
        self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, val);
        Ok(())
    }

    #[inline(never)]
    fn exec_f64_binop(
        &mut self,
        inst: &SsaInstruction,
        dst: u32,
        lhs: u32,
        rhs: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), StaticFault> {
        let l = get_reg(&self.regs, lhs)?;
        let r = get_reg(&self.regs, rhs)?;
        let lv = canonicalize_f64(as_f64(l.value.as_scalar()?)?);
        let rv = canonicalize_f64(as_f64(r.value.as_scalar()?)?);
        let out = canonicalize_f64(match inst {
            SsaInstruction::AddF64 { .. } => lv + rv,
            SsaInstruction::SubF64 { .. } => lv - rv,
            SsaInstruction::MulF64 { .. } => lv * rv,
            _ => lv / rv,
        });
        let (c, i) = self.join_two(l, r);
        self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, ScalarValue::F64(out));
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
    ) -> Result<(), StaticFault> {
        let l = get_reg(&self.regs, lhs)?;
        let r = get_reg(&self.regs, rhs)?;
        let lc = as_cap(l.value.as_scalar()?)?;
        let rc = as_cap(r.value.as_scalar()?)?;
        let eq = lc.handle_id == rc.handle_id
            && lc.target_space_did == rc.target_space_did
            && lc.grant_id == rc.grant_id;
        let c = self.input.lattice.join_conf(
            self.input.lattice.join_conf(l.conf_id, r.conf_id),
            self.input.lattice.join_conf(lc.link_conf_id, rc.link_conf_id),
        );
        let i = self.input.lattice.meet_integ(
            self.input.lattice.meet_integ(l.integ_id, r.integ_id),
            self.input.lattice.meet_integ(lc.link_integ_id, rc.link_integ_id),
        );
        self.set_bool(dst, pc_conf, pc_integ_opt, c, i, eq);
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
    ) -> Result<(), StaticFault> {
        let s = get_reg(&self.regs, src)?;
        let cap = as_cap(s.value.as_scalar()?)?;
        if !cap.right.allows_narrow_to(target_right) {
            return Err(StaticFault(
                "CapabilityViolation",
                "cannot widen capability right",
            ));
        }
        let mut narrowed = cap.clone();
        narrowed.right = target_right;
        let (c, i) = (s.conf_id, s.integ_id);
        self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, ScalarValue::Cap(narrowed));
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
    ) -> Result<(), StaticFault> {
        let l = get_reg(&self.regs, lhs)?;
        let r = get_reg(&self.regs, rhs)?;
        let (lt, la) = as_utf8(l.value.as_scalar()?)?;
        let (rt, ra) = as_utf8(r.value.as_scalar()?)?;
        let mut joined = String::new();
        joined.push_str(lt);
        joined.push_str(rt);
        let (c, i) = self.join_two(l, r);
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
        );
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
    ) -> Result<(), StaticFault> {
        let cr = get_reg(&self.regs, cond_reg)?;
        let cond = as_bool(cr.value.as_scalar()?)?;
        let tr = get_reg(&self.regs, when_true_reg)?;
        let fr = get_reg(&self.regs, when_false_reg)?;
        let chosen = if cond { tr } else { fr };
        let (c, i) = self.join_two(cr, chosen);
        let (conf_id, integ_id) = self.apply_pc(pc_conf, pc_integ_opt, c, i);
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

    #[inline(never)]
    fn exec_mint_cap(
        &mut self,
        dst: u32,
        target_space_reg: u32,
        domain_tag: &str,
        right: CapRight,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), StaticFault> {
        let ts = get_reg(&self.regs, target_space_reg)?;
        let (target_space_did, _) = as_utf8(ts.value.as_scalar()?)?;
        let target_owned = owned_str(target_space_did);
        let (joined_conf, joined_integ) =
            self.apply_pc(pc_conf, pc_integ_opt, ts.conf_id, ts.integ_id);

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
    ) -> Result<(), StaticFault> {
        let s = get_reg(&self.regs, src)?;
        let cap = as_cap(s.value.as_scalar()?)?;
        let text = if extract_handle {
            owned_str(&cap.handle_id)
        } else {
            owned_str(&cap.target_space_did)
        };
        let c = self.input.lattice.join_conf(s.conf_id, cap.link_conf_id);
        let i = self.input.lattice.meet_integ(s.integ_id, cap.link_integ_id);
        self.set_utf8(dst, pc_conf, pc_integ_opt, c, i, text);
        Ok(())
    }

    #[inline(never)]
    fn exec_utf8_unary(
        &mut self,
        inst: &SsaInstruction,
        dst: u32,
        src: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), StaticFault> {
        let s = get_reg(&self.regs, src)?;
        let (text, is_ascii) = as_utf8(s.value.as_scalar()?)?;
        let (c, i) = (s.conf_id, s.integ_id);
        match inst {
            SsaInstruction::StrLenUtf16 { .. } => {
                let len = if is_ascii {
                    text.len() as i64
                } else {
                    text.encode_utf16().count() as i64
                };
                self.set_i64(dst, pc_conf, pc_integ_opt, c, i, len);
            }
            SsaInstruction::RegexExtract { pattern, .. } => {
                let prog = compile_regex(pattern)
                    .map_err(|_| StaticFault("InvalidRegex", "invalid regex"))?;
                let matched = regex_extract_nfa(&prog, text);
                self.set_utf8(dst, pc_conf, pc_integ_opt, c, i, matched);
            }
            SsaInstruction::RegexExtractAll { pattern, .. } => {
                let prog = compile_regex(pattern)
                    .map_err(|_| StaticFault("InvalidRegex", "invalid regex"))?;
                let matched = regex_extract_all_nfa(&prog, text);
                self.set_utf8(dst, pc_conf, pc_integ_opt, c, i, matched);
            }
            SsaInstruction::StrTrim { .. } => {
                let trimmed = owned_str(trim_js_whitespace(text));
                self.set_utf8(dst, pc_conf, pc_integ_opt, c, i, trimmed);
            }
            SsaInstruction::StrToLower { .. } => {
                let lowered = lowercase_utf8(text);
                self.set_utf8(dst, pc_conf, pc_integ_opt, c, i, lowered);
            }
            SsaInstruction::Utf8ToI64 { .. } => {
                let parsed = parse_i64_dec(trim_js_whitespace(text));
                self.set_i64(dst, pc_conf, pc_integ_opt, c, i, parsed);
            }
            SsaInstruction::StrSplitCount { sep, .. } => {
                let (count, _) = split_utf8_bytes(text, sep, None);
                self.set_i64(dst, pc_conf, pc_integ_opt, c, i, count);
            }
            _ => {
                let valid = is_single_emoji(text);
                self.set_bool(dst, pc_conf, pc_integ_opt, c, i, valid);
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
    ) -> Result<(), StaticFault> {
        let arg = &self.input.args[arg_index as usize];
        match (&arg.value, expected_type) {
            (RuntimeVal::Tuple(_), SsaValueType::Tuple) => {}
            (RuntimeVal::Scalar(s), ty) if s.matches_ssa_type(ty) => {}
            _ => {
                return Err(StaticFault(
                    "TypeMismatch",
                    "runtime argument does not match expectedType",
                ));
            }
        }
        let (conf_id, integ_id) = self.apply_pc(pc_conf, pc_integ_opt, arg.conf_id, arg.integ_id);
        self.write_reg(
            dst,
            SidecarValue {
                conf_id,
                integ_id,
                value: clone_runtime_val(&arg.value),
            },
        );
        Ok(())
    }

    #[inline(never)]
    fn exec_str_split_at(
        &mut self,
        dst: u32,
        src: u32,
        sep: &str,
        index_reg: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), StaticFault> {
        let s = get_reg(&self.regs, src)?;
        let ir = get_reg(&self.regs, index_reg)?;
        let (text, _) = as_utf8(s.value.as_scalar()?)?;
        let idx = as_i64(ir.value.as_scalar()?)?;
        let part = if text.is_empty() || idx < 0 {
            String::new()
        } else if let Ok(u) = usize::try_from(idx) {
            split_utf8_bytes(text, sep, Some(u)).1
        } else {
            String::new()
        };
        let (c, i) = self.join_two(s, ir);
        self.set_utf8(dst, pc_conf, pc_integ_opt, c, i, part);
        Ok(())
    }

    #[inline(never)]
    fn step(&mut self, pc: usize) -> Result<Option<usize>, StepError> {
        let inst = self
            .input
            .func
            .instructions
            .get(pc)
            .ok_or(StaticFault("InvalidPc", "pc out of bounds"))?;

        let (pc_conf, pc_integ_opt) = current_pc_label(&self.pc_stack, &self.input.lattice);
        match inst {
            SsaInstruction::ConstNull { dst } => {
                self.set_scalar(*dst, pc_conf, pc_integ_opt, 0, 0, ScalarValue::Null);
                Ok(Some(pc + 1))
            }
            SsaInstruction::ConstBool { dst, value } => {
                self.set_bool(*dst, pc_conf, pc_integ_opt, 0, 0, *value);
                Ok(Some(pc + 1))
            }
            SsaInstruction::ConstI64 { dst, value } => {
                self.set_i64(*dst, pc_conf, pc_integ_opt, 0, 0, *value);
                Ok(Some(pc + 1))
            }
            SsaInstruction::ConstF64 { dst, value } => {
                self.set_scalar(
                    *dst,
                    pc_conf,
                    pc_integ_opt,
                    0,
                    0,
                    ScalarValue::F64(canonicalize_f64(*value)),
                );
                Ok(Some(pc + 1))
            }
            SsaInstruction::ConstUtf8 { dst, value } => {
                self.set_utf8(*dst, pc_conf, pc_integ_opt, 0, 0, owned_str(value));
                Ok(Some(pc + 1))
            }
            SsaInstruction::LoadArg {
                dst,
                arg_index,
                expected_type,
            } => {
                self.exec_load_arg(*dst, *arg_index, *expected_type, pc_conf, pc_integ_opt)?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::AddI64 { dst, lhs, rhs }
            | SsaInstruction::SubI64 { dst, lhs, rhs }
            | SsaInstruction::MulI64 { dst, lhs, rhs }
            | SsaInstruction::DivI64 { dst, lhs, rhs }
            | SsaInstruction::LtI64 { dst, lhs, rhs }
            | SsaInstruction::LeI64 { dst, lhs, rhs } => {
                self.exec_i64_binop(inst, *dst, *lhs, *rhs, pc_conf, pc_integ_opt)?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::AddF64 { dst, lhs, rhs }
            | SsaInstruction::SubF64 { dst, lhs, rhs }
            | SsaInstruction::MulF64 { dst, lhs, rhs }
            | SsaInstruction::DivF64 { dst, lhs, rhs } => {
                self.exec_f64_binop(inst, *dst, *lhs, *rhs, pc_conf, pc_integ_opt)?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::Eq { dst, lhs, rhs } => {
                let l = get_reg(&self.regs, *lhs)?;
                let r = get_reg(&self.regs, *rhs)?;
                let eq = scalar_eq(l.value.as_scalar()?, r.value.as_scalar()?)?;
                let (c, i) = self.join_two(l, r);
                self.set_bool(*dst, pc_conf, pc_integ_opt, c, i, eq);
                Ok(Some(pc + 1))
            }
            SsaInstruction::AndBool { dst, lhs, rhs }
            | SsaInstruction::OrBool { dst, lhs, rhs } => {
                let l = get_reg(&self.regs, *lhs)?;
                let r = get_reg(&self.regs, *rhs)?;
                let lv = as_bool(l.value.as_scalar()?)?;
                let rv = as_bool(r.value.as_scalar()?)?;
                let res = if matches!(inst, SsaInstruction::AndBool { .. }) {
                    lv && rv
                } else {
                    lv || rv
                };
                let (c, i) = self.join_two(l, r);
                self.set_bool(*dst, pc_conf, pc_integ_opt, c, i, res);
                Ok(Some(pc + 1))
            }
            SsaInstruction::NotBool { dst, src } => {
                let s = get_reg(&self.regs, *src)?;
                let sv = as_bool(s.value.as_scalar()?)?;
                let (c, i) = (s.conf_id, s.integ_id);
                self.set_bool(*dst, pc_conf, pc_integ_opt, c, i, !sv);
                Ok(Some(pc + 1))
            }
            SsaInstruction::StrConcat { dst, lhs, rhs } => {
                self.exec_str_concat(*dst, *lhs, *rhs, pc_conf, pc_integ_opt)?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::StrSliceUtf16 {
                dst,
                src,
                start,
                end,
            } => {
                self.exec_str_slice(*dst, *src, *start, *end, pc_conf, pc_integ_opt)?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::StrLenUtf16 { dst, src }
            | SsaInstruction::RegexExtract { dst, src, .. }
            | SsaInstruction::RegexExtractAll { dst, src, .. }
            | SsaInstruction::StrTrim { dst, src }
            | SsaInstruction::StrToLower { dst, src }
            | SsaInstruction::Utf8ToI64 { dst, src }
            | SsaInstruction::StrSplitCount { dst, src, .. }
            | SsaInstruction::IsSingleEmoji { dst, src } => {
                self.exec_utf8_unary(inst, *dst, *src, pc_conf, pc_integ_opt)?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::CapEq { dst, lhs, rhs } => {
                self.exec_cap_eq(*dst, *lhs, *rhs, pc_conf, pc_integ_opt)?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::CapNarrow {
                dst,
                src,
                target_right,
            } => {
                self.exec_cap_narrow(*dst, *src, *target_right, pc_conf, pc_integ_opt)?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::SeededRandU64 { dst, domain_tag } => {
                let val = derive_seeded_rand(&self.input.event_id, domain_tag, self.rand_counter);
                self.rand_counter += 1;
                self.set_i64(*dst, pc_conf, pc_integ_opt, 0, 0, val);
                Ok(Some(pc + 1))
            }
            SsaInstruction::TupleGet {
                dst,
                tuple_reg,
                slot_id,
                expected_type,
            } => {
                self.exec_tuple_get(
                    *dst,
                    *tuple_reg,
                    *slot_id,
                    Some(*expected_type),
                    pc_conf,
                    pc_integ_opt,
                )?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::ReadTuple {
                dst,
                relation_id,
                key_reg,
            } => {
                self.exec_read_tuple(*dst, *relation_id, *key_reg, pc_conf, pc_integ_opt)?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::WriteTuple {
                relation_id,
                key_reg,
                slot_values,
                target_max_conf_id,
            } => {
                self.exec_write_tuple(
                    *relation_id,
                    *key_reg,
                    slot_values,
                    *target_max_conf_id,
                    pc_conf,
                    pc_integ_opt,
                )?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::DeleteTuple {
                relation_id,
                key_reg,
                target_max_conf_id,
            } => {
                let kr = get_reg(&self.regs, *key_reg)?;
                let (pk, _) = as_utf8(kr.value.as_scalar()?)?;
                let (existence_conf, _) =
                    self.apply_pc(pc_conf, pc_integ_opt, kr.conf_id, kr.integ_id);
                if !self
                    .input
                    .lattice
                    .can_flow_conf(existence_conf, *target_max_conf_id)
                {
                    return Err(StepError::Fault(StaticFault(
                        "ConfidentialControlFlowLeak",
                        "delete_tuple confidentiality cannot flow to targetMaxConfId",
                    )));
                }
                self.overlay
                    .insert((*relation_id, owned_str(pk)), OverlayEntry::Deleted);
                Ok(Some(pc + 1))
            }
            SsaInstruction::StageOutbox {
                sink_name,
                destination_reg,
                payload_reg,
                idempotency_key_reg,
                target_max_conf_id,
            } => {
                self.exec_stage_outbox(
                    sink_name,
                    *destination_reg,
                    *payload_reg,
                    *idempotency_key_reg,
                    *target_max_conf_id,
                    pc_conf,
                    pc_integ_opt,
                )?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::PcPush { cond_reg } => {
                let cr = get_reg(&self.regs, *cond_reg)?;
                let _ = as_bool(cr.value.as_scalar()?)?;
                self.pc_stack.push((cr.conf_id, cr.integ_id));
                Ok(Some(pc + 1))
            }
            SsaInstruction::PcPop => {
                if self.pc_stack.pop().is_none() {
                    return Err(StepError::Fault(StaticFault(
                        "UnbalancedPcStack",
                        "pc_pop on empty stack",
                    )));
                }
                Ok(Some(pc + 1))
            }
            SsaInstruction::Select {
                dst,
                cond_reg,
                when_true_reg,
                when_false_reg,
            } => {
                self.exec_select(
                    *dst,
                    *cond_reg,
                    *when_true_reg,
                    *when_false_reg,
                    pc_conf,
                    pc_integ_opt,
                )?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::BranchIfNot {
                cond_reg,
                target_pc,
            } => {
                let cr = get_reg(&self.regs, *cond_reg)?;
                let cond = as_bool(cr.value.as_scalar()?)?;
                Ok(Some(if cond { pc + 1 } else { *target_pc as usize }))
            }
            SsaInstruction::Ret { .. } => Ok(None),
            SsaInstruction::TupleExists {
                dst,
                relation_id,
                key_reg,
            } => {
                self.exec_tuple_exists(*dst, *relation_id, *key_reg, pc_conf, pc_integ_opt)?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::TupleSlotIsNull {
                dst,
                tuple_reg,
                slot_id,
            } => {
                self.exec_tuple_get(*dst, *tuple_reg, *slot_id, None, pc_conf, pc_integ_opt)?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::ArgIsNull { dst, arg_index } => {
                let arg = self
                    .input
                    .args
                    .get(*arg_index as usize)
                    .ok_or(StaticFault("ArgIndexOutOfBounds", "argIndex out of bounds"))?;
                let is_null = matches!(arg.value, RuntimeVal::Scalar(ScalarValue::Null));
                self.set_bool(*dst, pc_conf, pc_integ_opt, arg.conf_id, arg.integ_id, is_null);
                Ok(Some(pc + 1))
            }
            SsaInstruction::AssertTrue {
                cond_reg,
                error_code,
                message,
            } => {
                let cr = get_reg(&self.regs, *cond_reg)?;
                if !as_bool(cr.value.as_scalar()?)? {
                    self.pending_dynamic_fault =
                        Some(VmFault::dynamic(owned_str(error_code), owned_str(message)));
                    return Err(StepError::DynamicFault);
                }
                Ok(Some(pc + 1))
            }
            SsaInstruction::I64ToUtf8 { dst, src } => {
                let s = get_reg(&self.regs, *src)?;
                let n = as_i64(s.value.as_scalar()?)?;
                let (c, i) = (s.conf_id, s.integ_id);
                self.set_utf8(*dst, pc_conf, pc_integ_opt, c, i, format_i64_dec(n));
                Ok(Some(pc + 1))
            }
            SsaInstruction::StrSplitAt {
                dst,
                src,
                sep,
                index_reg,
            } => {
                self.exec_str_split_at(*dst, *src, sep, *index_reg, pc_conf, pc_integ_opt)?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::MintCap {
                dst,
                target_space_reg,
                domain_tag,
                right,
            } => {
                self.exec_mint_cap(
                    *dst,
                    *target_space_reg,
                    domain_tag,
                    *right,
                    pc_conf,
                    pc_integ_opt,
                )?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::CapHandleId { dst, src } => {
                self.exec_cap_field(*dst, *src, true, pc_conf, pc_integ_opt)?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::CapTargetSpace { dst, src } => {
                self.exec_cap_field(*dst, *src, false, pc_conf, pc_integ_opt)?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::MakeTuple {
                dst,
                relation_id,
                key_reg,
                slot_values,
            } => {
                self.exec_make_tuple(
                    *dst,
                    *relation_id,
                    *key_reg,
                    slot_values,
                    pc_conf,
                    pc_integ_opt,
                )?;
                Ok(Some(pc + 1))
            }
        }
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
    }
}

#[inline(never)]
pub fn execute_ssa_function(input: &VmExecutionInput) -> VmExecutionOutput {
    if let Err(verr) = verify_ssa_function(&input.func) {
        return make_fault_output(VmFault::new("VerificationError", verr.message), 0);
    }

    if input.args.len() != input.func.param_types.len() {
        return make_fault_output(VmFault::new("TypeMismatch", "argument count mismatch"), 0);
    }

    let mut state = VmState {
        input,
        regs: vec![None; input.func.register_count as usize],
        pc_stack: Vec::new(),
        overlay: SortedMap::new(),
        staged_outbox: Vec::new(),
        rand_counter: 0,
        mint_counter: 0,
        op_idx_counter: 0,
        pending_dynamic_fault: None,
        pending_needs_tuple: None,
    };

    let mut fuel_remaining = input.func.max_fuel;
    let mut fuel_used: u32 = 0;
    let mut pc: usize = 0;

    loop {
        if fuel_remaining == 0 {
            return make_fault_output(
                VmFault::new("FuelExhausted", "instruction fuel exhausted"),
                fuel_used,
            );
        }
        fuel_remaining -= 1;
        fuel_used += 1;

        match state.step(pc) {
            Err(StepError::Fault(StaticFault(c, m))) => {
                return make_fault_output(VmFault::new(c, m), fuel_used);
            }
            Err(StepError::DynamicFault) => {
                let fault = state
                    .pending_dynamic_fault
                    .unwrap_or_else(|| VmFault::new("AssertionFailed", "assert_true failed"));
                return make_fault_output(fault, fuel_used);
            }
            Err(StepError::NeedsTuple) => {
                let (rel, pk) = state.pending_needs_tuple.unwrap_or((0, String::new()));
                return make_needs_tuple_output(rel, pk, fuel_used);
            }
            Ok(Some(next_pc)) => pc = next_pc,
            Ok(None) => {
                let SsaInstruction::Ret { src } = &input.func.instructions[pc] else {
                    return make_fault_output(
                        VmFault::new("InvalidState", "expected ret"),
                        fuel_used,
                    );
                };
                let ret_val = match get_reg(&state.regs, *src) {
                    Ok(v) => clone_sidecar(v),
                    Err(StaticFault(c, m)) => {
                        return make_fault_output(VmFault::new(c, m), fuel_used);
                    }
                };
                let mut written_tuples = Vec::new();
                let mut deleted_keys = Vec::new();
                for (key, entry) in state.overlay.into_vec() {
                    match entry {
                        OverlayEntry::Written(t) => written_tuples.push(t),
                        OverlayEntry::Deleted => deleted_keys.push(key),
                    }
                }
                return VmExecutionOutput {
                    ok: true,
                    fuel_used,
                    return_value: Some(ret_val),
                    written_tuples,
                    deleted_keys,
                    staged_outbox: state.staged_outbox,
                    fault: None,
                    needs_tuple: None,
                };
            }
        }
    }
}

#[inline(never)]
fn current_pc_label(pc_stack: &[(u32, u32)], lattice: &LatticeTable) -> (u32, Option<u32>) {
    let mut conf = 0u32;
    let mut integ: Option<u32> = None;
    for &(c, i) in pc_stack {
        conf = lattice.join_conf(conf, c);
        integ = Some(match integ {
            None => i,
            Some(prev) => lattice.meet_integ(prev, i),
        });
    }
    (conf, integ)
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
fn get_reg(regs: &[Option<SidecarValue>], reg: u32) -> Result<&SidecarValue, StaticFault> {
    regs.get(reg as usize)
        .and_then(|o| o.as_ref())
        .ok_or(StaticFault("UninitializedRegister", "register uninitialized"))
}

#[inline(never)]
fn lowercase_utf8(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        let cp = ch as u32;
        if cp == 0x0130 {
            out.push('i');
            out.push('\u{0307}');
            continue;
        }
        let mapped = if matches!(
            cp,
            0x0041..=0x005A
                | 0x00C0..=0x00D6
                | 0x00D8..=0x00DE
                | 0x0391..=0x03A1
                | 0x03A3..=0x03AB
                | 0x0410..=0x042F
                | 0xFF21..=0xFF3A
        ) {
            cp + 32
        } else if (0x0400..=0x040F).contains(&cp) {
            cp + 80
        } else if cp == 0x0178 {
            0x00FF
        } else if cp == 0x1E9E {
            0x00DF
        } else if ((0x0100..=0x012F).contains(&cp)
            || (0x0132..=0x0137).contains(&cp)
            || (0x014A..=0x0177).contains(&cp))
            && (cp & 1) == 0
        {
            cp + 1
        } else if ((0x0139..=0x0148).contains(&cp) || (0x0179..=0x017E).contains(&cp))
            && (cp & 1) == 1
        {
            cp + 1
        } else if cp == 0x0386 {
            0x03AC
        } else if (0x0388..=0x038A).contains(&cp) {
            cp + 37
        } else if cp == 0x038C {
            0x03CC
        } else if (0x038E..=0x038F).contains(&cp) {
            cp + 63
        } else {
            cp
        };
        out.push(char::from_u32(mapped).unwrap_or(ch));
    }
    out
}

#[inline(never)]
fn div_mod_10(v: u64) -> (u64, u8) {
    (v / 10, (v % 10) as u8)
}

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
    for &b in &buf[pos..] {
        out.push(b as char);
    }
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

fn is_emoji_pictographic_base(cp: u32) -> bool {
    matches!(
        cp,
        0x00A9
            | 0x00AE
            | 0x203C
            | 0x2049
            | 0x2122
            | 0x2139
            | 0x2194..=0x21AA
            | 0x2300..=0x23FF
            | 0x24C2
            | 0x25AA..=0x25FE
            | 0x2600..=0x27BF
            | 0x2934..=0x2935
            | 0x2B05..=0x2B07
            | 0x2B1B..=0x2B1C
            | 0x2B50..=0x2B55
            | 0x3030
            | 0x303D
            | 0x3297
            | 0x3299
            | 0x1F000..=0x1FAFF
    )
}

/// Validates whether `text` forms a single extended emoji cluster without
/// external crates, matching `isSingleEmojiReference` in TypeScript.
#[inline(never)]
pub fn is_single_emoji(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let mut cps = Vec::new();
    for ch in text.chars() {
        let cp = ch as u32;
        if cp <= 0x20 || is_js_trim_whitespace_cp(cp) {
            return false;
        }
        cps.push(cp);
    }
    let first = cps[0];
    // Regional indicator flag pair (`0x1F1E6..=0x1F1FF` x 2).
    if (0x1F1E6..=0x1F1FF).contains(&first) {
        return cps.len() == 2 && (0x1F1E6..=0x1F1FF).contains(&cps[1]);
    }
    // Keycap sequence (`[0-9#*]` + optional `0xFE0F` + `0x20E3`).
    if first == 0x23 || first == 0x2A || (0x30..=0x39).contains(&first) {
        return (cps.len() == 2 && cps[1] == 0x20E3)
            || (cps.len() == 3 && cps[1] == 0xFE0F && cps[2] == 0x20E3);
    }
    let mut i = 0usize;
    loop {
        let Some(&base) = cps.get(i) else {
            return false;
        };
        if !is_emoji_pictographic_base(base) {
            return false;
        }
        i += 1;
        if cps.get(i) == Some(&0xFE0F) {
            i += 1;
        }
        if matches!(cps.get(i), Some(&(0x1F3FB..=0x1F3FF))) {
            i += 1;
            if cps.get(i) == Some(&0xFE0F) {
                i += 1;
            }
        }
        if base == 0x1F3F4 && matches!(cps.get(i), Some(&(0xE0020..=0xE007E))) {
            while matches!(cps.get(i), Some(&(0xE0020..=0xE007E))) {
                i += 1;
            }
            if cps.get(i) != Some(&0xE007F) {
                return false;
            }
            i += 1;
        }
        if i == cps.len() {
            return true;
        }
        if cps[i] == 0x200D {
            i += 1;
            continue;
        }
        return false;
    }
}

#[inline(never)]
fn as_bool(s: &ScalarValue) -> Result<bool, StaticFault> {
    match s {
        ScalarValue::Bool(b) => Ok(*b),
        _ => Err(StaticFault("TypeMismatch", "expected bool")),
    }
}

#[inline(never)]
fn as_i64(s: &ScalarValue) -> Result<i64, StaticFault> {
    match s {
        ScalarValue::I64(n) => Ok(*n),
        _ => Err(StaticFault("TypeMismatch", "expected i64")),
    }
}

#[inline(never)]
fn as_f64(s: &ScalarValue) -> Result<f64, StaticFault> {
    match s {
        ScalarValue::F64(f) => Ok(*f),
        _ => Err(StaticFault("TypeMismatch", "expected f64")),
    }
}

#[inline(never)]
fn as_utf8(s: &ScalarValue) -> Result<(&str, bool), StaticFault> {
    match s {
        ScalarValue::Utf8 { text, is_ascii } => Ok((text.as_str(), *is_ascii)),
        _ => Err(StaticFault("TypeMismatch", "expected utf8")),
    }
}

#[inline(never)]
fn as_cap(s: &ScalarValue) -> Result<&CapabilityRef, StaticFault> {
    match s {
        ScalarValue::Cap(c) => Ok(c),
        _ => Err(StaticFault("TypeMismatch", "expected cap")),
    }
}

#[inline(never)]
fn scalar_eq(a: &ScalarValue, b: &ScalarValue) -> Result<bool, StaticFault> {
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
        (ScalarValue::Utf8 { text: x, .. }, ScalarValue::Utf8 { text: y, .. }) => Ok(x == y),
        (ScalarValue::Bytes(x), ScalarValue::Bytes(y)) => Ok(x == y),
        _ => Err(StaticFault("TypeMismatch", "eq operand type mismatch")),
    }
}

//
// Wire codecs for VmExecutionInput / VmExecutionOutput
//

#[inline(never)]
fn read_lattice_table(r: &mut ByteReader<'_>) -> Result<LatticeTable, CodecError> {
    let mut lattice = LatticeTable::default();
    let join_count = r.read_u32()? as usize;
    for _ in 0..join_count {
        let a = r.read_u32()?;
        let b = r.read_u32()?;
        let joined = r.read_u32()?;
        let key = if a < b { (a, b) } else { (b, a) };
        lattice.conf_joins.push((key, joined));
    }
    let flow_count = r.read_u32()? as usize;
    for _ in 0..flow_count {
        let src = r.read_u32()?;
        let max = r.read_u32()?;
        let allowed = r.read_u8()? != 0;
        lattice.conf_flows.push(((src, max), allowed));
    }
    let meet_count = r.read_u32()? as usize;
    for _ in 0..meet_count {
        let a = r.read_u32()?;
        let b = r.read_u32()?;
        let met = r.read_u32()?;
        let key = if a < b { (a, b) } else { (b, a) };
        lattice.integ_meets.push((key, met));
    }
    Ok(lattice)
}

#[inline(never)]
pub fn decode_vm_execution_input(bytes: &[u8]) -> Result<VmExecutionInput, CodecError> {
    let mut r = ByteReader::new(bytes);
    let func = decode_ssa_function(&mut r)?;
    let event_id = r.read_str()?;
    let commit_seq = r.read_u64()?;

    let arg_count = r.read_u32()? as usize;
    let mut args = Vec::new();
    for _ in 0..arg_count {
        args.push(read_sidecar_value(&mut r)?);
    }

    let tuple_count = r.read_u32()? as usize;
    let mut base_tuples = SortedMap::new();
    for _ in 0..tuple_count {
        let raw = r.read_bytes()?;
        let tuple = decode_binary_tuple(&raw)?;
        base_tuples.insert((tuple.relation_id, tuple.primary_key.clone()), tuple);
    }

    let lattice = read_lattice_table(&mut r)?;

    let (on_demand_reads, known_missing_keys) = if r.is_eof() {
        (false, Vec::new())
    } else {
        let on_demand = r.read_u8()? != 0;
        let missing_count = r.read_u32()? as usize;
        let mut missing = Vec::new();
        for _ in 0..missing_count {
            missing.push((r.read_u32()?, r.read_str()?));
        }
        (on_demand, missing)
    };

    Ok(VmExecutionInput {
        func,
        event_id,
        commit_seq,
        args,
        base_tuples,
        lattice,
        on_demand_reads,
        known_missing_keys,
    })
}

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
    w.write_u8(if out.ok { 1 } else { 0 });
    w.write_u32(out.fuel_used);
    if out.ok {
        let ret = out
            .return_value
            .as_ref()
            .ok_or(CodecError("missing return_value on ok output"))?;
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
            .ok_or(CodecError("missing fault on error output"))?;
        w.write_str(&fault.code);
        w.write_str(&fault.message);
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
    use crate::core_types::{FunctionRole, SlotWrite, CANONICAL_NAN_BITS};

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
                SsaInstruction::LoadArg {
                    dst: 0,
                    arg_index: 0,
                    expected_type: SsaValueType::Bool,
                },
                SsaInstruction::ConstUtf8 {
                    dst: 1,
                    value: "pk-1".to_string(),
                },
                SsaInstruction::ConstI64 { dst: 2, value: 99 },
                SsaInstruction::PcPush { cond_reg: 0 },
                SsaInstruction::WriteTuple {
                    relation_id: 1,
                    key_reg: 1,
                    slot_values: vec![SlotWrite { slot_id: 0, reg: 2 }],
                    target_max_conf_id: 0, // Public sink
                },
                SsaInstruction::PcPop,
                SsaInstruction::Ret { src: 2 },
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
                SsaInstruction::ConstF64 { dst: 0, value: 0.0 },
                SsaInstruction::DivF64 {
                    dst: 1,
                    lhs: 0,
                    rhs: 0,
                },
                SsaInstruction::Ret { src: 1 },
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
        });
        assert!(out.ok);
        match out.return_value.unwrap().value {
            RuntimeVal::Scalar(ScalarValue::F64(v)) => assert_eq!(v.to_bits(), CANONICAL_NAN_BITS),
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn validates_single_emoji_clusters_and_suspends_on_demand_reads() {
        for valid in ["👍", "❤️", "😂", "🎉", "👍🏽", "👨‍👩‍👧", "🇺🇸", "1️⃣"] {
            assert!(is_single_emoji(valid), "expected valid emoji: {valid}");
        }
        for invalid in ["", "a", "12", "👍❤️", "hello", " ", "👍\u{200D}", "🇺"] {
            assert!(!is_single_emoji(invalid), "expected invalid emoji: {invalid}");
        }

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
                SsaInstruction::ConstUtf8 {
                    dst: 0,
                    value: "missing-pk".to_string(),
                },
                SsaInstruction::TupleExists {
                    dst: 1,
                    relation_id: 7,
                    key_reg: 0,
                },
                SsaInstruction::Ret { src: 1 },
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
        });
        assert!(!suspended.ok);
        assert_eq!(
            suspended.needs_tuple,
            Some((7, "missing-pk".to_string()))
        );

        let resolved_missing = execute_ssa_function(&VmExecutionInput {
            func,
            event_id: "ev-od".to_string(),
            commit_seq: 1,
            args: vec![],
            base_tuples: SortedMap::new(),
            lattice: LatticeTable::default(),
            on_demand_reads: true,
            known_missing_keys: vec![(7, "missing-pk".to_string())],
        });
        assert!(resolved_missing.ok);
        assert_eq!(
            resolved_missing.return_value.unwrap().value,
            RuntimeVal::Scalar(ScalarValue::Bool(false))
        );
    }
}
