#![forbid(unsafe_code)]

//! Core binary tuple format (`CFT1` with 16-byte-per-slot directory),
//! `TypedSsaFunction` IR types, and zero-dependency binary wire codecs.

pub const TUPLE_MAGIC: &[u8; 4] = b"CFT1";
pub const TUPLE_HEADER_BYTES: usize = 64;
pub const TUPLE_SLOT_ENTRY_BYTES: usize = 16;
pub const CANONICAL_NAN_BITS: u64 = 0x7ff8_0000_0000_0000;

pub const TAG_NULL: u8 = 0;
pub const TAG_BOOL: u8 = 1;
pub const TAG_I64: u8 = 2;
pub const TAG_F64: u8 = 3;
pub const TAG_DECIMAL128: u8 = 4;
pub const TAG_UTF8: u8 = 5;
pub const TAG_BYTES: u8 = 6;
pub const TAG_CAP: u8 = 7;
pub const TAG_CRDT_TEXT: u8 = 8;
pub const TAG_TUPLE: u8 = 9;

pub const FLAG_IS_ASCII: u8 = 0x01;
pub const FLAG_HAS_EXPIRY: u8 = 0x02;
pub const FLAG_BOOL_TRUE: u8 = 0x04;
pub const FLAG_HAS_SEQ_HI16: u8 = 0x08;

/// Canonicalizes any IEEE-754 `f64` NaN to the quiet NaN payload `0x7ff8_0000_0000_0000`.
#[inline]
pub fn canonicalize_f64(v: f64) -> f64 {
    if v.is_nan() {
        f64::from_bits(CANONICAL_NAN_BITS)
    } else {
        v
    }
}

/// Allocates an owned `String` copy without inlining slice growth at every callsite.
#[inline(never)]
pub fn owned_str(s: &str) -> String {
    let mut out = String::new();
    out.push_str(s);
    out
}

/// Collects Unicode scalar values of `s` without monomorphizing `SpecFromIterNested`.
#[inline(never)]
pub fn collect_chars(s: &str) -> Vec<char> {
    let mut out = Vec::new();
    for ch in s.chars() {
        out.push(ch);
    }
    out
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CapRight {
    Compare = 0,
    Read = 1,
    Write = 2,
    Stream = 3,
}

impl CapRight {
    pub fn from_u8(v: u8) -> Result<Self, CodecError> {
        match v {
            0 => Ok(Self::Compare),
            1 => Ok(Self::Read),
            2 => Ok(Self::Write),
            3 => Ok(Self::Stream),
            _ => Err(CodecError("invalid capability right tag")),
        }
    }

    pub fn allows_narrow_to(self, target: Self) -> bool {
        match (self, target) {
            (Self::Write, Self::Write | Self::Read | Self::Compare) => true,
            (Self::Stream, Self::Stream | Self::Read | Self::Compare) => true,
            (Self::Read, Self::Read | Self::Compare) => true,
            (Self::Compare, Self::Compare) => true,
            _ => false,
        }
    }

    pub fn satisfies_expected(self, expected: SsaValueType) -> bool {
        match expected {
            SsaValueType::CapCompare => true,
            SsaValueType::CapRead => matches!(self, Self::Read | Self::Write | Self::Stream),
            SsaValueType::CapWrite => matches!(self, Self::Write),
            SsaValueType::CapStream => matches!(self, Self::Stream),
            _ => false,
        }
    }
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq, Eq)]
pub struct CapabilityRef {
    pub right: CapRight,
    pub handle_id: String,
    pub target_space_did: String,
    pub grant_id: Option<String>,
    pub link_conf_id: u32,
    pub link_integ_id: u32,
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq)]
pub enum ScalarValue {
    Null,
    Bool(bool),
    I64(i64),
    F64(f64),
    Decimal128 { mantissa: i128, scale: u8 },
    Utf8 { text: String, is_ascii: bool },
    Bytes(Vec<u8>),
    Cap(CapabilityRef),
    CrdtText(String),
}

impl ScalarValue {
    #[inline(never)]
    pub fn utf8(text: String) -> Self {
        let is_ascii = text.is_ascii();
        Self::Utf8 { text, is_ascii }
    }

    #[inline(never)]
    pub fn matches_ssa_type(&self, expected: SsaValueType) -> bool {
        match (self, expected) {
            (Self::Null, SsaValueType::Null) => true,
            (Self::Bool(_), SsaValueType::Bool) => true,
            (Self::I64(_), SsaValueType::I64) => true,
            (Self::F64(_), SsaValueType::F64) => true,
            (Self::Decimal128 { .. }, SsaValueType::Decimal128) => true,
            (Self::Utf8 { .. }, SsaValueType::Utf8) => true,
            (Self::Bytes(_), SsaValueType::Bytes) => true,
            (Self::Cap(cap), _) => cap.right.satisfies_expected(expected),
            _ => false,
        }
    }
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RowLabelHeader {
    pub declared_conf_id: u32,
    pub declared_integ_id: u32,
    pub derived_conf_id: u32,
    pub derived_integ_id: u32,
    pub shape_conf_id: u32,
    pub link_carried_conf_id: u32,
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TupleSlotMeta {
    pub slot_id: u16,
    pub conf_id: u32,
    pub integ_id: u32,
    pub last_slot_write_seq: u64,
    pub expiry_epoch_sec: Option<u64>,
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq)]
pub struct DecodedTupleSlot {
    pub meta: TupleSlotMeta,
    pub value: ScalarValue,
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq)]
pub struct StoredTuple {
    pub relation_id: u32,
    pub descriptor_id: u32,
    pub primary_key: String,
    pub created_seq: u64,
    pub op_idx: u32,
    pub updated_seq: u64,
    pub header: RowLabelHeader,
    pub slots: Vec<TupleSlotMeta>,
    pub values: Vec<ScalarValue>,
    pub issuer_did: Option<String>,
    pub writer_plan_hash: Option<String>,
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SsaValueType {
    Null = 0,
    Bool = 1,
    I64 = 2,
    F64 = 3,
    Decimal128 = 4,
    Utf8 = 5,
    Bytes = 6,
    CapCompare = 7,
    CapRead = 8,
    CapWrite = 9,
    CapStream = 10,
    Tuple = 11,
}

impl SsaValueType {
    pub fn from_u8(v: u8) -> Result<Self, CodecError> {
        match v {
            0 => Ok(Self::Null),
            1 => Ok(Self::Bool),
            2 => Ok(Self::I64),
            3 => Ok(Self::F64),
            4 => Ok(Self::Decimal128),
            5 => Ok(Self::Utf8),
            6 => Ok(Self::Bytes),
            7 => Ok(Self::CapCompare),
            8 => Ok(Self::CapRead),
            9 => Ok(Self::CapWrite),
            10 => Ok(Self::CapStream),
            11 => Ok(Self::Tuple),
            _ => Err(CodecError("invalid SsaValueType tag")),
        }
    }

    pub fn is_cap(self) -> bool {
        matches!(
            self,
            Self::CapCompare | Self::CapRead | Self::CapWrite | Self::CapStream
        )
    }

    pub fn as_cap_right(self) -> Option<CapRight> {
        match self {
            Self::CapCompare => Some(CapRight::Compare),
            Self::CapRead => Some(CapRight::Read),
            Self::CapWrite => Some(CapRight::Write),
            Self::CapStream => Some(CapRight::Stream),
            _ => None,
        }
    }

    pub fn from_cap_right(right: CapRight) -> Self {
        match right {
            CapRight::Compare => Self::CapCompare,
            CapRight::Read => Self::CapRead,
            CapRight::Write => Self::CapWrite,
            CapRight::Stream => Self::CapStream,
        }
    }
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FunctionRole {
    Kernel = 0,
    Handler = 1,
}

impl FunctionRole {
    pub fn from_u8(v: u8) -> Result<Self, CodecError> {
        match v {
            0 => Ok(Self::Kernel),
            1 => Ok(Self::Handler),
            _ => Err(CodecError("invalid FunctionRole tag")),
        }
    }
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq)]
pub struct SlotWrite {
    pub slot_id: u16,
    pub reg: u32,
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq)]
pub enum SsaInstruction {
    ConstNull { dst: u32 },
    ConstBool { dst: u32, value: bool },
    ConstI64 { dst: u32, value: i64 },
    ConstF64 { dst: u32, value: f64 },
    ConstUtf8 { dst: u32, value: String },
    LoadArg { dst: u32, arg_index: u32, expected_type: SsaValueType },
    AddI64 { dst: u32, lhs: u32, rhs: u32 },
    SubI64 { dst: u32, lhs: u32, rhs: u32 },
    MulI64 { dst: u32, lhs: u32, rhs: u32 },
    DivI64 { dst: u32, lhs: u32, rhs: u32 },
    AddF64 { dst: u32, lhs: u32, rhs: u32 },
    SubF64 { dst: u32, lhs: u32, rhs: u32 },
    MulF64 { dst: u32, lhs: u32, rhs: u32 },
    DivF64 { dst: u32, lhs: u32, rhs: u32 },
    Eq { dst: u32, lhs: u32, rhs: u32 },
    LtI64 { dst: u32, lhs: u32, rhs: u32 },
    LeI64 { dst: u32, lhs: u32, rhs: u32 },
    AndBool { dst: u32, lhs: u32, rhs: u32 },
    OrBool { dst: u32, lhs: u32, rhs: u32 },
    NotBool { dst: u32, src: u32 },
    StrConcat { dst: u32, lhs: u32, rhs: u32 },
    StrLenUtf16 { dst: u32, src: u32 },
    StrSliceUtf16 { dst: u32, src: u32, start: u32, end: u32 },
    RegexExtract { dst: u32, src: u32, pattern: String },
    CapEq { dst: u32, lhs: u32, rhs: u32 },
    CapNarrow { dst: u32, src: u32, target_right: CapRight },
    SeededRandU64 { dst: u32, domain_tag: String },
    TupleGet { dst: u32, tuple_reg: u32, slot_id: u16, expected_type: SsaValueType },
    ReadTuple { dst: u32, relation_id: u32, key_reg: u32 },
    WriteTuple {
        relation_id: u32,
        key_reg: u32,
        slot_values: Vec<SlotWrite>,
        target_max_conf_id: u32,
    },
    DeleteTuple {
        relation_id: u32,
        key_reg: u32,
        target_max_conf_id: u32,
    },
    StageOutbox {
        sink_name: String,
        destination_reg: u32,
        payload_reg: u32,
        idempotency_key_reg: u32,
        target_max_conf_id: u32,
    },
    PcPush { cond_reg: u32 },
    PcPop,
    Select {
        dst: u32,
        cond_reg: u32,
        when_true_reg: u32,
        when_false_reg: u32,
    },
    BranchIfNot { cond_reg: u32, target_pc: u32 },
    Ret { src: u32 },
    TupleExists {
        dst: u32,
        relation_id: u32,
        key_reg: u32,
    },
    TupleSlotIsNull {
        dst: u32,
        tuple_reg: u32,
        slot_id: u16,
    },
    ArgIsNull {
        dst: u32,
        arg_index: u32,
    },
    AssertTrue {
        cond_reg: u32,
        error_code: String,
        message: String,
    },
    StrTrim {
        dst: u32,
        src: u32,
    },
    StrToLower {
        dst: u32,
        src: u32,
    },
    I64ToUtf8 {
        dst: u32,
        src: u32,
    },
    Utf8ToI64 {
        dst: u32,
        src: u32,
    },
    RegexExtractAll {
        dst: u32,
        src: u32,
        pattern: String,
    },
    StrSplitCount {
        dst: u32,
        src: u32,
        sep: String,
    },
    StrSplitAt {
        dst: u32,
        src: u32,
        sep: String,
        index_reg: u32,
    },
    IsSingleEmoji {
        dst: u32,
        src: u32,
    },
    MintCap {
        dst: u32,
        target_space_reg: u32,
        domain_tag: String,
        right: CapRight,
    },
    CapHandleId {
        dst: u32,
        src: u32,
    },
    CapTargetSpace {
        dst: u32,
        src: u32,
    },
    MakeTuple {
        dst: u32,
        relation_id: u32,
        key_reg: u32,
        slot_values: Vec<SlotWrite>,
    },
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq)]
pub struct TypedSsaFunction {
    pub name: String,
    pub role: FunctionRole,
    pub param_types: Vec<SsaValueType>,
    pub return_type: SsaValueType,
    pub register_count: u32,
    pub max_fuel: u32,
    pub declared_read_relations: Vec<u32>,
    pub declared_write_relations: Vec<u32>,
    pub instructions: Vec<SsaInstruction>,
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq)]
pub struct CodecError(pub &'static str);

pub struct ByteWriter {
    buf: Vec<u8>,
}

impl ByteWriter {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn with_capacity(_cap: usize) -> Self {
        Self { buf: Vec::new() }
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    #[inline(never)]
    pub fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    #[inline(never)]
    pub fn write_u16(&mut self, v: u16) {
        self.write_raw(&v.to_le_bytes());
    }

    #[inline(never)]
    pub fn write_u32(&mut self, v: u32) {
        self.write_raw(&v.to_le_bytes());
    }

    #[inline(never)]
    pub fn write_u64(&mut self, v: u64) {
        self.write_raw(&v.to_le_bytes());
    }

    #[inline(never)]
    pub fn write_i64(&mut self, v: i64) {
        self.write_raw(&v.to_le_bytes());
    }

    #[inline(never)]
    pub fn write_i128(&mut self, v: i128) {
        self.write_raw(&v.to_le_bytes());
    }

    #[inline(never)]
    pub fn write_f64(&mut self, v: f64) {
        self.write_raw(&canonicalize_f64(v).to_bits().to_le_bytes());
    }

    #[inline(never)]
    pub fn write_raw(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    #[inline(never)]
    pub fn write_bytes(&mut self, bytes: &[u8]) {
        self.write_u32(bytes.len() as u32);
        self.write_raw(bytes);
    }

    #[inline(never)]
    pub fn write_str(&mut self, s: &str) {
        self.write_bytes(s.as_bytes());
    }

    pub fn patch_u32(&mut self, offset: usize, v: u32) {
        let le = v.to_le_bytes();
        self.buf[offset..offset + 4].copy_from_slice(&le);
    }

    pub fn into_vec(self) -> Vec<u8> {
        self.buf
    }
}

pub struct ByteReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> ByteReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    pub fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    pub fn at(bytes: &'a [u8], pos: usize) -> Result<Self, CodecError> {
        if pos > bytes.len() {
            return Err(CodecError("offset out of bounds"));
        }
        Ok(Self { bytes, pos })
    }

    #[inline(never)]
    pub fn read_u8(&mut self) -> Result<u8, CodecError> {
        let b = self
            .bytes
            .get(self.pos)
            .copied()
            .ok_or(CodecError("unexpected EOF reading u8"))?;
        self.pos += 1;
        Ok(b)
    }

    #[inline(never)]
    pub fn read_u16(&mut self) -> Result<u16, CodecError> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 2)
            .ok_or(CodecError("unexpected EOF reading u16"))?;
        self.pos += 2;
        Ok(u16::from_le_bytes([slice[0], slice[1]]))
    }

    #[inline(never)]
    pub fn read_u32(&mut self) -> Result<u32, CodecError> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or(CodecError("unexpected EOF reading u32"))?;
        self.pos += 4;
        Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    #[inline(never)]
    pub fn read_u64(&mut self) -> Result<u64, CodecError> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 8)
            .ok_or(CodecError("unexpected EOF reading u64"))?;
        self.pos += 8;
        Ok(u64::from_le_bytes([
            slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
        ]))
    }

    #[inline(never)]
    pub fn read_i64(&mut self) -> Result<i64, CodecError> {
        Ok(self.read_u64()? as i64)
    }

    pub fn read_i128(&mut self) -> Result<i128, CodecError> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 16)
            .ok_or(CodecError("unexpected EOF reading i128"))?;
        self.pos += 16;
        let mut arr = [0u8; 16];
        arr.copy_from_slice(slice);
        Ok(i128::from_le_bytes(arr))
    }

    #[inline(never)]
    pub fn read_f64(&mut self) -> Result<f64, CodecError> {
        let bits = self.read_u64()?;
        Ok(canonicalize_f64(f64::from_bits(bits)))
    }

    #[inline(never)]
    pub fn read_bytes(&mut self) -> Result<Vec<u8>, CodecError> {
        let len = self.read_u32()? as usize;
        let slice = self
            .bytes
            .get(self.pos..self.pos + len)
            .ok_or(CodecError("unexpected EOF reading bytes"))?;
        self.pos += len;
        Ok(slice.to_vec())
    }

    #[inline(never)]
    pub fn read_str(&mut self) -> Result<String, CodecError> {
        let raw = self.read_bytes()?;
        String::from_utf8(raw).map_err(|_| CodecError("invalid UTF-8 string"))
    }
}

#[inline(never)]
fn write_cap_payload(w: &mut ByteWriter, cap: &CapabilityRef) {
    w.write_u8(cap.right as u8);
    w.write_u32(cap.link_conf_id);
    w.write_u32(cap.link_integ_id);
    w.write_str(&cap.handle_id);
    w.write_str(&cap.target_space_did);
    match &cap.grant_id {
        Some(g) => {
            w.write_u8(1);
            w.write_str(g);
        }
        None => w.write_u8(0),
    }
}

#[inline(never)]
fn read_cap_payload(r: &mut ByteReader<'_>) -> Result<CapabilityRef, CodecError> {
    let right = CapRight::from_u8(r.read_u8()?)?;
    let link_conf_id = r.read_u32()?;
    let link_integ_id = r.read_u32()?;
    let handle_id = r.read_str()?;
    let target_space_did = r.read_str()?;
    let has_grant = r.read_u8()?;
    let grant_id = if has_grant == 1 {
        Some(r.read_str()?)
    } else if has_grant == 0 {
        None
    } else {
        return Err(CodecError("invalid capability grant flag"));
    };
    Ok(CapabilityRef {
        right,
        handle_id,
        target_space_did,
        grant_id,
        link_conf_id,
        link_integ_id,
    })
}

/// Encodes a `StoredTuple` into the `CFT1` binary format with a 64-byte header,
/// 16-byte-per-slot directory, variable payload arena, and metadata trailer.
#[inline(never)]
pub fn encode_binary_tuple(tuple: &StoredTuple) -> Result<Vec<u8>, CodecError> {
    if tuple.slots.len() != tuple.values.len() {
        return Err(CodecError("tuple slots and values length mismatch"));
    }
    if tuple.slots.len() > u16::MAX as usize {
        return Err(CodecError("tuple exceeds max slot count"));
    }
    let slot_count = tuple.slots.len();
    let dir_bytes = slot_count * TUPLE_SLOT_ENTRY_BYTES;
    let mut header_flags: u16 = 0;
    if tuple.issuer_did.is_some() {
        header_flags |= 0x01;
    }
    if tuple.writer_plan_hash.is_some() {
        header_flags |= 0x02;
    }

    let mut w = ByteWriter::with_capacity(TUPLE_HEADER_BYTES + dir_bytes + 64);
    w.write_raw(TUPLE_MAGIC);
    w.write_u32(tuple.relation_id);
    w.write_u32(tuple.descriptor_id);
    w.write_u16(slot_count as u16);
    w.write_u16(header_flags);
    w.write_u32(tuple.header.declared_conf_id);
    w.write_u32(tuple.header.declared_integ_id);
    w.write_u32(tuple.header.derived_conf_id);
    w.write_u32(tuple.header.derived_integ_id);
    w.write_u32(tuple.header.shape_conf_id);
    w.write_u32(tuple.header.link_carried_conf_id);
    w.write_u64(tuple.created_seq);
    w.write_u64(tuple.updated_seq);
    w.write_u32(tuple.op_idx);
    let meta_offset_pos = w.len();
    w.write_u32(0); // Patched after writing payload arena.

    let dir_start = w.len();
    for _ in 0..dir_bytes {
        w.write_u8(0);
    }

    for idx in 0..slot_count {
        let meta = &tuple.slots[idx];
        let val = &tuple.values[idx];
        let mut flags: u8 = 0;
        let has_seq_hi16 = meta.last_slot_write_seq > u32::MAX as u64;
        if has_seq_hi16 {
            flags |= FLAG_HAS_SEQ_HI16;
        }
        if meta.expiry_epoch_sec.is_some() {
            flags |= FLAG_HAS_EXPIRY;
        }

        let tag = match val {
            ScalarValue::Null => TAG_NULL,
            ScalarValue::Bool(b) => {
                if *b {
                    flags |= FLAG_BOOL_TRUE;
                }
                TAG_BOOL
            }
            ScalarValue::I64(_) => TAG_I64,
            ScalarValue::F64(_) => TAG_F64,
            ScalarValue::Decimal128 { .. } => TAG_DECIMAL128,
            ScalarValue::Utf8 { is_ascii, .. } => {
                if *is_ascii {
                    flags |= FLAG_IS_ASCII;
                }
                TAG_UTF8
            }
            ScalarValue::Bytes(_) => TAG_BYTES,
            ScalarValue::Cap(_) => TAG_CAP,
            ScalarValue::CrdtText(_) => TAG_CRDT_TEXT,
        };

        let needs_arena = has_seq_hi16
            || meta.expiry_epoch_sec.is_some()
            || !matches!(val, ScalarValue::Null | ScalarValue::Bool(_));

        let payload_offset_or_inline: u32 = if needs_arena {
            let offset = w.len();
            if offset > 0x00FF_FFFF {
                return Err(CodecError("tuple payload exceeds 24-bit offset space"));
            }
            if has_seq_hi16 {
                w.write_u16(((meta.last_slot_write_seq >> 32) & 0xFFFF) as u16);
            }
            if let Some(exp) = meta.expiry_epoch_sec {
                w.write_u64(exp);
            }
            match val {
                ScalarValue::Null | ScalarValue::Bool(_) => {}
                ScalarValue::I64(n) => w.write_i64(*n),
                ScalarValue::F64(f) => w.write_f64(*f),
                ScalarValue::Decimal128 { mantissa, scale } => {
                    w.write_i128(*mantissa);
                    w.write_u8(*scale);
                }
                ScalarValue::Utf8 { text, .. } => w.write_str(text),
                ScalarValue::Bytes(bytes) => w.write_bytes(bytes),
                ScalarValue::Cap(cap) => write_cap_payload(&mut w, cap),
                ScalarValue::CrdtText(text) => w.write_str(text),
            }
            offset as u32
        } else if let ScalarValue::Bool(true) = val {
            1
        } else {
            0
        };

        let entry_pos = dir_start + idx * TUPLE_SLOT_ENTRY_BYTES;
        let tag_flags_and_offset =
            ((tag as u32) << 28) | ((flags as u32) << 24) | (payload_offset_or_inline & 0x00FF_FFFF);
        w.patch_u32(entry_pos, meta.conf_id);
        w.patch_u32(entry_pos + 4, meta.integ_id);
        w.patch_u32(entry_pos + 8, (meta.last_slot_write_seq & 0xFFFF_FFFF) as u32);
        w.patch_u32(entry_pos + 12, tag_flags_and_offset);
    }

    let meta_offset = w.len();
    w.patch_u32(meta_offset_pos, meta_offset as u32);
    w.write_str(&tuple.primary_key);
    if let Some(issuer) = &tuple.issuer_did {
        w.write_str(issuer);
    }
    if let Some(plan_hash) = &tuple.writer_plan_hash {
        w.write_str(plan_hash);
    }

    Ok(w.into_vec())
}

/// Reads a single `slot_id` from encoded `CFT1` tuple bytes in `O(1)` time
/// without scanning preceding variable-length fields.
#[inline(never)]
pub fn read_binary_tuple_slot(bytes: &[u8], slot_id: u16) -> Result<DecodedTupleSlot, CodecError> {
    if bytes.len() < TUPLE_HEADER_BYTES {
        return Err(CodecError("tuple buffer shorter than 64-byte header"));
    }
    if &bytes[0..4] != TUPLE_MAGIC {
        return Err(CodecError("invalid tuple magic header"));
    }
    let slot_count = u16::from_le_bytes([bytes[12], bytes[13]]);
    if slot_id >= slot_count {
        return Err(CodecError("slot_id out of bounds"));
    }
    let dir_off = TUPLE_HEADER_BYTES + (slot_id as usize) * TUPLE_SLOT_ENTRY_BYTES;
    if dir_off + TUPLE_SLOT_ENTRY_BYTES > bytes.len() {
        return Err(CodecError("tuple directory truncated"));
    }

    let conf_id = u32::from_le_bytes([
        bytes[dir_off],
        bytes[dir_off + 1],
        bytes[dir_off + 2],
        bytes[dir_off + 3],
    ]);
    let integ_id = u32::from_le_bytes([
        bytes[dir_off + 4],
        bytes[dir_off + 5],
        bytes[dir_off + 6],
        bytes[dir_off + 7],
    ]);
    let write_seq_lo32 = u32::from_le_bytes([
        bytes[dir_off + 8],
        bytes[dir_off + 9],
        bytes[dir_off + 10],
        bytes[dir_off + 11],
    ]);
    let tag_flags_and_offset = u32::from_le_bytes([
        bytes[dir_off + 12],
        bytes[dir_off + 13],
        bytes[dir_off + 14],
        bytes[dir_off + 15],
    ]);

    let tag = ((tag_flags_and_offset >> 28) & 0x0F) as u8;
    let flags = ((tag_flags_and_offset >> 24) & 0x0F) as u8;
    let offset_or_inline = (tag_flags_and_offset & 0x00FF_FFFF) as usize;

    let has_seq_hi16 = (flags & FLAG_HAS_SEQ_HI16) != 0;
    let has_expiry = (flags & FLAG_HAS_EXPIRY) != 0;
    let needs_arena =
        has_seq_hi16 || has_expiry || (tag != TAG_NULL && tag != TAG_BOOL);

    let mut r = if needs_arena {
        ByteReader::at(bytes, offset_or_inline)?
    } else {
        ByteReader::at(bytes, 0)?
    };

    let last_slot_write_seq = if has_seq_hi16 {
        let hi16 = r.read_u16()? as u64;
        (hi16 << 32) | (write_seq_lo32 as u64)
    } else {
        write_seq_lo32 as u64
    };

    let expiry_epoch_sec = if has_expiry {
        Some(r.read_u64()?)
    } else {
        None
    };

    let value = match tag {
        TAG_NULL => ScalarValue::Null,
        TAG_BOOL => ScalarValue::Bool((flags & FLAG_BOOL_TRUE) != 0 || (!needs_arena && offset_or_inline != 0)),
        TAG_I64 => ScalarValue::I64(r.read_i64()?),
        TAG_F64 => ScalarValue::F64(r.read_f64()?),
        TAG_DECIMAL128 => {
            let mantissa = r.read_i128()?;
            let scale = r.read_u8()?;
            ScalarValue::Decimal128 { mantissa, scale }
        }
        TAG_UTF8 => {
            let text = r.read_str()?;
            let is_ascii = (flags & FLAG_IS_ASCII) != 0;
            ScalarValue::Utf8 { text, is_ascii }
        }
        TAG_BYTES => ScalarValue::Bytes(r.read_bytes()?),
        TAG_CAP => ScalarValue::Cap(read_cap_payload(&mut r)?),
        TAG_CRDT_TEXT => ScalarValue::CrdtText(r.read_str()?),
        _ => return Err(CodecError("unknown tuple slot tag")),
    };

    Ok(DecodedTupleSlot {
        meta: TupleSlotMeta {
            slot_id,
            conf_id,
            integ_id,
            last_slot_write_seq,
            expiry_epoch_sec,
        },
        value,
    })
}

/// Decodes a complete `StoredTuple` from `CFT1` bytes.
#[inline(never)]
pub fn decode_binary_tuple(bytes: &[u8]) -> Result<StoredTuple, CodecError> {
    if bytes.len() < TUPLE_HEADER_BYTES {
        return Err(CodecError("tuple buffer shorter than 64-byte header"));
    }
    if &bytes[0..4] != TUPLE_MAGIC {
        return Err(CodecError("invalid tuple magic header"));
    }
    let mut hr = ByteReader::at(bytes, 4)?;
    let relation_id = hr.read_u32()?;
    let descriptor_id = hr.read_u32()?;
    let slot_count = hr.read_u16()?;
    let header_flags = hr.read_u16()?;
    let declared_conf_id = hr.read_u32()?;
    let declared_integ_id = hr.read_u32()?;
    let derived_conf_id = hr.read_u32()?;
    let derived_integ_id = hr.read_u32()?;
    let shape_conf_id = hr.read_u32()?;
    let link_carried_conf_id = hr.read_u32()?;
    let created_seq = hr.read_u64()?;
    let updated_seq = hr.read_u64()?;
    let op_idx = hr.read_u32()?;
    let meta_offset = hr.read_u32()? as usize;

    let mut slots = Vec::new();
    let mut values = Vec::new();
    for slot_id in 0..slot_count {
        let decoded = read_binary_tuple_slot(bytes, slot_id)?;
        slots.push(decoded.meta);
        values.push(decoded.value);
    }

    let mut mr = ByteReader::at(bytes, meta_offset)?;
    let primary_key = mr.read_str()?;
    let issuer_did = if (header_flags & 0x01) != 0 {
        Some(mr.read_str()?)
    } else {
        None
    };
    let writer_plan_hash = if (header_flags & 0x02) != 0 {
        Some(mr.read_str()?)
    } else {
        None
    };

    Ok(StoredTuple {
        relation_id,
        descriptor_id,
        primary_key,
        created_seq,
        op_idx,
        updated_seq,
        header: RowLabelHeader {
            declared_conf_id,
            declared_integ_id,
            derived_conf_id,
            derived_integ_id,
            shape_conf_id,
            link_carried_conf_id,
        },
        slots,
        values,
        issuer_did,
        writer_plan_hash,
    })
}

#[inline(never)]
fn read_3u32(r: &mut ByteReader<'_>) -> Result<(u32, u32, u32), CodecError> {
    Ok((r.read_u32()?, r.read_u32()?, r.read_u32()?))
}

#[inline(never)]
fn read_2u32(r: &mut ByteReader<'_>) -> Result<(u32, u32), CodecError> {
    Ok((r.read_u32()?, r.read_u32()?))
}

#[inline(never)]
fn read_slot_writes(r: &mut ByteReader<'_>) -> Result<Vec<SlotWrite>, CodecError> {
    let sv_count = r.read_u32()? as usize;
    let mut slot_values = Vec::new();
    for _ in 0..sv_count {
        slot_values.push(SlotWrite {
            slot_id: r.read_u16()?,
            reg: r.read_u32()?,
        });
    }
    Ok(slot_values)
}

#[inline(never)]
fn write_slot_writes(w: &mut ByteWriter, slot_values: &[SlotWrite]) {
    w.write_u32(slot_values.len() as u32);
    for sv in slot_values {
        w.write_u16(sv.slot_id);
        w.write_u32(sv.reg);
    }
}

/// Encodes a `TypedSsaFunction` into the binary wire frame.
#[inline(never)]
pub fn encode_ssa_function(w: &mut ByteWriter, func: &TypedSsaFunction) {
    w.write_str(&func.name);
    w.write_u8(func.role as u8);
    w.write_u32(func.param_types.len() as u32);
    for pt in &func.param_types {
        w.write_u8(*pt as u8);
    }
    w.write_u8(func.return_type as u8);
    w.write_u32(func.register_count);
    w.write_u32(func.max_fuel);
    w.write_u32(func.declared_read_relations.len() as u32);
    for rel in &func.declared_read_relations {
        w.write_u32(*rel);
    }
    w.write_u32(func.declared_write_relations.len() as u32);
    for rel in &func.declared_write_relations {
        w.write_u32(*rel);
    }
    w.write_u32(func.instructions.len() as u32);
    for inst in &func.instructions {
        match inst {
            SsaInstruction::ConstNull { dst } => {
                w.write_u8(0);
                w.write_u32(*dst);
            }
            SsaInstruction::ConstBool { dst, value } => {
                w.write_u8(1);
                w.write_u32(*dst);
                w.write_u8(if *value { 1 } else { 0 });
            }
            SsaInstruction::ConstI64 { dst, value } => {
                w.write_u8(2);
                w.write_u32(*dst);
                w.write_i64(*value);
            }
            SsaInstruction::ConstF64 { dst, value } => {
                w.write_u8(3);
                w.write_u32(*dst);
                w.write_f64(*value);
            }
            SsaInstruction::ConstUtf8 { dst, value } => {
                w.write_u8(4);
                w.write_u32(*dst);
                w.write_str(value);
            }
            SsaInstruction::LoadArg {
                dst,
                arg_index,
                expected_type,
            } => {
                w.write_u8(5);
                w.write_u32(*dst);
                w.write_u32(*arg_index);
                w.write_u8(*expected_type as u8);
            }
            SsaInstruction::AddI64 { dst, lhs, rhs } => {
                w.write_u8(6);
                w.write_u32(*dst);
                w.write_u32(*lhs);
                w.write_u32(*rhs);
            }
            SsaInstruction::SubI64 { dst, lhs, rhs } => {
                w.write_u8(7);
                w.write_u32(*dst);
                w.write_u32(*lhs);
                w.write_u32(*rhs);
            }
            SsaInstruction::MulI64 { dst, lhs, rhs } => {
                w.write_u8(8);
                w.write_u32(*dst);
                w.write_u32(*lhs);
                w.write_u32(*rhs);
            }
            SsaInstruction::DivI64 { dst, lhs, rhs } => {
                w.write_u8(9);
                w.write_u32(*dst);
                w.write_u32(*lhs);
                w.write_u32(*rhs);
            }
            SsaInstruction::AddF64 { dst, lhs, rhs } => {
                w.write_u8(10);
                w.write_u32(*dst);
                w.write_u32(*lhs);
                w.write_u32(*rhs);
            }
            SsaInstruction::SubF64 { dst, lhs, rhs } => {
                w.write_u8(11);
                w.write_u32(*dst);
                w.write_u32(*lhs);
                w.write_u32(*rhs);
            }
            SsaInstruction::MulF64 { dst, lhs, rhs } => {
                w.write_u8(12);
                w.write_u32(*dst);
                w.write_u32(*lhs);
                w.write_u32(*rhs);
            }
            SsaInstruction::DivF64 { dst, lhs, rhs } => {
                w.write_u8(13);
                w.write_u32(*dst);
                w.write_u32(*lhs);
                w.write_u32(*rhs);
            }
            SsaInstruction::Eq { dst, lhs, rhs } => {
                w.write_u8(14);
                w.write_u32(*dst);
                w.write_u32(*lhs);
                w.write_u32(*rhs);
            }
            SsaInstruction::LtI64 { dst, lhs, rhs } => {
                w.write_u8(15);
                w.write_u32(*dst);
                w.write_u32(*lhs);
                w.write_u32(*rhs);
            }
            SsaInstruction::LeI64 { dst, lhs, rhs } => {
                w.write_u8(16);
                w.write_u32(*dst);
                w.write_u32(*lhs);
                w.write_u32(*rhs);
            }
            SsaInstruction::AndBool { dst, lhs, rhs } => {
                w.write_u8(17);
                w.write_u32(*dst);
                w.write_u32(*lhs);
                w.write_u32(*rhs);
            }
            SsaInstruction::OrBool { dst, lhs, rhs } => {
                w.write_u8(18);
                w.write_u32(*dst);
                w.write_u32(*lhs);
                w.write_u32(*rhs);
            }
            SsaInstruction::NotBool { dst, src } => {
                w.write_u8(19);
                w.write_u32(*dst);
                w.write_u32(*src);
            }
            SsaInstruction::StrConcat { dst, lhs, rhs } => {
                w.write_u8(20);
                w.write_u32(*dst);
                w.write_u32(*lhs);
                w.write_u32(*rhs);
            }
            SsaInstruction::StrLenUtf16 { dst, src } => {
                w.write_u8(21);
                w.write_u32(*dst);
                w.write_u32(*src);
            }
            SsaInstruction::StrSliceUtf16 {
                dst,
                src,
                start,
                end,
            } => {
                w.write_u8(22);
                w.write_u32(*dst);
                w.write_u32(*src);
                w.write_u32(*start);
                w.write_u32(*end);
            }
            SsaInstruction::RegexExtract { dst, src, pattern } => {
                w.write_u8(23);
                w.write_u32(*dst);
                w.write_u32(*src);
                w.write_str(pattern);
            }
            SsaInstruction::CapEq { dst, lhs, rhs } => {
                w.write_u8(24);
                w.write_u32(*dst);
                w.write_u32(*lhs);
                w.write_u32(*rhs);
            }
            SsaInstruction::CapNarrow {
                dst,
                src,
                target_right,
            } => {
                w.write_u8(25);
                w.write_u32(*dst);
                w.write_u32(*src);
                w.write_u8(*target_right as u8);
            }
            SsaInstruction::SeededRandU64 { dst, domain_tag } => {
                w.write_u8(26);
                w.write_u32(*dst);
                w.write_str(domain_tag);
            }
            SsaInstruction::TupleGet {
                dst,
                tuple_reg,
                slot_id,
                expected_type,
            } => {
                w.write_u8(27);
                w.write_u32(*dst);
                w.write_u32(*tuple_reg);
                w.write_u16(*slot_id);
                w.write_u8(*expected_type as u8);
            }
            SsaInstruction::ReadTuple {
                dst,
                relation_id,
                key_reg,
            } => {
                w.write_u8(28);
                w.write_u32(*dst);
                w.write_u32(*relation_id);
                w.write_u32(*key_reg);
            }
            SsaInstruction::WriteTuple {
                relation_id,
                key_reg,
                slot_values,
                target_max_conf_id,
            } => {
                w.write_u8(29);
                w.write_u32(*relation_id);
                w.write_u32(*key_reg);
                write_slot_writes(w, slot_values);
                w.write_u32(*target_max_conf_id);
            }
            SsaInstruction::DeleteTuple {
                relation_id,
                key_reg,
                target_max_conf_id,
            } => {
                w.write_u8(30);
                w.write_u32(*relation_id);
                w.write_u32(*key_reg);
                w.write_u32(*target_max_conf_id);
            }
            SsaInstruction::StageOutbox {
                sink_name,
                destination_reg,
                payload_reg,
                idempotency_key_reg,
                target_max_conf_id,
            } => {
                w.write_u8(31);
                w.write_str(sink_name);
                w.write_u32(*destination_reg);
                w.write_u32(*payload_reg);
                w.write_u32(*idempotency_key_reg);
                w.write_u32(*target_max_conf_id);
            }
            SsaInstruction::PcPush { cond_reg } => {
                w.write_u8(32);
                w.write_u32(*cond_reg);
            }
            SsaInstruction::PcPop => {
                w.write_u8(33);
            }
            SsaInstruction::Select {
                dst,
                cond_reg,
                when_true_reg,
                when_false_reg,
            } => {
                w.write_u8(34);
                w.write_u32(*dst);
                w.write_u32(*cond_reg);
                w.write_u32(*when_true_reg);
                w.write_u32(*when_false_reg);
            }
            SsaInstruction::BranchIfNot {
                cond_reg,
                target_pc,
            } => {
                w.write_u8(35);
                w.write_u32(*cond_reg);
                w.write_u32(*target_pc);
            }
            SsaInstruction::Ret { src } => {
                w.write_u8(36);
                w.write_u32(*src);
            }
            SsaInstruction::TupleExists {
                dst,
                relation_id,
                key_reg,
            } => {
                w.write_u8(37);
                w.write_u32(*dst);
                w.write_u32(*relation_id);
                w.write_u32(*key_reg);
            }
            SsaInstruction::TupleSlotIsNull {
                dst,
                tuple_reg,
                slot_id,
            } => {
                w.write_u8(38);
                w.write_u32(*dst);
                w.write_u32(*tuple_reg);
                w.write_u16(*slot_id);
            }
            SsaInstruction::ArgIsNull { dst, arg_index } => {
                w.write_u8(39);
                w.write_u32(*dst);
                w.write_u32(*arg_index);
            }
            SsaInstruction::AssertTrue {
                cond_reg,
                error_code,
                message,
            } => {
                w.write_u8(40);
                w.write_u32(*cond_reg);
                w.write_str(error_code);
                w.write_str(message);
            }
            SsaInstruction::StrTrim { dst, src } => {
                w.write_u8(41);
                w.write_u32(*dst);
                w.write_u32(*src);
            }
            SsaInstruction::StrToLower { dst, src } => {
                w.write_u8(42);
                w.write_u32(*dst);
                w.write_u32(*src);
            }
            SsaInstruction::I64ToUtf8 { dst, src } => {
                w.write_u8(43);
                w.write_u32(*dst);
                w.write_u32(*src);
            }
            SsaInstruction::Utf8ToI64 { dst, src } => {
                w.write_u8(44);
                w.write_u32(*dst);
                w.write_u32(*src);
            }
            SsaInstruction::RegexExtractAll { dst, src, pattern } => {
                w.write_u8(45);
                w.write_u32(*dst);
                w.write_u32(*src);
                w.write_str(pattern);
            }
            SsaInstruction::StrSplitCount { dst, src, sep } => {
                w.write_u8(46);
                w.write_u32(*dst);
                w.write_u32(*src);
                w.write_str(sep);
            }
            SsaInstruction::StrSplitAt {
                dst,
                src,
                sep,
                index_reg,
            } => {
                w.write_u8(47);
                w.write_u32(*dst);
                w.write_u32(*src);
                w.write_str(sep);
                w.write_u32(*index_reg);
            }
            SsaInstruction::IsSingleEmoji { dst, src } => {
                w.write_u8(48);
                w.write_u32(*dst);
                w.write_u32(*src);
            }
            SsaInstruction::MintCap {
                dst,
                target_space_reg,
                domain_tag,
                right,
            } => {
                w.write_u8(49);
                w.write_u32(*dst);
                w.write_u32(*target_space_reg);
                w.write_str(domain_tag);
                w.write_u8(*right as u8);
            }
            SsaInstruction::CapHandleId { dst, src } => {
                w.write_u8(50);
                w.write_u32(*dst);
                w.write_u32(*src);
            }
            SsaInstruction::CapTargetSpace { dst, src } => {
                w.write_u8(51);
                w.write_u32(*dst);
                w.write_u32(*src);
            }
            SsaInstruction::MakeTuple {
                dst,
                relation_id,
                key_reg,
                slot_values,
            } => {
                w.write_u8(52);
                w.write_u32(*dst);
                w.write_u32(*relation_id);
                w.write_u32(*key_reg);
                write_slot_writes(w, slot_values);
            }
        }
    }
}

#[inline(never)]
fn read_u32_vec(r: &mut ByteReader<'_>) -> Result<Vec<u32>, CodecError> {
    let count = r.read_u32()? as usize;
    let mut out = Vec::new();
    for _ in 0..count {
        out.push(r.read_u32()?);
    }
    Ok(out)
}

#[inline(never)]
fn push_inst(instructions: &mut Vec<SsaInstruction>, inst: SsaInstruction) {
    instructions.push(inst);
}

#[inline(never)]
fn decode_one_instruction(r: &mut ByteReader<'_>) -> Result<SsaInstruction, CodecError> {
    let op = r.read_u8()?;
    let inst = match op {
        0 => SsaInstruction::ConstNull { dst: r.read_u32()? },
        1 => SsaInstruction::ConstBool {
            dst: r.read_u32()?,
            value: r.read_u8()? != 0,
        },
        2 => SsaInstruction::ConstI64 {
            dst: r.read_u32()?,
            value: r.read_i64()?,
        },
        3 => SsaInstruction::ConstF64 {
            dst: r.read_u32()?,
            value: r.read_f64()?,
        },
        4 => SsaInstruction::ConstUtf8 {
            dst: r.read_u32()?,
            value: r.read_str()?,
        },
        5 => {
            let (dst, arg_index) = read_2u32(r)?;
            SsaInstruction::LoadArg {
                dst,
                arg_index,
                expected_type: SsaValueType::from_u8(r.read_u8()?)?,
            }
        }
        6..=18 | 20 | 24 => {
            let (dst, lhs, rhs) = read_3u32(r)?;
            match op {
                6 => SsaInstruction::AddI64 { dst, lhs, rhs },
                7 => SsaInstruction::SubI64 { dst, lhs, rhs },
                8 => SsaInstruction::MulI64 { dst, lhs, rhs },
                9 => SsaInstruction::DivI64 { dst, lhs, rhs },
                10 => SsaInstruction::AddF64 { dst, lhs, rhs },
                11 => SsaInstruction::SubF64 { dst, lhs, rhs },
                12 => SsaInstruction::MulF64 { dst, lhs, rhs },
                13 => SsaInstruction::DivF64 { dst, lhs, rhs },
                14 => SsaInstruction::Eq { dst, lhs, rhs },
                15 => SsaInstruction::LtI64 { dst, lhs, rhs },
                16 => SsaInstruction::LeI64 { dst, lhs, rhs },
                17 => SsaInstruction::AndBool { dst, lhs, rhs },
                18 => SsaInstruction::OrBool { dst, lhs, rhs },
                20 => SsaInstruction::StrConcat { dst, lhs, rhs },
                _ => SsaInstruction::CapEq { dst, lhs, rhs },
            }
        }
        19 | 21 | 39 | 41..=44 | 48 | 50 | 51 => {
            let (dst, src) = read_2u32(r)?;
            match op {
                19 => SsaInstruction::NotBool { dst, src },
                21 => SsaInstruction::StrLenUtf16 { dst, src },
                39 => SsaInstruction::ArgIsNull {
                    dst,
                    arg_index: src,
                },
                41 => SsaInstruction::StrTrim { dst, src },
                42 => SsaInstruction::StrToLower { dst, src },
                43 => SsaInstruction::I64ToUtf8 { dst, src },
                44 => SsaInstruction::Utf8ToI64 { dst, src },
                48 => SsaInstruction::IsSingleEmoji { dst, src },
                50 => SsaInstruction::CapHandleId { dst, src },
                _ => SsaInstruction::CapTargetSpace { dst, src },
            }
        }
        22 | 34 => {
            let (a, b) = read_2u32(r)?;
            let (c, d) = read_2u32(r)?;
            if op == 22 {
                SsaInstruction::StrSliceUtf16 {
                    dst: a,
                    src: b,
                    start: c,
                    end: d,
                }
            } else {
                SsaInstruction::Select {
                    dst: a,
                    cond_reg: b,
                    when_true_reg: c,
                    when_false_reg: d,
                }
            }
        }
        23 | 45 | 46 => {
            let (dst, src) = read_2u32(r)?;
            let s = r.read_str()?;
            match op {
                23 => SsaInstruction::RegexExtract {
                    dst,
                    src,
                    pattern: s,
                },
                45 => SsaInstruction::RegexExtractAll {
                    dst,
                    src,
                    pattern: s,
                },
                _ => SsaInstruction::StrSplitCount { dst, src, sep: s },
            }
        }
        25 => {
            let (dst, src) = read_2u32(r)?;
            SsaInstruction::CapNarrow {
                dst,
                src,
                target_right: CapRight::from_u8(r.read_u8()?)?,
            }
        }
        26 => SsaInstruction::SeededRandU64 {
            dst: r.read_u32()?,
            domain_tag: r.read_str()?,
        },
        27 => {
            let (dst, tuple_reg) = read_2u32(r)?;
            SsaInstruction::TupleGet {
                dst,
                tuple_reg,
                slot_id: r.read_u16()?,
                expected_type: SsaValueType::from_u8(r.read_u8()?)?,
            }
        }
        28 | 30 | 37 => {
            let (a, b, c) = read_3u32(r)?;
            match op {
                28 => SsaInstruction::ReadTuple {
                    dst: a,
                    relation_id: b,
                    key_reg: c,
                },
                30 => SsaInstruction::DeleteTuple {
                    relation_id: a,
                    key_reg: b,
                    target_max_conf_id: c,
                },
                _ => SsaInstruction::TupleExists {
                    dst: a,
                    relation_id: b,
                    key_reg: c,
                },
            }
        }
        29 => {
            let (relation_id, key_reg) = read_2u32(r)?;
            let slot_values = read_slot_writes(r)?;
            SsaInstruction::WriteTuple {
                relation_id,
                key_reg,
                slot_values,
                target_max_conf_id: r.read_u32()?,
            }
        }
        31 => {
            let sink_name = r.read_str()?;
            let (destination_reg, payload_reg, idempotency_key_reg) = read_3u32(r)?;
            SsaInstruction::StageOutbox {
                sink_name,
                destination_reg,
                payload_reg,
                idempotency_key_reg,
                target_max_conf_id: r.read_u32()?,
            }
        }
        32 => SsaInstruction::PcPush {
            cond_reg: r.read_u32()?,
        },
        33 => SsaInstruction::PcPop,
        35 => {
            let (cond_reg, target_pc) = read_2u32(r)?;
            SsaInstruction::BranchIfNot {
                cond_reg,
                target_pc,
            }
        }
        36 => SsaInstruction::Ret { src: r.read_u32()? },
        38 => {
            let (dst, tuple_reg) = read_2u32(r)?;
            SsaInstruction::TupleSlotIsNull {
                dst,
                tuple_reg,
                slot_id: r.read_u16()?,
            }
        }
        40 => SsaInstruction::AssertTrue {
            cond_reg: r.read_u32()?,
            error_code: r.read_str()?,
            message: r.read_str()?,
        },
        47 => {
            let (dst, src) = read_2u32(r)?;
            SsaInstruction::StrSplitAt {
                dst,
                src,
                sep: r.read_str()?,
                index_reg: r.read_u32()?,
            }
        }
        49 => {
            let (dst, target_space_reg) = read_2u32(r)?;
            SsaInstruction::MintCap {
                dst,
                target_space_reg,
                domain_tag: r.read_str()?,
                right: CapRight::from_u8(r.read_u8()?)?,
            }
        }
        52 => {
            let (dst, relation_id, key_reg) = read_3u32(r)?;
            SsaInstruction::MakeTuple {
                dst,
                relation_id,
                key_reg,
                slot_values: read_slot_writes(r)?,
            }
        }
        _ => return Err(CodecError("unknown SSA instruction opcode")),
    };
    Ok(inst)
}

/// Decodes a `TypedSsaFunction` from the binary wire frame.
#[inline(never)]
pub fn decode_ssa_function(r: &mut ByteReader<'_>) -> Result<TypedSsaFunction, CodecError> {
    let name = r.read_str()?;
    let role = FunctionRole::from_u8(r.read_u8()?)?;
    let param_count = r.read_u32()? as usize;
    let mut param_types = Vec::new();
    for _ in 0..param_count {
        param_types.push(SsaValueType::from_u8(r.read_u8()?)?);
    }
    let return_type = SsaValueType::from_u8(r.read_u8()?)?;
    let register_count = r.read_u32()?;
    let max_fuel = r.read_u32()?;
    let declared_read_relations = read_u32_vec(r)?;
    let declared_write_relations = read_u32_vec(r)?;

    let inst_count = r.read_u32()? as usize;
    let mut instructions = Vec::new();
    for _ in 0..inst_count {
        push_inst(&mut instructions, decode_one_instruction(r)?);
    }

    Ok(TypedSsaFunction {
        name,
        role,
        param_types,
        return_type,
        register_count,
        max_fuel,
        declared_read_relations,
        declared_write_relations,
        instructions,
    })
}

/// Encodes a `DecodedTupleSlot` result frame `[ok=1, conf, integ, seq, has_exp, exp?, tag, ...]`.
#[inline(never)]
pub fn encode_decoded_slot_frame(slot: &DecodedTupleSlot) -> Vec<u8> {
    let mut w = ByteWriter::new();
    w.write_u8(1);
    w.write_u16(slot.meta.slot_id);
    w.write_u32(slot.meta.conf_id);
    w.write_u32(slot.meta.integ_id);
    w.write_u64(slot.meta.last_slot_write_seq);
    match slot.meta.expiry_epoch_sec {
        Some(exp) => {
            w.write_u8(1);
            w.write_u64(exp);
        }
        None => w.write_u8(0),
    }
    write_scalar_value(&mut w, &slot.value);
    w.into_vec()
}

#[inline(never)]
pub fn write_scalar_value(w: &mut ByteWriter, val: &ScalarValue) {
    match val {
        ScalarValue::Null => w.write_u8(TAG_NULL),
        ScalarValue::Bool(b) => {
            w.write_u8(TAG_BOOL);
            w.write_u8(if *b { 1 } else { 0 });
        }
        ScalarValue::I64(n) => {
            w.write_u8(TAG_I64);
            w.write_i64(*n);
        }
        ScalarValue::F64(f) => {
            w.write_u8(TAG_F64);
            w.write_f64(*f);
        }
        ScalarValue::Decimal128 { mantissa, scale } => {
            w.write_u8(TAG_DECIMAL128);
            w.write_i128(*mantissa);
            w.write_u8(*scale);
        }
        ScalarValue::Utf8 { text, is_ascii } => {
            w.write_u8(TAG_UTF8);
            w.write_u8(if *is_ascii { 1 } else { 0 });
            w.write_str(text);
        }
        ScalarValue::Bytes(bytes) => {
            w.write_u8(TAG_BYTES);
            w.write_bytes(bytes);
        }
        ScalarValue::Cap(cap) => {
            w.write_u8(TAG_CAP);
            write_cap_payload(w, cap);
        }
        ScalarValue::CrdtText(text) => {
            w.write_u8(TAG_CRDT_TEXT);
            w.write_str(text);
        }
    }
}

#[inline(never)]
pub fn read_scalar_value(r: &mut ByteReader<'_>) -> Result<ScalarValue, CodecError> {
    let tag = r.read_u8()?;
    read_scalar_with_tag(r, tag)
}

#[inline(never)]
pub fn read_scalar_with_tag(r: &mut ByteReader<'_>, tag: u8) -> Result<ScalarValue, CodecError> {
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
        TAG_CAP => Ok(ScalarValue::Cap(read_cap_payload(r)?)),
        TAG_CRDT_TEXT => Ok(ScalarValue::CrdtText(r.read_str()?)),
        _ => Err(CodecError("invalid scalar value tag")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_tuple_round_trips_and_reads_slot_in_o1() {
        let tuple = StoredTuple {
            relation_id: 7,
            descriptor_id: 3,
            primary_key: "pk-42".to_string(),
            created_seq: 10,
            op_idx: 1,
            updated_seq: 15,
            header: RowLabelHeader {
                declared_conf_id: 1,
                declared_integ_id: 2,
                derived_conf_id: 1,
                derived_integ_id: 2,
                shape_conf_id: 0,
                link_carried_conf_id: 0,
            },
            slots: vec![
                TupleSlotMeta {
                    slot_id: 0,
                    conf_id: 0,
                    integ_id: 0,
                    last_slot_write_seq: 10,
                    expiry_epoch_sec: None,
                },
                TupleSlotMeta {
                    slot_id: 1,
                    conf_id: 2,
                    integ_id: 5,
                    last_slot_write_seq: 0x0002_0000_0010,
                    expiry_epoch_sec: Some(1_700_000_000),
                },
                TupleSlotMeta {
                    slot_id: 2,
                    conf_id: 1,
                    integ_id: 3,
                    last_slot_write_seq: 15,
                    expiry_epoch_sec: None,
                },
            ],
            values: vec![
                ScalarValue::utf8("hello 🚀".to_string()),
                ScalarValue::F64(f64::from_bits(0x7ff0_1234_5678_9abc)),
                ScalarValue::Cap(CapabilityRef {
                    right: CapRight::Write,
                    handle_id: "h-1".to_string(),
                    target_space_did: "did:cf:space".to_string(),
                    grant_id: Some("grant-9".to_string()),
                    link_conf_id: 1,
                    link_integ_id: 4,
                }),
            ],
            issuer_did: Some("did:cf:alice".to_string()),
            writer_plan_hash: None,
        };

        let encoded = encode_binary_tuple(&tuple).expect("encode");
        let slot1 = read_binary_tuple_slot(&encoded, 1).expect("read slot 1");
        assert_eq!(slot1.meta.last_slot_write_seq, 0x0002_0000_0010);
        assert_eq!(slot1.meta.expiry_epoch_sec, Some(1_700_000_000));
        match slot1.value {
            ScalarValue::F64(v) => assert_eq!(v.to_bits(), CANONICAL_NAN_BITS),
            other => panic!("unexpected value: {other:?}"),
        }

        let decoded = decode_binary_tuple(&encoded).expect("decode");
        assert_eq!(decoded.primary_key, "pk-42");
        assert_eq!(decoded.issuer_did.as_deref(), Some("did:cf:alice"));
        assert_eq!(decoded.slots.len(), 3);
        assert_eq!(decoded.values[2], tuple.values[2]);
    }

    #[test]
    fn ssa_function_round_trips_all_extended_opcodes() {
        let func = TypedSsaFunction {
            name: "extended_ops".to_string(),
            role: FunctionRole::Handler,
            param_types: vec![SsaValueType::Utf8],
            return_type: SsaValueType::Tuple,
            register_count: 20,
            max_fuel: 200,
            declared_read_relations: vec![1],
            declared_write_relations: vec![2],
            instructions: vec![
                SsaInstruction::ArgIsNull {
                    dst: 0,
                    arg_index: 0,
                },
                SsaInstruction::AssertTrue {
                    cond_reg: 0,
                    error_code: "ERR_CODE".to_string(),
                    message: "bad arg".to_string(),
                },
                SsaInstruction::ConstUtf8 {
                    dst: 1,
                    value: "  Hello,World  ".to_string(),
                },
                SsaInstruction::StrTrim { dst: 2, src: 1 },
                SsaInstruction::StrToLower { dst: 3, src: 2 },
                SsaInstruction::StrSplitCount {
                    dst: 4,
                    src: 3,
                    sep: ",".to_string(),
                },
                SsaInstruction::I64ToUtf8 { dst: 5, src: 4 },
                SsaInstruction::Utf8ToI64 { dst: 6, src: 5 },
                SsaInstruction::StrSplitAt {
                    dst: 7,
                    src: 3,
                    sep: ",".to_string(),
                    index_reg: 6,
                },
                SsaInstruction::RegexExtractAll {
                    dst: 8,
                    src: 3,
                    pattern: "[a-z]+".to_string(),
                },
                SsaInstruction::IsSingleEmoji { dst: 9, src: 3 },
                SsaInstruction::TupleExists {
                    dst: 10,
                    relation_id: 1,
                    key_reg: 3,
                },
                SsaInstruction::MintCap {
                    dst: 11,
                    target_space_reg: 3,
                    domain_tag: "msg".to_string(),
                    right: CapRight::Write,
                },
                SsaInstruction::CapHandleId { dst: 12, src: 11 },
                SsaInstruction::CapTargetSpace { dst: 13, src: 11 },
                SsaInstruction::MakeTuple {
                    dst: 14,
                    relation_id: 2,
                    key_reg: 12,
                    slot_values: vec![
                        SlotWrite { slot_id: 0, reg: 12 },
                        SlotWrite { slot_id: 1, reg: 13 },
                    ],
                },
                SsaInstruction::TupleSlotIsNull {
                    dst: 15,
                    tuple_reg: 14,
                    slot_id: 0,
                },
                SsaInstruction::Ret { src: 14 },
            ],
        };
        let mut w = ByteWriter::new();
        encode_ssa_function(&mut w, &func);
        let bytes = w.into_vec();
        let mut r = ByteReader::new(&bytes);
        let decoded = decode_ssa_function(&mut r).expect("decode ssa");
        assert_eq!(decoded, func);
        assert!(r.is_eof());
    }
}
