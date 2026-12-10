#![forbid(unsafe_code)]

//! Core binary tuple format (`CFT1` with 16-byte-per-slot directory),
//! `TypedSsaFunction` IR types, and zero-dependency binary wire codecs.

pub const TUPLE_MAGIC: &[u8; 4] = b"CFT1";
pub const TUPLE_HEADER_BYTES: usize = 64;
pub const TUPLE_SLOT_ENTRY_BYTES: usize = 16;
pub const MAX_TUPLE_SEQ: u64 = 1u64 << 48;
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

/// Builds an owned `String` from a `char` slice without duplicating UTF-8 encoding loops.
#[inline(never)]
pub fn chars_to_string(chars: &[char]) -> String {
    let mut out = String::new();
    for &c in chars {
        out.push(c);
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
            (Self::Utf8 { .. } | Self::CrdtText(_), SsaValueType::Utf8) => true,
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
            _ => Err(CodecError("invalid SSA value type tag")),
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
            _ => Err(CodecError("invalid function role tag")),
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
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SsaOp {
    ConstNull = 0,
    ConstBool = 1,
    ConstI64 = 2,
    ConstF64 = 3,
    ConstUtf8 = 4,
    LoadArg = 5,
    AddI64 = 6,
    SubI64 = 7,
    MulI64 = 8,
    DivI64 = 9,
    AddF64 = 10,
    SubF64 = 11,
    MulF64 = 12,
    DivF64 = 13,
    Eq = 14,
    LtI64 = 15,
    LeI64 = 16,
    AndBool = 17,
    OrBool = 18,
    NotBool = 19,
    StrConcat = 20,
    StrLenUtf16 = 21,
    StrSliceUtf16 = 22,
    RegexExtract = 23,
    CapEq = 24,
    CapNarrow = 25,
    SeededRandU64 = 26,
    TupleGet = 27,
    ReadTuple = 28,
    WriteTuple = 29,
    DeleteTuple = 30,
    StageOutbox = 31,
    PcPush = 32,
    PcPop = 33,
    Select = 34,
    BranchIfNot = 35,
    Ret = 36,
    TupleExists = 37,
    TupleSlotIsNull = 38,
    ArgIsNull = 39,
    AssertTrue = 40,
    StrTrim = 41,
    StrToLower = 42,
    I64ToUtf8 = 43,
    Utf8ToI64 = 44,
    RegexExtractAll = 45,
    StrSplitCount = 46,
    StrSplitAt = 47,
    MintCap = 49,
    CapHandleId = 50,
    CapTargetSpace = 51,
    MakeTuple = 52,
    RemI64 = 53,
    LtF64 = 54,
    LeF64 = 55,
    I64ToF64 = 56,
    F64ToI64 = 57,
    RegexMatch = 58,
    StrGraphemeCount = 59,
    StrGraphemeAt = 60,
    StrCodepointSlice = 61,
    StrIndexOf = 62,
    StrReplaceAll = 63,
    RelationKeys = 64,
    TupleAuthorDid = 65,
    CallerHasClearance = 66,
}

impl SsaOp {
    #[inline(never)]
    pub fn from_u8(v: u8) -> Result<Self, CodecError> {
        const TABLE: [Option<SsaOp>; 67] = [
            Some(SsaOp::ConstNull),
            Some(SsaOp::ConstBool),
            Some(SsaOp::ConstI64),
            Some(SsaOp::ConstF64),
            Some(SsaOp::ConstUtf8),
            Some(SsaOp::LoadArg),
            Some(SsaOp::AddI64),
            Some(SsaOp::SubI64),
            Some(SsaOp::MulI64),
            Some(SsaOp::DivI64),
            Some(SsaOp::AddF64),
            Some(SsaOp::SubF64),
            Some(SsaOp::MulF64),
            Some(SsaOp::DivF64),
            Some(SsaOp::Eq),
            Some(SsaOp::LtI64),
            Some(SsaOp::LeI64),
            Some(SsaOp::AndBool),
            Some(SsaOp::OrBool),
            Some(SsaOp::NotBool),
            Some(SsaOp::StrConcat),
            Some(SsaOp::StrLenUtf16),
            Some(SsaOp::StrSliceUtf16),
            Some(SsaOp::RegexExtract),
            Some(SsaOp::CapEq),
            Some(SsaOp::CapNarrow),
            Some(SsaOp::SeededRandU64),
            Some(SsaOp::TupleGet),
            Some(SsaOp::ReadTuple),
            Some(SsaOp::WriteTuple),
            Some(SsaOp::DeleteTuple),
            Some(SsaOp::StageOutbox),
            Some(SsaOp::PcPush),
            Some(SsaOp::PcPop),
            Some(SsaOp::Select),
            Some(SsaOp::BranchIfNot),
            Some(SsaOp::Ret),
            Some(SsaOp::TupleExists),
            Some(SsaOp::TupleSlotIsNull),
            Some(SsaOp::ArgIsNull),
            Some(SsaOp::AssertTrue),
            Some(SsaOp::StrTrim),
            Some(SsaOp::StrToLower),
            Some(SsaOp::I64ToUtf8),
            Some(SsaOp::Utf8ToI64),
            Some(SsaOp::RegexExtractAll),
            Some(SsaOp::StrSplitCount),
            Some(SsaOp::StrSplitAt),
            None, // 48 retired
            Some(SsaOp::MintCap),
            Some(SsaOp::CapHandleId),
            Some(SsaOp::CapTargetSpace),
            Some(SsaOp::MakeTuple),
            Some(SsaOp::RemI64),
            Some(SsaOp::LtF64),
            Some(SsaOp::LeF64),
            Some(SsaOp::I64ToF64),
            Some(SsaOp::F64ToI64),
            Some(SsaOp::RegexMatch),
            Some(SsaOp::StrGraphemeCount),
            Some(SsaOp::StrGraphemeAt),
            Some(SsaOp::StrCodepointSlice),
            Some(SsaOp::StrIndexOf),
            Some(SsaOp::StrReplaceAll),
            Some(SsaOp::RelationKeys),
            Some(SsaOp::TupleAuthorDid),
            Some(SsaOp::CallerHasClearance),
        ];
        TABLE
            .get(v as usize)
            .and_then(|o| *o)
            .ok_or(CodecError("invalid SSA opcode"))
    }
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq)]
pub enum InstExtra {
    None,
    I64(i64),
    F64(f64),
    Str(String),
    StrPair(String, String),
    Slots(Vec<SlotWrite>),
}

impl InstExtra {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Str(s) => s.as_str(),
            _ => "",
        }
    }

    pub fn as_str_pair(&self) -> (&str, &str) {
        match self {
            Self::StrPair(a, b) => (a.as_str(), b.as_str()),
            _ => ("", ""),
        }
    }

    pub fn as_slots(&self) -> &[SlotWrite] {
        match self {
            Self::Slots(s) => s.as_slice(),
            _ => &[],
        }
    }

    pub fn as_i64(&self) -> i64 {
        match self {
            Self::I64(v) => *v,
            _ => 0,
        }
    }

    pub fn as_f64(&self) -> f64 {
        match self {
            Self::F64(v) => *v,
            _ => 0.0,
        }
    }
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq)]
pub struct SsaInstruction {
    pub op: SsaOp,
    pub a: u32,
    pub b: u32,
    pub c: u32,
    pub d: u32,
    pub ty: SsaValueType,
    pub right: CapRight,
    pub extra: InstExtra,
}

impl SsaInstruction {
    pub const fn empty(op: SsaOp) -> Self {
        Self {
            op,
            a: 0,
            b: 0,
            c: 0,
            d: 0,
            ty: SsaValueType::Null,
            right: CapRight::Compare,
            extra: InstExtra::None,
        }
    }

    pub fn op1(op: SsaOp, a: u32) -> Self {
        Self {
            a,
            ..Self::empty(op)
        }
    }

    pub fn op2(op: SsaOp, a: u32, b: u32) -> Self {
        Self {
            a,
            b,
            ..Self::empty(op)
        }
    }

    pub fn op3(op: SsaOp, a: u32, b: u32, c: u32) -> Self {
        Self {
            a,
            b,
            c,
            ..Self::empty(op)
        }
    }

    pub fn op4(op: SsaOp, a: u32, b: u32, c: u32, d: u32) -> Self {
        Self {
            a,
            b,
            c,
            d,
            ..Self::empty(op)
        }
    }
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
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CodecError(pub &'static str);

impl CodecError {
    pub const fn message(self) -> &'static str {
        self.0
    }
}

pub struct ByteWriter {
    buf: Vec<u8>,
}

impl ByteWriter {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
        }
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

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn at(bytes: &'a [u8], pos: usize) -> Result<Self, CodecError> {
        if pos > bytes.len() {
            return Err(CodecError("reader offset out of bounds"));
        }
        Ok(Self { bytes, pos })
    }

    #[inline(never)]
    pub fn read_u8(&mut self) -> Result<u8, CodecError> {
        let b = self
            .bytes
            .get(self.pos)
            .copied()
            .ok_or(CodecError("unexpected EOF"))?;
        self.pos += 1;
        Ok(b)
    }

    #[inline(never)]
    pub fn read_u16(&mut self) -> Result<u16, CodecError> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 2)
            .ok_or(CodecError("unexpected EOF"))?;
        self.pos += 2;
        Ok(u16::from_le_bytes([slice[0], slice[1]]))
    }

    #[inline(never)]
    pub fn read_u32(&mut self) -> Result<u32, CodecError> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or(CodecError("unexpected EOF"))?;
        self.pos += 4;
        Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    #[inline(never)]
    pub fn read_u64(&mut self) -> Result<u64, CodecError> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 8)
            .ok_or(CodecError("unexpected EOF"))?;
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
            .ok_or(CodecError("unexpected EOF"))?;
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
            .ok_or(CodecError("unexpected EOF"))?;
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
#[cold]
#[inline(never)]
pub fn encode_binary_tuple(tuple: &StoredTuple) -> Result<Vec<u8>, CodecError> {
    if tuple.slots.len() != tuple.values.len() {
        return Err(CodecError("tuple slots and values length mismatch"));
    }
    if tuple.slots.len() > u16::MAX as usize {
        return Err(CodecError("tuple slot count exceeds u16 max"));
    }
    if tuple.created_seq >= MAX_TUPLE_SEQ || tuple.updated_seq >= MAX_TUPLE_SEQ {
        return Err(CodecError("tuple sequence exceeds 48-bit bound"));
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
        if meta.slot_id as usize != idx {
            return Err(CodecError("tuple slot_id does not match directory index"));
        }
        if meta.last_slot_write_seq >= MAX_TUPLE_SEQ {
            return Err(CodecError("slot write sequence exceeds 48-bit bound"));
        }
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
                return Err(CodecError("tuple arena exceeds 24-bit offset"));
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
        let tag_flags_and_offset = ((tag as u32) << 28)
            | ((flags as u32) << 24)
            | (payload_offset_or_inline & 0x00FF_FFFF);
        w.patch_u32(entry_pos, meta.conf_id);
        w.patch_u32(entry_pos + 4, meta.integ_id);
        w.patch_u32(
            entry_pos + 8,
            (meta.last_slot_write_seq & 0xFFFF_FFFF) as u32,
        );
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
    if bytes.len() < TUPLE_HEADER_BYTES || &bytes[0..4] != TUPLE_MAGIC {
        return Err(CodecError("invalid CFT1 tuple header"));
    }
    let slot_count = u16::from_le_bytes([bytes[12], bytes[13]]);
    if slot_id >= slot_count {
        return Err(CodecError("tuple slot_id out of bounds"));
    }
    let dir_off = TUPLE_HEADER_BYTES + (slot_id as usize) * TUPLE_SLOT_ENTRY_BYTES;
    if dir_off + TUPLE_SLOT_ENTRY_BYTES > bytes.len() {
        return Err(CodecError("tuple slot directory truncated"));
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
    let needs_arena = has_seq_hi16 || has_expiry || (tag != TAG_NULL && tag != TAG_BOOL);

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
        TAG_BOOL => ScalarValue::Bool(
            (flags & FLAG_BOOL_TRUE) != 0 || (!needs_arena && offset_or_inline != 0),
        ),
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
        _ => return Err(CodecError("invalid tuple scalar tag")),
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
#[cold]
#[inline(never)]
pub fn decode_binary_tuple(bytes: &[u8]) -> Result<StoredTuple, CodecError> {
    if bytes.len() < TUPLE_HEADER_BYTES || &bytes[0..4] != TUPLE_MAGIC {
        return Err(CodecError("invalid CFT1 tuple header"));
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
        w.write_u8(inst.op as u8);
        match inst.op {
            SsaOp::PcPop => {}
            SsaOp::ConstNull | SsaOp::PcPush | SsaOp::Ret => {
                w.write_u32(inst.a);
            }
            SsaOp::ConstBool => {
                w.write_u32(inst.a);
                w.write_u8(if inst.b != 0 { 1 } else { 0 });
            }
            SsaOp::ConstI64 => {
                w.write_u32(inst.a);
                w.write_i64(inst.extra.as_i64());
            }
            SsaOp::ConstF64 => {
                w.write_u32(inst.a);
                w.write_f64(inst.extra.as_f64());
            }
            SsaOp::ConstUtf8 | SsaOp::SeededRandU64 => {
                w.write_u32(inst.a);
                w.write_str(inst.extra.as_str());
            }
            SsaOp::LoadArg => {
                w.write_u32(inst.a);
                w.write_u32(inst.b);
                w.write_u8(inst.ty as u8);
            }
            SsaOp::NotBool
            | SsaOp::StrLenUtf16
            | SsaOp::BranchIfNot
            | SsaOp::ArgIsNull
            | SsaOp::StrTrim
            | SsaOp::StrToLower
            | SsaOp::I64ToUtf8
            | SsaOp::Utf8ToI64
            | SsaOp::CapHandleId
            | SsaOp::CapTargetSpace
            | SsaOp::I64ToF64
            | SsaOp::F64ToI64
            | SsaOp::StrGraphemeCount
            | SsaOp::CallerHasClearance => {
                w.write_u32(inst.a);
                w.write_u32(inst.b);
            }
            SsaOp::AddI64
            | SsaOp::SubI64
            | SsaOp::MulI64
            | SsaOp::DivI64
            | SsaOp::RemI64
            | SsaOp::AddF64
            | SsaOp::SubF64
            | SsaOp::MulF64
            | SsaOp::DivF64
            | SsaOp::Eq
            | SsaOp::LtI64
            | SsaOp::LeI64
            | SsaOp::LtF64
            | SsaOp::LeF64
            | SsaOp::AndBool
            | SsaOp::OrBool
            | SsaOp::StrConcat
            | SsaOp::CapEq
            | SsaOp::ReadTuple
            | SsaOp::DeleteTuple
            | SsaOp::TupleExists
            | SsaOp::StrGraphemeAt
            | SsaOp::StrIndexOf
            | SsaOp::TupleAuthorDid => {
                w.write_u32(inst.a);
                w.write_u32(inst.b);
                w.write_u32(inst.c);
            }
            SsaOp::StrSliceUtf16
            | SsaOp::Select
            | SsaOp::StrCodepointSlice
            | SsaOp::StrReplaceAll
            | SsaOp::RelationKeys => {
                w.write_u32(inst.a);
                w.write_u32(inst.b);
                w.write_u32(inst.c);
                w.write_u32(inst.d);
            }
            SsaOp::RegexExtract
            | SsaOp::RegexExtractAll
            | SsaOp::StrSplitCount
            | SsaOp::RegexMatch => {
                w.write_u32(inst.a);
                w.write_u32(inst.b);
                w.write_str(inst.extra.as_str());
            }
            SsaOp::StrSplitAt => {
                w.write_u32(inst.a);
                w.write_u32(inst.b);
                w.write_str(inst.extra.as_str());
                w.write_u32(inst.c);
            }
            SsaOp::CapNarrow => {
                w.write_u32(inst.a);
                w.write_u32(inst.b);
                w.write_u8(inst.right as u8);
            }
            SsaOp::TupleGet => {
                w.write_u32(inst.a);
                w.write_u32(inst.b);
                w.write_u16(inst.c as u16);
                w.write_u8(inst.ty as u8);
            }
            SsaOp::TupleSlotIsNull => {
                w.write_u32(inst.a);
                w.write_u32(inst.b);
                w.write_u16(inst.c as u16);
            }
            SsaOp::WriteTuple => {
                w.write_u32(inst.a);
                w.write_u32(inst.b);
                write_slot_writes(w, inst.extra.as_slots());
                w.write_u32(inst.c);
            }
            SsaOp::StageOutbox => {
                w.write_str(inst.extra.as_str());
                w.write_u32(inst.a);
                w.write_u32(inst.b);
                w.write_u32(inst.c);
                w.write_u32(inst.d);
            }
            SsaOp::AssertTrue => {
                let (code, msg) = inst.extra.as_str_pair();
                w.write_u32(inst.a);
                w.write_str(code);
                w.write_str(msg);
            }
            SsaOp::MintCap => {
                w.write_u32(inst.a);
                w.write_u32(inst.b);
                w.write_str(inst.extra.as_str());
                w.write_u8(inst.right as u8);
            }
            SsaOp::MakeTuple => {
                w.write_u32(inst.a);
                w.write_u32(inst.b);
                w.write_u32(inst.c);
                write_slot_writes(w, inst.extra.as_slots());
            }
        }
    }
}

#[cold]
#[inline(never)]
pub fn read_u32_vec(r: &mut ByteReader<'_>) -> Result<Vec<u32>, CodecError> {
    let count = r.read_u32()? as usize;
    let mut out = Vec::new();
    for _ in 0..count {
        out.push(r.read_u32()?);
    }
    Ok(out)
}

#[cold]
#[inline(never)]
pub fn read_str_vec(r: &mut ByteReader<'_>) -> Result<Vec<String>, CodecError> {
    let count = r.read_u32()? as usize;
    let mut out = Vec::new();
    for _ in 0..count {
        out.push(r.read_str()?);
    }
    Ok(out)
}

#[inline(never)]
fn push_inst(instructions: &mut Vec<SsaInstruction>, inst: SsaInstruction) {
    instructions.push(inst);
}

#[cold]
#[inline(never)]
fn decode_one_instruction(r: &mut ByteReader<'_>) -> Result<SsaInstruction, CodecError> {
    let op = SsaOp::from_u8(r.read_u8()?)?;
    let mut a = 0u32;
    let mut b = 0u32;
    let mut c = 0u32;
    let mut d = 0u32;
    let mut ty = SsaValueType::Null;
    let mut right = CapRight::Compare;
    let extra = match op {
        SsaOp::PcPop => InstExtra::None,
        SsaOp::ConstNull | SsaOp::PcPush | SsaOp::Ret => {
            a = r.read_u32()?;
            InstExtra::None
        }
        SsaOp::ConstBool => {
            a = r.read_u32()?;
            b = u32::from(r.read_u8()? != 0);
            InstExtra::None
        }
        SsaOp::ConstI64 => {
            a = r.read_u32()?;
            InstExtra::I64(r.read_i64()?)
        }
        SsaOp::ConstF64 => {
            a = r.read_u32()?;
            InstExtra::F64(r.read_f64()?)
        }
        SsaOp::ConstUtf8 | SsaOp::SeededRandU64 => {
            a = r.read_u32()?;
            InstExtra::Str(r.read_str()?)
        }
        SsaOp::LoadArg => {
            (a, b) = read_2u32(r)?;
            ty = SsaValueType::from_u8(r.read_u8()?)?;
            InstExtra::None
        }
        SsaOp::NotBool
        | SsaOp::StrLenUtf16
        | SsaOp::BranchIfNot
        | SsaOp::ArgIsNull
        | SsaOp::StrTrim
        | SsaOp::StrToLower
        | SsaOp::I64ToUtf8
        | SsaOp::Utf8ToI64
        | SsaOp::CapHandleId
        | SsaOp::CapTargetSpace
        | SsaOp::I64ToF64
        | SsaOp::F64ToI64
        | SsaOp::StrGraphemeCount
        | SsaOp::CallerHasClearance => {
            (a, b) = read_2u32(r)?;
            InstExtra::None
        }
        SsaOp::AddI64
        | SsaOp::SubI64
        | SsaOp::MulI64
        | SsaOp::DivI64
        | SsaOp::RemI64
        | SsaOp::AddF64
        | SsaOp::SubF64
        | SsaOp::MulF64
        | SsaOp::DivF64
        | SsaOp::Eq
        | SsaOp::LtI64
        | SsaOp::LeI64
        | SsaOp::LtF64
        | SsaOp::LeF64
        | SsaOp::AndBool
        | SsaOp::OrBool
        | SsaOp::StrConcat
        | SsaOp::CapEq
        | SsaOp::ReadTuple
        | SsaOp::DeleteTuple
        | SsaOp::TupleExists
        | SsaOp::StrGraphemeAt
        | SsaOp::StrIndexOf
        | SsaOp::TupleAuthorDid => {
            (a, b, c) = read_3u32(r)?;
            InstExtra::None
        }
        SsaOp::StrSliceUtf16
        | SsaOp::Select
        | SsaOp::StrCodepointSlice
        | SsaOp::StrReplaceAll
        | SsaOp::RelationKeys => {
            (a, b) = read_2u32(r)?;
            (c, d) = read_2u32(r)?;
            InstExtra::None
        }
        SsaOp::RegexExtract | SsaOp::RegexExtractAll | SsaOp::StrSplitCount | SsaOp::RegexMatch => {
            (a, b) = read_2u32(r)?;
            InstExtra::Str(r.read_str()?)
        }
        SsaOp::StrSplitAt => {
            (a, b) = read_2u32(r)?;
            let sep = r.read_str()?;
            c = r.read_u32()?;
            InstExtra::Str(sep)
        }
        SsaOp::CapNarrow => {
            (a, b) = read_2u32(r)?;
            right = CapRight::from_u8(r.read_u8()?)?;
            InstExtra::None
        }
        SsaOp::TupleGet => {
            (a, b) = read_2u32(r)?;
            c = r.read_u16()? as u32;
            ty = SsaValueType::from_u8(r.read_u8()?)?;
            InstExtra::None
        }
        SsaOp::TupleSlotIsNull => {
            (a, b) = read_2u32(r)?;
            c = r.read_u16()? as u32;
            InstExtra::None
        }
        SsaOp::WriteTuple => {
            (a, b) = read_2u32(r)?;
            let slots = read_slot_writes(r)?;
            c = r.read_u32()?;
            InstExtra::Slots(slots)
        }
        SsaOp::StageOutbox => {
            let sink = r.read_str()?;
            (a, b, c) = read_3u32(r)?;
            d = r.read_u32()?;
            InstExtra::Str(sink)
        }
        SsaOp::AssertTrue => {
            a = r.read_u32()?;
            let code = r.read_str()?;
            let msg = r.read_str()?;
            InstExtra::StrPair(code, msg)
        }
        SsaOp::MintCap => {
            (a, b) = read_2u32(r)?;
            let tag = r.read_str()?;
            right = CapRight::from_u8(r.read_u8()?)?;
            InstExtra::Str(tag)
        }
        SsaOp::MakeTuple => {
            (a, b, c) = read_3u32(r)?;
            InstExtra::Slots(read_slot_writes(r)?)
        }
    };
    Ok(SsaInstruction {
        op,
        a,
        b,
        c,
        d,
        ty,
        right,
        extra,
    })
}

/// Decodes a `TypedSsaFunction` from the binary wire frame.
#[cold]
#[inline(never)]
pub fn decode_ssa_function(r: &mut ByteReader<'_>) -> Result<TypedSsaFunction, CodecError> {
    let mut out = TypedSsaFunction {
        name: String::new(),
        role: FunctionRole::Kernel,
        param_types: Vec::new(),
        return_type: SsaValueType::Null,
        register_count: 0,
        max_fuel: 0,
        declared_read_relations: Vec::new(),
        declared_write_relations: Vec::new(),
        instructions: Vec::new(),
    };
    out.name = r.read_str()?;
    out.role = FunctionRole::from_u8(r.read_u8()?)?;
    let param_count = r.read_u32()? as usize;
    for _ in 0..param_count {
        out.param_types.push(SsaValueType::from_u8(r.read_u8()?)?);
    }
    out.return_type = SsaValueType::from_u8(r.read_u8()?)?;
    out.register_count = r.read_u32()?;
    out.max_fuel = r.read_u32()?;
    out.declared_read_relations = read_u32_vec(r)?;
    out.declared_write_relations = read_u32_vec(r)?;

    let inst_count = r.read_u32()? as usize;
    for _ in 0..inst_count {
        push_inst(&mut out.instructions, decode_one_instruction(r)?);
    }

    Ok(out)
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
        _ => Err(CodecError("invalid wire scalar tag")),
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

        assert!(ScalarValue::CrdtText("collab".to_string()).matches_ssa_type(SsaValueType::Utf8));
        assert!(!ScalarValue::CrdtText("collab".to_string()).matches_ssa_type(SsaValueType::I64));

        let mut bad_created = tuple.clone();
        bad_created.created_seq = MAX_TUPLE_SEQ;
        assert_eq!(
            encode_binary_tuple(&bad_created),
            Err(CodecError("tuple sequence exceeds 48-bit bound"))
        );

        let mut bad_slot_seq = tuple.clone();
        bad_slot_seq.slots[0].last_slot_write_seq = MAX_TUPLE_SEQ;
        assert_eq!(
            encode_binary_tuple(&bad_slot_seq),
            Err(CodecError("slot write sequence exceeds 48-bit bound"))
        );

        let mut max_valid_seq = tuple.clone();
        max_valid_seq.created_seq = MAX_TUPLE_SEQ - 1;
        max_valid_seq.updated_seq = MAX_TUPLE_SEQ - 1;
        max_valid_seq.slots[0].last_slot_write_seq = MAX_TUPLE_SEQ - 1;
        let max_encoded = encode_binary_tuple(&max_valid_seq).expect("encode max u48 seq");
        assert_eq!(
            read_binary_tuple_slot(&max_encoded, 0)
                .expect("read max u48 slot")
                .meta
                .last_slot_write_seq,
            MAX_TUPLE_SEQ - 1
        );

        let mut bad_slot_idx = tuple;
        bad_slot_idx.slots[1].slot_id = 5;
        assert_eq!(
            encode_binary_tuple(&bad_slot_idx),
            Err(CodecError("tuple slot_id does not match directory index"))
        );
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
                SsaInstruction::op2(SsaOp::ArgIsNull, 0, 0),
                SsaInstruction {
                    extra: InstExtra::StrPair("ERR_CODE".to_string(), "bad arg".to_string()),
                    ..SsaInstruction::op1(SsaOp::AssertTrue, 0)
                },
                SsaInstruction {
                    extra: InstExtra::Str("  Hello,World  ".to_string()),
                    ..SsaInstruction::op1(SsaOp::ConstUtf8, 1)
                },
                SsaInstruction::op2(SsaOp::StrTrim, 2, 1),
                SsaInstruction::op2(SsaOp::StrToLower, 3, 2),
                SsaInstruction {
                    extra: InstExtra::Str(",".to_string()),
                    ..SsaInstruction::op2(SsaOp::StrSplitCount, 4, 3)
                },
                SsaInstruction::op2(SsaOp::I64ToUtf8, 5, 4),
                SsaInstruction::op2(SsaOp::Utf8ToI64, 6, 5),
                SsaInstruction {
                    extra: InstExtra::Str(",".to_string()),
                    ..SsaInstruction::op3(SsaOp::StrSplitAt, 7, 3, 6)
                },
                SsaInstruction {
                    extra: InstExtra::Str("[a-z]+".to_string()),
                    ..SsaInstruction::op2(SsaOp::RegexExtractAll, 8, 3)
                },
                SsaInstruction {
                    extra: InstExtra::Str(r"\p{Extended_Pictographic}".to_string()),
                    ..SsaInstruction::op2(SsaOp::RegexMatch, 9, 3)
                },
                SsaInstruction::op3(SsaOp::TupleExists, 10, 1, 3),
                SsaInstruction {
                    right: CapRight::Write,
                    extra: InstExtra::Str("msg".to_string()),
                    ..SsaInstruction::op2(SsaOp::MintCap, 11, 3)
                },
                SsaInstruction::op2(SsaOp::CapHandleId, 12, 11),
                SsaInstruction::op2(SsaOp::CapTargetSpace, 13, 11),
                SsaInstruction::op3(SsaOp::RemI64, 16, 6, 4),
                SsaInstruction::op2(SsaOp::I64ToF64, 17, 16),
                SsaInstruction::op3(SsaOp::LtF64, 18, 17, 17),
                SsaInstruction::op3(SsaOp::LeF64, 18, 17, 17),
                SsaInstruction::op2(SsaOp::F64ToI64, 16, 17),
                SsaInstruction::op2(SsaOp::StrGraphemeCount, 16, 3),
                SsaInstruction::op3(SsaOp::StrGraphemeAt, 7, 3, 6),
                SsaInstruction::op4(SsaOp::StrCodepointSlice, 7, 3, 4, 6),
                SsaInstruction::op3(SsaOp::StrIndexOf, 16, 3, 7),
                SsaInstruction::op4(SsaOp::StrReplaceAll, 7, 3, 5, 7),
                SsaInstruction::op4(SsaOp::RelationKeys, 7, 1, 3, 50),
                SsaInstruction::op3(SsaOp::TupleAuthorDid, 7, 1, 3),
                SsaInstruction::op2(SsaOp::CallerHasClearance, 19, 2),
                SsaInstruction {
                    extra: InstExtra::Slots(vec![
                        SlotWrite {
                            slot_id: 0,
                            reg: 12,
                        },
                        SlotWrite {
                            slot_id: 1,
                            reg: 13,
                        },
                    ]),
                    ..SsaInstruction::op3(SsaOp::MakeTuple, 14, 2, 12)
                },
                SsaInstruction::op3(SsaOp::TupleSlotIsNull, 15, 14, 0),
                SsaInstruction::op1(SsaOp::Ret, 14),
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
