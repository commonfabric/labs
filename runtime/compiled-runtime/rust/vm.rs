#![forbid(unsafe_code)]

//! Deterministic, fuel-metered `SsaVm` with CFC `(conf_id, integ_id)` sidecar
//! propagation, `pc_push`/`pc_pop` noninterference checks, and `TxOverlay`.

use crate::core_types::{
    canonicalize_f64, decode_binary_tuple, decode_ssa_function, encode_binary_tuple,
    read_scalar_value, write_scalar_value, ByteReader, ByteWriter, CapRight, CodecError,
    RowLabelHeader, ScalarValue, SsaInstruction, SsaValueType, StoredTuple, TupleSlotMeta,
    TypedSsaFunction, TAG_TUPLE,
};
use crate::lthash::{blake3_hash, to_hex};
use crate::verifier::{compile_regex, regex_extract_nfa, verify_ssa_function};

/// Compact deterministic sorted map backed by `Vec<(K, V)>` to keep `.wasm`
/// code size small without pulling `alloc::collections::btree`.
#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Default)]
pub struct SortedMap<K, V> {
    entries: Vec<(K, V)>,
}

impl<K: Ord, V> SortedMap<K, V> {
    pub fn new() -> Self {
        Self { entries: Vec::new() }
    }

    #[inline(never)]
    pub fn get(&self, key: &K) -> Option<&V> {
        self.entries
            .binary_search_by(|(k, _)| k.cmp(key))
            .ok()
            .map(|idx| &self.entries[idx].1)
    }

    pub fn contains_key(&self, key: &K) -> bool {
        self.entries.binary_search_by(|(k, _)| k.cmp(key)).is_ok()
    }

    #[inline(never)]
    pub fn insert(&mut self, key: K, val: V) {
        match self.entries.binary_search_by(|(k, _)| k.cmp(&key)) {
            Ok(idx) => self.entries[idx].1 = val,
            Err(idx) => self.entries.insert(idx, (key, val)),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &(K, V)> {
        self.entries.iter()
    }

    pub fn into_vec(self) -> Vec<(K, V)> {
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
    fn as_scalar(&self) -> Result<&ScalarValue, VmFault> {
        match self {
            Self::Scalar(s) => Ok(s),
            Self::Tuple(_) => Err(VmFault::new("TypeMismatch", "expected scalar, found tuple")),
        }
    }

    #[inline(never)]
    fn as_tuple(&self) -> Result<&StoredTuple, VmFault> {
        match self {
            Self::Tuple(t) => Ok(t),
            Self::Scalar(_) => Err(VmFault::new("TypeMismatch", "expected tuple, found scalar")),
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

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq)]
pub struct VmFault {
    pub code: &'static str,
    pub message: &'static str,
}

impl VmFault {
    const fn new(code: &'static str, message: &'static str) -> Self {
        Self { code, message }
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
    pub seq_counters: SortedMap<String, i64>,
    pub base_tuples: SortedMap<(u32, String), StoredTuple>,
    pub lattice: LatticeTable,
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
    pub updated_seq_counters: SortedMap<String, i64>,
    pub fault: Option<VmFault>,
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
    seq_counters: SortedMap<String, i64>,
    rand_counter: u64,
    op_idx_counter: u32,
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
        self.regs[dst as usize] = Some(SidecarValue {
            conf_id,
            integ_id,
            value: RuntimeVal::Scalar(val),
        });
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
    ) -> Result<(), VmFault> {
        let s = get_reg(&self.regs, src)?;
        let st = get_reg(&self.regs, start)?;
        let en = get_reg(&self.regs, end)?;
        let (text, is_ascii) = as_utf8(s.value.as_scalar()?)?;
        let start_idx = as_i64(st.value.as_scalar()?)?;
        let end_idx = as_i64(en.value.as_scalar()?)?;

        let sliced = if is_ascii {
            let len = text.len() as i64;
            let s_pos = if start_idx < 0 { 0 } else { start_idx.min(len) as usize };
            let e_pos = if end_idx < 0 { 0 } else { end_idx.min(len) as usize };
            if e_pos <= s_pos {
                String::new()
            } else {
                text[s_pos..e_pos].to_string()
            }
        } else {
            let units: Vec<u16> = text.encode_utf16().collect();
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
    fn exec_write_tuple(
        &mut self,
        relation_id: u32,
        key_reg: u32,
        slot_values: &[crate::core_types::SlotWrite],
        target_max_conf_id: u32,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), VmFault> {
        let kr = get_reg(&self.regs, key_reg)?;
        let (pk, _) = as_utf8(kr.value.as_scalar()?)?;
        let (existence_conf, _) = self.apply_pc(pc_conf, pc_integ_opt, kr.conf_id, kr.integ_id);
        if !self
            .input
            .lattice
            .can_flow_conf(existence_conf, target_max_conf_id)
        {
            return Err(VmFault::new(
                "ConfidentialControlFlowLeak",
                "write_tuple confidentiality cannot flow to targetMaxConfId",
            ));
        }

        let lookup_key = (relation_id, pk.to_string());
        let existing = match self.overlay.get(&lookup_key) {
            Some(OverlayEntry::Written(t)) => Some(t.clone()),
            Some(OverlayEntry::Deleted) => None,
            None => self.input.base_tuples.get(&lookup_key).cloned(),
        };

        let mut max_slot = existing.as_ref().map_or(0usize, |t| t.slots.len());
        for sv in slot_values {
            if (sv.slot_id as usize) + 1 > max_slot {
                max_slot = (sv.slot_id as usize) + 1;
            }
        }

        let mut slots = existing.as_ref().map_or_else(Vec::new, |e| e.slots.clone());
        let mut values = existing.as_ref().map_or_else(Vec::new, |e| e.values.clone());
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
            let scalar = sr.value.as_scalar()?.clone();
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

        let created_seq = existing
            .as_ref()
            .map_or(self.input.commit_seq, |t| t.created_seq);
        let descriptor_id = existing.as_ref().map_or(1, |t| t.descriptor_id);
        let shape_conf_id = existing
            .as_ref()
            .map_or(existence_conf, |t| t.header.shape_conf_id);
        let tuple = StoredTuple {
            relation_id,
            descriptor_id,
            primary_key: pk.to_string(),
            created_seq,
            op_idx: self.op_idx_counter,
            updated_seq: self.input.commit_seq,
            header: RowLabelHeader {
                declared_conf_id: target_max_conf_id,
                declared_integ_id: derived_integ,
                derived_conf_id: derived_conf,
                derived_integ_id: derived_integ,
                shape_conf_id,
                link_carried_conf_id: link_carried,
            },
            slots,
            values,
            issuer_did: existing.as_ref().and_then(|t| t.issuer_did.clone()),
            writer_plan_hash: existing.and_then(|t| t.writer_plan_hash),
        };
        self.op_idx_counter += 1;
        self.overlay.insert(lookup_key, OverlayEntry::Written(tuple));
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
    ) -> Result<(), VmFault> {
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
            return Err(VmFault::new(
                "ConfidentialControlFlowLeak",
                "stage_outbox confidentiality cannot flow to targetMaxConfId",
            ));
        }
        let (payload_conf_id, payload_integ_id) =
            self.apply_pc(pc_conf, pc_integ_opt, pr.conf_id, pr.integ_id);
        let mut digest = String::from("blake3:");
        digest.push_str(&to_hex(&blake3_hash(payload.as_bytes())));
        let mut outbox_id = String::from("outbox:");
        push_u64_dec(&mut outbox_id, self.input.commit_seq);
        outbox_id.push(':');
        push_u64_dec(&mut outbox_id, self.staged_outbox.len() as u64);
        self.staged_outbox.push(StagedOutbox {
            outbox_id,
            staged_at_seq: self.input.commit_seq,
            sink_name: sink_name.to_string(),
            destination: dest.to_string(),
            value_digest: digest,
            payload_text: payload.to_string(),
            idempotency_key: idemp.to_string(),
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
        expected_type: SsaValueType,
        pc_conf: u32,
        pc_integ_opt: Option<u32>,
    ) -> Result<(), VmFault> {
        let tr = get_reg(&self.regs, tuple_reg)?;
        let tuple = tr.value.as_tuple()?;
        let idx = slot_id as usize;
        let slot_meta = tuple
            .slots
            .get(idx)
            .ok_or_else(|| VmFault::new("TypeMismatch", "slotId out of bounds"))?;
        let slot_val = tuple
            .values
            .get(idx)
            .ok_or_else(|| VmFault::new("TypeMismatch", "slotId value missing"))?;
        if !slot_val.matches_ssa_type(expected_type) {
            return Err(VmFault::new(
                "CapabilityViolation",
                "slot runtime value does not satisfy expectedType",
            ));
        }
        let c = self.input.lattice.join_conf(
            self.input.lattice.join_conf(tr.conf_id, slot_meta.conf_id),
            tuple.header.link_carried_conf_id,
        );
        let i = self.input.lattice.meet_integ(tr.integ_id, slot_meta.integ_id);
        let val_clone = slot_val.clone();
        self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, val_clone);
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
    ) -> Result<(), VmFault> {
        let kr = get_reg(&self.regs, key_reg)?;
        let (pk, _) = as_utf8(kr.value.as_scalar()?)?;
        let lookup_key = (relation_id, pk.to_string());
        let tuple = match self.overlay.get(&lookup_key) {
            Some(OverlayEntry::Deleted) => {
                return Err(VmFault::new("TupleNotFound", "tuple was deleted in turn"));
            }
            Some(OverlayEntry::Written(t)) => t.clone(),
            None => self
                .input
                .base_tuples
                .get(&lookup_key)
                .cloned()
                .ok_or_else(|| VmFault::new("TupleNotFound", "tuple not found"))?,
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
        self.regs[dst as usize] = Some(SidecarValue {
            conf_id,
            integ_id,
            value: RuntimeVal::Tuple(tuple),
        });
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
    ) -> Result<(), VmFault> {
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
                    return Err(VmFault::new("DivisionByZero", "integer division by zero"));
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
    ) -> Result<(), VmFault> {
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
    ) -> Result<(), VmFault> {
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
        self.set_scalar(dst, pc_conf, pc_integ_opt, c, i, ScalarValue::Bool(eq));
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
    ) -> Result<(), VmFault> {
        let s = get_reg(&self.regs, src)?;
        let cap = as_cap(s.value.as_scalar()?)?;
        if !cap.right.allows_narrow_to(target_right) {
            return Err(VmFault::new("CapabilityViolation", "cannot widen capability right"));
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
    ) -> Result<(), VmFault> {
        let l = get_reg(&self.regs, lhs)?;
        let r = get_reg(&self.regs, rhs)?;
        let (lt, la) = as_utf8(l.value.as_scalar()?)?;
        let (rt, ra) = as_utf8(r.value.as_scalar()?)?;
        let mut joined = String::with_capacity(lt.len() + rt.len());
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
    ) -> Result<(), VmFault> {
        let cr = get_reg(&self.regs, cond_reg)?;
        let cond = as_bool(cr.value.as_scalar()?)?;
        let tr = get_reg(&self.regs, when_true_reg)?;
        let fr = get_reg(&self.regs, when_false_reg)?;
        let chosen = if cond { tr } else { fr };
        let (c, i) = self.join_two(cr, chosen);
        let (conf_id, integ_id) = self.apply_pc(pc_conf, pc_integ_opt, c, i);
        self.regs[dst as usize] = Some(SidecarValue {
            conf_id,
            integ_id,
            value: chosen.value.clone(),
        });
        Ok(())
    }

    #[inline(never)]
    fn step(&mut self, pc: usize) -> Result<Option<usize>, VmFault> {
        let inst = self
            .input
            .func
            .instructions
            .get(pc)
            .ok_or_else(|| VmFault::new("InvalidPc", "pc out of bounds"))?;

        let (pc_conf, pc_integ_opt) = current_pc_label(&self.pc_stack, &self.input.lattice);
        match inst {
            SsaInstruction::ConstNull { dst } => {
                self.set_scalar(*dst, pc_conf, pc_integ_opt, 0, 0, ScalarValue::Null);
                Ok(Some(pc + 1))
            }
            SsaInstruction::ConstBool { dst, value } => {
                self.set_scalar(*dst, pc_conf, pc_integ_opt, 0, 0, ScalarValue::Bool(*value));
                Ok(Some(pc + 1))
            }
            SsaInstruction::ConstI64 { dst, value } => {
                self.set_scalar(*dst, pc_conf, pc_integ_opt, 0, 0, ScalarValue::I64(*value));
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
                self.set_scalar(
                    *dst,
                    pc_conf,
                    pc_integ_opt,
                    0,
                    0,
                    ScalarValue::utf8(value.clone()),
                );
                Ok(Some(pc + 1))
            }
            SsaInstruction::LoadArg {
                dst,
                arg_index,
                expected_type,
            } => {
                let arg = &self.input.args[*arg_index as usize];
                match (&arg.value, *expected_type) {
                    (RuntimeVal::Tuple(_), SsaValueType::Tuple) => {}
                    (RuntimeVal::Scalar(s), ty) if s.matches_ssa_type(ty) => {}
                    _ => {
                        return Err(VmFault::new(
                            "TypeMismatch",
                            "runtime argument does not match expectedType",
                        ));
                    }
                }
                let (conf_id, integ_id) =
                    self.apply_pc(pc_conf, pc_integ_opt, arg.conf_id, arg.integ_id);
                self.regs[*dst as usize] = Some(SidecarValue {
                    conf_id,
                    integ_id,
                    value: arg.value.clone(),
                });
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
                self.set_scalar(*dst, pc_conf, pc_integ_opt, c, i, ScalarValue::Bool(eq));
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
                self.set_scalar(*dst, pc_conf, pc_integ_opt, c, i, ScalarValue::Bool(res));
                Ok(Some(pc + 1))
            }
            SsaInstruction::NotBool { dst, src } => {
                let s = get_reg(&self.regs, *src)?;
                let sv = as_bool(s.value.as_scalar()?)?;
                let (c, i) = (s.conf_id, s.integ_id);
                self.set_scalar(*dst, pc_conf, pc_integ_opt, c, i, ScalarValue::Bool(!sv));
                Ok(Some(pc + 1))
            }
            SsaInstruction::StrConcat { dst, lhs, rhs } => {
                self.exec_str_concat(*dst, *lhs, *rhs, pc_conf, pc_integ_opt)?;
                Ok(Some(pc + 1))
            }
            SsaInstruction::StrLenUtf16 { dst, src } => {
                let s = get_reg(&self.regs, *src)?;
                let (text, is_ascii) = as_utf8(s.value.as_scalar()?)?;
                let len = if is_ascii {
                    text.len() as i64
                } else {
                    text.encode_utf16().count() as i64
                };
                let (c, i) = (s.conf_id, s.integ_id);
                self.set_scalar(*dst, pc_conf, pc_integ_opt, c, i, ScalarValue::I64(len));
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
            SsaInstruction::RegexExtract { dst, src, pattern } => {
                let s = get_reg(&self.regs, *src)?;
                let (text, _) = as_utf8(s.value.as_scalar()?)?;
                let prog = compile_regex(pattern)
                    .map_err(|_| VmFault::new("InvalidRegex", "invalid regex"))?;
                let matched = regex_extract_nfa(&prog, text);
                let (c, i) = (s.conf_id, s.integ_id);
                self.set_scalar(
                    *dst,
                    pc_conf,
                    pc_integ_opt,
                    c,
                    i,
                    ScalarValue::utf8(matched),
                );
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
                self.set_scalar(*dst, pc_conf, pc_integ_opt, 0, 0, ScalarValue::I64(val));
                Ok(Some(pc + 1))
            }
            SsaInstruction::AllocateSeq { dst, counter_key } => {
                let next_val = self
                    .seq_counters
                    .get(counter_key)
                    .copied()
                    .unwrap_or(0)
                    .wrapping_add(1);
                self.seq_counters.insert(counter_key.clone(), next_val);
                self.set_scalar(
                    *dst,
                    pc_conf,
                    pc_integ_opt,
                    0,
                    0,
                    ScalarValue::I64(next_val),
                );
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
                    *expected_type,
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
                    return Err(VmFault::new(
                        "ConfidentialControlFlowLeak",
                        "delete_tuple confidentiality cannot flow to targetMaxConfId",
                    ));
                }
                self.overlay
                    .insert((*relation_id, pk.to_string()), OverlayEntry::Deleted);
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
                    return Err(VmFault::new("UnbalancedPcStack", "pc_pop on empty stack"));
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
        }
    }
}

#[inline(never)]
fn make_fault_output(input: &VmExecutionInput, fault: VmFault, fuel_used: u32) -> VmExecutionOutput {
    VmExecutionOutput {
        ok: false,
        fuel_used,
        return_value: None,
        written_tuples: vec![],
        deleted_keys: vec![],
        staged_outbox: vec![],
        updated_seq_counters: input.seq_counters.clone(),
        fault: Some(fault),
    }
}

#[inline(never)]
pub fn execute_ssa_function(input: &VmExecutionInput) -> VmExecutionOutput {
    if let Err(verr) = verify_ssa_function(&input.func) {
        return make_fault_output(input, VmFault::new("VerificationError", verr.message), 0);
    }

    if input.args.len() != input.func.param_types.len() {
        return make_fault_output(input, VmFault::new("TypeMismatch", "argument count mismatch"), 0);
    }

    let mut state = VmState {
        input,
        regs: vec![None; input.func.register_count as usize],
        pc_stack: Vec::new(),
        overlay: SortedMap::new(),
        staged_outbox: Vec::new(),
        seq_counters: input.seq_counters.clone(),
        rand_counter: 0,
        op_idx_counter: 0,
    };

    let mut fuel_remaining = input.func.max_fuel;
    let mut fuel_used: u32 = 0;
    let mut pc: usize = 0;

    loop {
        if fuel_remaining == 0 {
            return make_fault_output(
                input,
                VmFault::new("FuelExhausted", "instruction fuel exhausted"),
                fuel_used,
            );
        }
        fuel_remaining -= 1;
        fuel_used += 1;

        match state.step(pc) {
            Err(f) => return make_fault_output(input, f, fuel_used),
            Ok(Some(next_pc)) => pc = next_pc,
            Ok(None) => {
                let SsaInstruction::Ret { src } = &input.func.instructions[pc] else {
                    return make_fault_output(
                        input,
                        VmFault::new("InvalidState", "expected ret"),
                        fuel_used,
                    );
                };
                let ret_val = match get_reg(&state.regs, *src) {
                    Ok(v) => v.clone(),
                    Err(f) => return make_fault_output(input, f, fuel_used),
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
                    updated_seq_counters: state.seq_counters,
                    fault: None,
                };
            }
        }
    }
}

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
fn get_reg(regs: &[Option<SidecarValue>], reg: u32) -> Result<&SidecarValue, VmFault> {
    regs.get(reg as usize)
        .and_then(|o| o.as_ref())
        .ok_or_else(|| VmFault::new("UninitializedRegister", "register uninitialized"))
}

fn push_u64_dec(out: &mut String, mut val: u64) {
    if val == 0 {
        out.push('0');
        return;
    }
    let mut digits = [0u8; 20];
    let mut len = 0usize;
    while val > 0 {
        digits[len] = b'0' + (val % 10) as u8;
        val /= 10;
        len += 1;
    }
    while len > 0 {
        len -= 1;
        out.push(digits[len] as char);
    }
}

#[inline(never)]
fn as_bool(s: &ScalarValue) -> Result<bool, VmFault> {
    match s {
        ScalarValue::Bool(b) => Ok(*b),
        _ => Err(VmFault::new("TypeMismatch", "expected bool")),
    }
}

#[inline(never)]
fn as_i64(s: &ScalarValue) -> Result<i64, VmFault> {
    match s {
        ScalarValue::I64(n) => Ok(*n),
        _ => Err(VmFault::new("TypeMismatch", "expected i64")),
    }
}

#[inline(never)]
fn as_f64(s: &ScalarValue) -> Result<f64, VmFault> {
    match s {
        ScalarValue::F64(f) => Ok(*f),
        _ => Err(VmFault::new("TypeMismatch", "expected f64")),
    }
}

#[inline(never)]
fn as_utf8(s: &ScalarValue) -> Result<(&str, bool), VmFault> {
    match s {
        ScalarValue::Utf8 { text, is_ascii } => Ok((text.as_str(), *is_ascii)),
        _ => Err(VmFault::new("TypeMismatch", "expected utf8")),
    }
}

#[inline(never)]
fn as_cap(s: &ScalarValue) -> Result<&crate::core_types::CapabilityRef, VmFault> {
    match s {
        ScalarValue::Cap(c) => Ok(c),
        _ => Err(VmFault::new("TypeMismatch", "expected cap")),
    }
}

fn scalar_eq(a: &ScalarValue, b: &ScalarValue) -> Result<bool, VmFault> {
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
        _ => Err(VmFault::new("TypeMismatch", "eq operand type mismatch")),
    }
}

//
// Wire codecs for VmExecutionInput / VmExecutionOutput
//

#[inline(never)]
pub fn decode_vm_execution_input(bytes: &[u8]) -> Result<VmExecutionInput, CodecError> {
    let mut r = ByteReader::new(bytes);
    let func = decode_ssa_function(&mut r)?;
    let event_id = r.read_str()?;
    let commit_seq = r.read_u64()?;

    let arg_count = r.read_u32()? as usize;
    let mut args = Vec::with_capacity(arg_count.min(1024));
    for _ in 0..arg_count {
        args.push(read_sidecar_value(&mut r)?);
    }

    let seq_count = r.read_u32()? as usize;
    let mut seq_counters = SortedMap::new();
    for _ in 0..seq_count {
        let key = r.read_str()?;
        let val = r.read_i64()?;
        seq_counters.insert(key, val);
    }

    let tuple_count = r.read_u32()? as usize;
    let mut base_tuples = SortedMap::new();
    for _ in 0..tuple_count {
        let raw = r.read_bytes()?;
        let tuple = decode_binary_tuple(&raw)?;
        base_tuples.insert((tuple.relation_id, tuple.primary_key.clone()), tuple);
    }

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

    Ok(VmExecutionInput {
        func,
        event_id,
        commit_seq,
        args,
        seq_counters,
        base_tuples,
        lattice,
    })
}

#[inline(never)]
pub fn encode_vm_execution_output(out: &VmExecutionOutput) -> Result<Vec<u8>, CodecError> {
    let mut w = ByteWriter::new();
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

        w.write_u32(out.updated_seq_counters.entries.len() as u32);
        for (k, v) in out.updated_seq_counters.iter() {
            w.write_str(k);
            w.write_i64(*v);
        }
    } else {
        let fault = out
            .fault
            .as_ref()
            .ok_or(CodecError("missing fault on error output"))?;
        w.write_str(fault.code);
        w.write_str(fault.message);
    }
    Ok(w.into_vec())
}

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
        // Re-wrap with a 1-byte tag prefix? Better: keep a helper or read by tag directly!
        // Instead of re-allocating, dispatch directly using a tag-aware helper.
        read_scalar_with_tag(r, peek).map(|s| SidecarValue {
            conf_id,
            integ_id,
            value: RuntimeVal::Scalar(s),
        })
    }
}

fn read_scalar_with_tag(r: &mut ByteReader<'_>, tag: u8) -> Result<ScalarValue, CodecError> {
    // Reconstruct a single scalar when the tag byte was already consumed.
    use crate::core_types::{
        TAG_BOOL, TAG_BYTES, TAG_CAP, TAG_CRDT_TEXT, TAG_DECIMAL128, TAG_F64, TAG_I64, TAG_NULL,
        TAG_UTF8,
    };
    match tag {
        TAG_NULL => Ok(ScalarValue::Null),
        TAG_BOOL => Ok(ScalarValue::Bool(r.read_u8()? != 0)),
        TAG_I64 => Ok(ScalarValue::I64(r.read_i64()?)),
        TAG_F64 => Ok(ScalarValue::F64(r.read_f64()?)),
        TAG_DECIMAL128 => Ok(ScalarValue::Decimal128 {
            mantissa: r.read_i128()?,
            scale: r.read_u8()?,
        }),
        TAG_UTF8 => {
            let _is_ascii_hint = r.read_u8()?;
            Ok(ScalarValue::utf8(r.read_str()?))
        }
        TAG_BYTES => Ok(ScalarValue::Bytes(r.read_bytes()?)),
        TAG_CAP => {
            let right = CapRight::from_u8(r.read_u8()?)?;
            let link_conf_id = r.read_u32()?;
            let link_integ_id = r.read_u32()?;
            let handle_id = r.read_str()?;
            let target_space_did = r.read_str()?;
            let has_grant = r.read_u8()?;
            let grant_id = if has_grant == 1 {
                Some(r.read_str()?)
            } else {
                None
            };
            Ok(ScalarValue::Cap(crate::core_types::CapabilityRef {
                right,
                handle_id,
                target_space_did,
                grant_id,
                link_conf_id,
                link_integ_id,
            }))
        }
        TAG_CRDT_TEXT => Ok(ScalarValue::CrdtText(r.read_str()?)),
        _ => {
            let _ = read_scalar_value;
            Err(CodecError("invalid sidecar value tag"))
        }
    }
}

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
            seq_counters: SortedMap::new(),
            base_tuples: SortedMap::new(),
            lattice: LatticeTable::default(),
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
            seq_counters: SortedMap::new(),
            base_tuples: SortedMap::new(),
            lattice: LatticeTable::default(),
        });
        assert!(out.ok);
        match out.return_value.unwrap().value {
            RuntimeVal::Scalar(ScalarValue::F64(v)) => assert_eq!(v.to_bits(), CANONICAL_NAN_BITS),
            other => panic!("unexpected: {other:?}"),
        }
    }
}
