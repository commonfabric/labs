#![forbid(unsafe_code)]

//! Linear-time static `PlanVerifier` for `TypedSsaFunction` programs and
//! Thompson NFA regex compiler (`O(|pattern|)` states, zero backtracking).

use crate::core_types::{
    CapRight, FunctionRole, SsaInstruction, SsaOp, SsaValueType, TypedSsaFunction, chars_to_string,
    collect_chars,
};

pub const MAX_ALLOWED_FUEL: u32 = 50_000;

#[cfg_attr(test, derive(Debug))]
#[derive(Clone, PartialEq, Eq)]
pub struct VerifyError {
    pub code: &'static str,
    pub message: &'static str,
}

impl VerifyError {
    const fn new(code: &'static str, message: &'static str) -> Self {
        Self { code, message }
    }
}

const UNSET_TYPE: u8 = 0xFF;

#[inline(never)]
fn require_assigned_reg(
    reg_types: &[u8],
    assigned: &[u8],
    reg: u32,
    expected: Option<SsaValueType>,
) -> Result<SsaValueType, VerifyError> {
    let idx = reg as usize;
    if assigned[idx] == 0 {
        return Err(VerifyError::new(
            "UninitializedRegister",
            "register read before assignment",
        ));
    }
    let raw = reg_types[idx];
    if raw == UNSET_TYPE {
        return Err(VerifyError::new(
            "UninitializedRegister",
            "register has no static type",
        ));
    }
    let actual = SsaValueType::from_u8(raw)
        .map_err(|_| VerifyError::new("TypeMismatch", "register type mismatch"))?;
    if let Some(exp) = expected {
        if actual != exp {
            return Err(VerifyError::new("TypeMismatch", "register type mismatch"));
        }
    }
    Ok(actual)
}

#[inline(never)]
fn get_reg_type_opt(reg_types: &[u8], reg: u32) -> Option<SsaValueType> {
    let raw = *reg_types.get(reg as usize)?;
    if raw == UNSET_TYPE {
        None
    } else {
        SsaValueType::from_u8(raw).ok()
    }
}

#[inline(never)]
fn check_reg_bound(reg: u32, reg_count: usize) -> Result<usize, VerifyError> {
    let idx = reg as usize;
    if idx >= reg_count {
        return Err(VerifyError::new(
            "RegisterOutOfBounds",
            "register index >= registerCount",
        ));
    }
    Ok(idx)
}

struct InstSpec {
    dst: Option<(u32, SsaValueType)>,
    srcs: [(u32, Option<SsaValueType>); 3],
    src_len: u8,
}

impl InstSpec {
    fn new(dst: Option<(u32, SsaValueType)>, srcs: &[(u32, Option<SsaValueType>)]) -> Self {
        let mut arr = [(0, None); 3];
        for (i, &s) in srcs.iter().enumerate() {
            arr[i] = s;
        }
        Self {
            dst,
            srcs: arr,
            src_len: srcs.len() as u8,
        }
    }
}

#[cold]
#[inline(never)]
fn inst_spec(inst: &SsaInstruction) -> InstSpec {
    let (a, b, c, d) = (inst.a, inst.b, inst.c, inst.d);
    match inst.op {
        SsaOp::ConstNull => InstSpec::new(Some((a, SsaValueType::Null)), &[]),
        SsaOp::ConstBool | SsaOp::CallerHasClearance | SsaOp::ArgIsNull => {
            InstSpec::new(Some((a, SsaValueType::Bool)), &[])
        }
        SsaOp::ConstI64 | SsaOp::SeededRandU64 => InstSpec::new(Some((a, SsaValueType::I64)), &[]),
        SsaOp::ConstF64 => InstSpec::new(Some((a, SsaValueType::F64)), &[]),
        SsaOp::ConstUtf8 => InstSpec::new(Some((a, SsaValueType::Utf8)), &[]),
        SsaOp::LoadArg => InstSpec::new(Some((a, inst.ty)), &[]),
        SsaOp::AddI64 | SsaOp::SubI64 | SsaOp::MulI64 | SsaOp::DivI64 | SsaOp::RemI64 => {
            InstSpec::new(
                Some((a, SsaValueType::I64)),
                &[(b, Some(SsaValueType::I64)), (c, Some(SsaValueType::I64))],
            )
        }
        SsaOp::AddF64 | SsaOp::SubF64 | SsaOp::MulF64 | SsaOp::DivF64 => InstSpec::new(
            Some((a, SsaValueType::F64)),
            &[(b, Some(SsaValueType::F64)), (c, Some(SsaValueType::F64))],
        ),
        SsaOp::Eq | SsaOp::CapEq => {
            InstSpec::new(Some((a, SsaValueType::Bool)), &[(b, None), (c, None)])
        }
        SsaOp::LtI64 | SsaOp::LeI64 => InstSpec::new(
            Some((a, SsaValueType::Bool)),
            &[(b, Some(SsaValueType::I64)), (c, Some(SsaValueType::I64))],
        ),
        SsaOp::LtF64 | SsaOp::LeF64 => InstSpec::new(
            Some((a, SsaValueType::Bool)),
            &[(b, Some(SsaValueType::F64)), (c, Some(SsaValueType::F64))],
        ),
        SsaOp::AndBool | SsaOp::OrBool => InstSpec::new(
            Some((a, SsaValueType::Bool)),
            &[(b, Some(SsaValueType::Bool)), (c, Some(SsaValueType::Bool))],
        ),
        SsaOp::NotBool => InstSpec::new(
            Some((a, SsaValueType::Bool)),
            &[(b, Some(SsaValueType::Bool))],
        ),
        SsaOp::StrConcat => InstSpec::new(
            Some((a, SsaValueType::Utf8)),
            &[(b, Some(SsaValueType::Utf8)), (c, Some(SsaValueType::Utf8))],
        ),
        SsaOp::StrLenUtf16 | SsaOp::Utf8ToI64 | SsaOp::StrSplitCount | SsaOp::StrGraphemeCount => {
            InstSpec::new(
                Some((a, SsaValueType::I64)),
                &[(b, Some(SsaValueType::Utf8))],
            )
        }
        SsaOp::StrSliceUtf16 | SsaOp::StrCodepointSlice => InstSpec::new(
            Some((a, SsaValueType::Utf8)),
            &[
                (b, Some(SsaValueType::Utf8)),
                (c, Some(SsaValueType::I64)),
                (d, Some(SsaValueType::I64)),
            ],
        ),
        SsaOp::RegexExtract | SsaOp::RegexExtractAll | SsaOp::StrTrim | SsaOp::StrToLower => {
            InstSpec::new(
                Some((a, SsaValueType::Utf8)),
                &[(b, Some(SsaValueType::Utf8))],
            )
        }
        SsaOp::RegexMatch => InstSpec::new(
            Some((a, SsaValueType::Bool)),
            &[(b, Some(SsaValueType::Utf8))],
        ),
        SsaOp::I64ToUtf8 => InstSpec::new(
            Some((a, SsaValueType::Utf8)),
            &[(b, Some(SsaValueType::I64))],
        ),
        SsaOp::I64ToF64 => InstSpec::new(
            Some((a, SsaValueType::F64)),
            &[(b, Some(SsaValueType::I64))],
        ),
        SsaOp::F64ToI64 => InstSpec::new(
            Some((a, SsaValueType::I64)),
            &[(b, Some(SsaValueType::F64))],
        ),
        SsaOp::StrSplitAt | SsaOp::StrGraphemeAt => InstSpec::new(
            Some((a, SsaValueType::Utf8)),
            &[(b, Some(SsaValueType::Utf8)), (c, Some(SsaValueType::I64))],
        ),
        SsaOp::StrIndexOf => InstSpec::new(
            Some((a, SsaValueType::I64)),
            &[(b, Some(SsaValueType::Utf8)), (c, Some(SsaValueType::Utf8))],
        ),
        SsaOp::StrReplaceAll => InstSpec::new(
            Some((a, SsaValueType::Utf8)),
            &[
                (b, Some(SsaValueType::Utf8)),
                (c, Some(SsaValueType::Utf8)),
                (d, Some(SsaValueType::Utf8)),
            ],
        ),
        SsaOp::RelationKeys | SsaOp::TupleAuthorDid => InstSpec::new(
            Some((a, SsaValueType::Utf8)),
            &[(c, Some(SsaValueType::Utf8))],
        ),
        SsaOp::CapNarrow => InstSpec::new(
            Some((a, SsaValueType::from_cap_right(inst.right))),
            &[(b, None)],
        ),
        SsaOp::MintCap => InstSpec::new(
            Some((a, SsaValueType::from_cap_right(inst.right))),
            &[(b, Some(SsaValueType::Utf8))],
        ),
        SsaOp::CapHandleId | SsaOp::CapTargetSpace => {
            InstSpec::new(Some((a, SsaValueType::Utf8)), &[(b, None)])
        }
        SsaOp::TupleGet => InstSpec::new(Some((a, inst.ty)), &[(b, Some(SsaValueType::Tuple))]),
        SsaOp::TupleSlotIsNull => InstSpec::new(
            Some((a, SsaValueType::Bool)),
            &[(b, Some(SsaValueType::Tuple))],
        ),
        SsaOp::ReadTuple | SsaOp::MakeTuple => InstSpec::new(
            Some((a, SsaValueType::Tuple)),
            &[(c, Some(SsaValueType::Utf8))],
        ),
        SsaOp::TupleExists => InstSpec::new(
            Some((a, SsaValueType::Bool)),
            &[(c, Some(SsaValueType::Utf8))],
        ),
        SsaOp::WriteTuple | SsaOp::DeleteTuple => {
            InstSpec::new(None, &[(b, Some(SsaValueType::Utf8))])
        }
        SsaOp::StageOutbox => InstSpec::new(
            None,
            &[
                (a, Some(SsaValueType::Utf8)),
                (b, Some(SsaValueType::Utf8)),
                (c, Some(SsaValueType::Utf8)),
            ],
        ),
        SsaOp::PcPush | SsaOp::BranchIfNot | SsaOp::AssertTrue => {
            InstSpec::new(None, &[(a, Some(SsaValueType::Bool))])
        }
        SsaOp::PcPop => InstSpec::new(None, &[]),
        SsaOp::Select => {
            InstSpec::new(None, &[(b, Some(SsaValueType::Bool)), (c, None), (d, None)])
        }
        SsaOp::Ret => InstSpec::new(None, &[(a, None)]),
    }
}

#[inline(never)]
fn check_mutation_role(
    role: FunctionRole,
    write_rels: &[u32],
    rel_id: Option<u32>,
) -> Result<(), VerifyError> {
    if role == FunctionRole::Kernel {
        return Err(VerifyError::new(
            "KernelMutationForbidden",
            "kernel cannot execute mutation instructions",
        ));
    }
    if let Some(id) = rel_id {
        if !write_rels.contains(&id) {
            return Err(VerifyError::new(
                "UndeclaredRelationWrite",
                "relation not in declaredWriteRelations",
            ));
        }
    }
    Ok(())
}

const REG_CONST_UNSET: u8 = 0;
const REG_CONST_FALSE: u8 = 1;
const REG_CONST_BOOL: u8 = 2;
const REG_DYNAMIC: u8 = 3;

#[inline]
fn record_reg_const_flag(reg_const_flags: &mut [u8], reg_idx: usize, inst: &SsaInstruction) {
    let next = if inst.op == SsaOp::ConstBool {
        let this_flag = if inst.b == 0 {
            REG_CONST_FALSE
        } else {
            REG_CONST_BOOL
        };
        match reg_const_flags[reg_idx] {
            REG_CONST_UNSET => this_flag,
            f if f == this_flag => f,
            REG_CONST_FALSE | REG_CONST_BOOL => REG_CONST_BOOL,
            _ => REG_DYNAMIC,
        }
    } else {
        REG_DYNAMIC
    };
    reg_const_flags[reg_idx] = next;
}

#[derive(Clone, Copy)]
enum PcPopUnwind {
    None,
    ToRet,
    ToJump(usize),
}

#[inline(never)]
fn classify_pc_pop_unwind(
    instructions: &[SsaInstruction],
    pc: usize,
    reg_const_flags: &[u8],
) -> PcPopUnwind {
    let mut idx = pc + 1;
    while let Some(inst) = instructions.get(idx) {
        match inst.op {
            SsaOp::PcPop => idx += 1,
            SsaOp::Ret => return PcPopUnwind::ToRet,
            SsaOp::ConstBool if inst.b == 0 => {
                if let Some(next) = instructions.get(idx + 1) {
                    if next.op == SsaOp::BranchIfNot
                        && next.a == inst.a
                        && reg_const_flags[next.a as usize] == REG_CONST_FALSE
                    {
                        return PcPopUnwind::ToJump(next.b as usize);
                    }
                }
                return PcPopUnwind::None;
            }
            _ => return PcPopUnwind::None,
        }
    }
    PcPopUnwind::None
}

#[cold]
#[inline(never)]
fn verify_pass1(
    func: &TypedSsaFunction,
    reg_types: &mut [u8],
    reg_const_flags: &mut [u8],
) -> Result<(), VerifyError> {
    let reg_count = func.register_count as usize;
    let n = func.instructions.len();
    for (pc, inst) in func.instructions.iter().enumerate() {
        let spec = inst_spec(inst);
        for i in 0..spec.src_len as usize {
            check_reg_bound(spec.srcs[i].0, reg_count)?;
        }
        if let Some((dst, dst_ty)) = spec.dst {
            let d = check_reg_bound(dst, reg_count)?;
            set_reg_type(reg_types, d, dst_ty, pc)?;
            record_reg_const_flag(reg_const_flags, d, inst);
        }
        match inst.op {
            SsaOp::LoadArg => {
                let param_ty = func
                    .param_types
                    .get(inst.b as usize)
                    .copied()
                    .ok_or_else(|| {
                        VerifyError::new("ArgIndexOutOfBounds", "argIndex out of bounds")
                    })?;
                if param_ty != inst.ty {
                    return Err(VerifyError::new(
                        "TypeMismatch",
                        "load_arg expectedType does not match paramTypes",
                    ));
                }
            }
            SsaOp::ArgIsNull => {
                if (inst.b as usize) >= func.param_types.len() {
                    return Err(VerifyError::new(
                        "ArgIndexOutOfBounds",
                        "argIndex out of bounds",
                    ));
                }
            }
            SsaOp::RegexExtract | SsaOp::RegexExtractAll | SsaOp::RegexMatch => {
                compile_regex(inst.extra.as_str())
                    .map_err(|msg| VerifyError::new("InvalidRegex", msg))?;
            }
            SsaOp::StrSplitCount | SsaOp::StrSplitAt => {
                if inst.extra.as_str().is_empty() {
                    return Err(VerifyError::new(
                        "InvalidSeparator",
                        "split separator must not be empty",
                    ));
                }
            }
            SsaOp::CapNarrow => {
                if !matches!(inst.right, CapRight::Compare | CapRight::Read) {
                    return Err(VerifyError::new(
                        "CapabilityWidening",
                        "cap_narrow targetRight must be compare or read",
                    ));
                }
            }
            SsaOp::StageOutbox | SsaOp::MintCap => {
                check_mutation_role(func.role, &func.declared_write_relations, None)?;
            }
            SsaOp::ReadTuple | SsaOp::TupleExists | SsaOp::TupleAuthorDid => {
                if !func.declared_read_relations.contains(&inst.b) {
                    return Err(VerifyError::new(
                        "UndeclaredRelationRead",
                        "relation not in declaredReadRelations",
                    ));
                }
            }
            SsaOp::RelationKeys => {
                if func.role != FunctionRole::Handler {
                    return Err(VerifyError::new(
                        "KernelMutationForbidden",
                        "relation_keys is only allowed in handler functions",
                    ));
                }
                if !func.declared_read_relations.contains(&inst.b) {
                    return Err(VerifyError::new(
                        "UndeclaredRelationRead",
                        "relation not in declaredReadRelations",
                    ));
                }
                if inst.d > 10_000 {
                    return Err(VerifyError::new(
                        "InvalidScanLimit",
                        "relation_keys limit must be <= 10000",
                    ));
                }
            }
            SsaOp::MakeTuple => {
                for sv in inst.extra.as_slots() {
                    check_reg_bound(sv.reg, reg_count)?;
                }
            }
            SsaOp::WriteTuple => {
                check_mutation_role(func.role, &func.declared_write_relations, Some(inst.a))?;
                for sv in inst.extra.as_slots() {
                    check_reg_bound(sv.reg, reg_count)?;
                }
            }
            SsaOp::DeleteTuple => {
                check_mutation_role(func.role, &func.declared_write_relations, Some(inst.a))?;
            }
            SsaOp::Select => {
                let t_ty = get_reg_type_opt(reg_types, inst.c).ok_or_else(|| {
                    VerifyError::new("UninitializedRegister", "select whenTrueReg type unknown")
                })?;
                let f_ty = get_reg_type_opt(reg_types, inst.d).ok_or_else(|| {
                    VerifyError::new("UninitializedRegister", "select whenFalseReg type unknown")
                })?;
                if t_ty != f_ty {
                    return Err(VerifyError::new(
                        "TypeMismatch",
                        "select branch types mismatch",
                    ));
                }
                let d = check_reg_bound(inst.a, reg_count)?;
                set_reg_type(reg_types, d, t_ty, pc)?;
                reg_const_flags[d] = REG_DYNAMIC;
            }
            SsaOp::BranchIfNot => {
                let target = inst.b as usize;
                if target >= n || target == pc {
                    return Err(VerifyError::new(
                        "InvalidBranchTarget",
                        "branch_if_not targetPc out of bounds",
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Validates a `TypedSsaFunction` in linear time for register bounds, static
/// typing, capability unforgeability, monotonic `cap_narrow`, balanced
/// `pc_push`/`pc_pop`, fuel bounds, and role/relation declarations.
#[cold]
#[inline(never)]
pub fn verify_ssa_function(func: &TypedSsaFunction) -> Result<(), VerifyError> {
    if func.register_count == 0 || func.register_count > 65_535 {
        return Err(VerifyError::new(
            "InvalidRegisterCount",
            "registerCount must be in 1..=65535",
        ));
    }
    if func.max_fuel == 0 || func.max_fuel > MAX_ALLOWED_FUEL {
        return Err(VerifyError::new(
            "InvalidMaxFuel",
            "maxFuel must be in 1..=50000",
        ));
    }
    if func.instructions.is_empty() {
        return Err(VerifyError::new(
            "EmptyFunction",
            "TypedSsaFunction must contain at least one instruction",
        ));
    }
    if func.instructions.last().map(|i| i.op) != Some(SsaOp::Ret) {
        return Err(VerifyError::new(
            "MissingTerminalRet",
            "TypedSsaFunction must end with a ret instruction",
        ));
    }

    let n = func.instructions.len();
    let reg_count = func.register_count as usize;
    if n > 8192 || reg_count > 4096 || n.saturating_mul(reg_count) > 2_000_000 {
        return Err(VerifyError::new(
            "FunctionComplexityExceeded",
            "function exceeds verifier instruction or register complexity bounds",
        ));
    }

    let mut reg_types: Vec<u8> = vec![UNSET_TYPE; reg_count];
    let mut reg_const_flags: Vec<u8> = vec![REG_CONST_UNSET; reg_count];
    verify_pass1(func, &mut reg_types, &mut reg_const_flags)?;
    let mut visited_depth: Vec<usize> = vec![usize::MAX; n];
    let mut visited_assigned: Vec<u8> = vec![0; n * reg_count];
    let mut assigned: Vec<u8> = vec![0; reg_count];
    let mut queue: Vec<usize> = Vec::new();

    visited_depth[0] = 0;
    queue.push(0);

    while let Some(pc) = queue.pop() {
        let mut depth = visited_depth[pc];
        let base_off = pc * reg_count;
        assigned.copy_from_slice(&visited_assigned[base_off..base_off + reg_count]);
        let inst = &func.instructions[pc];
        let spec = inst_spec(inst);

        for i in 0..spec.src_len as usize {
            let (reg, expected) = spec.srcs[i];
            require_assigned_reg(&reg_types, &assigned, reg, expected)?;
        }

        let mut next_pcs: [Option<usize>; 2] = [None, None];
        match inst.op {
            SsaOp::Eq => {
                let lt = get_reg_type_opt(&reg_types, inst.b).unwrap_or(SsaValueType::Null);
                let rt = get_reg_type_opt(&reg_types, inst.c).unwrap_or(SsaValueType::Null);
                if lt.is_cap()
                    || rt.is_cap()
                    || lt == SsaValueType::Tuple
                    || rt == SsaValueType::Tuple
                    || lt != rt
                {
                    return Err(VerifyError::new(
                        "TypeMismatch",
                        "eq operand types invalid or mismatched",
                    ));
                }
                next_pcs[0] = Some(pc + 1);
            }
            SsaOp::CapEq => {
                let lt = get_reg_type_opt(&reg_types, inst.b).unwrap_or(SsaValueType::Null);
                let rt = get_reg_type_opt(&reg_types, inst.c).unwrap_or(SsaValueType::Null);
                if !lt.is_cap() || !rt.is_cap() {
                    return Err(VerifyError::new(
                        "TypeMismatch",
                        "cap_eq requires capability operands",
                    ));
                }
                next_pcs[0] = Some(pc + 1);
            }
            SsaOp::CapNarrow => {
                let src_ty = get_reg_type_opt(&reg_types, inst.b).unwrap_or(SsaValueType::Null);
                let src_right = src_ty.as_cap_right().ok_or_else(|| {
                    VerifyError::new(
                        "CapabilityForgery",
                        "cap_narrow src register is not a capability",
                    )
                })?;
                if !src_right.allows_narrow_to(inst.right) {
                    return Err(VerifyError::new(
                        "CapabilityWidening",
                        "cap_narrow cannot widen capability right",
                    ));
                }
                next_pcs[0] = Some(pc + 1);
            }
            SsaOp::CapHandleId | SsaOp::CapTargetSpace => {
                let src_ty = get_reg_type_opt(&reg_types, inst.b).unwrap_or(SsaValueType::Null);
                if !src_ty.is_cap() {
                    return Err(VerifyError::new(
                        "CapabilityForgery",
                        "cap accessor src register is not a capability",
                    ));
                }
                next_pcs[0] = Some(pc + 1);
            }
            SsaOp::WriteTuple | SsaOp::MakeTuple => {
                for sv in inst.extra.as_slots() {
                    let ty = require_assigned_reg(&reg_types, &assigned, sv.reg, None)?;
                    if ty == SsaValueType::Tuple {
                        return Err(VerifyError::new(
                            "TypeMismatch",
                            "tuple slot cannot hold a nested tuple",
                        ));
                    }
                }
                next_pcs[0] = Some(pc + 1);
            }
            SsaOp::PcPush => {
                depth += 1;
                next_pcs[0] = Some(pc + 1);
            }
            SsaOp::PcPop => {
                if depth == 0 {
                    return Err(VerifyError::new(
                        "UnbalancedPcStack",
                        "pc_pop with empty pc stack",
                    ));
                }
                depth -= 1;
                next_pcs[0] = Some(pc + 1);
            }
            SsaOp::Select => {
                let tt = get_reg_type_opt(&reg_types, inst.c).unwrap_or(SsaValueType::Null);
                let ft = get_reg_type_opt(&reg_types, inst.d).unwrap_or(SsaValueType::Null);
                if tt != ft {
                    return Err(VerifyError::new(
                        "TypeMismatch",
                        "select branch types mismatch",
                    ));
                }
                assigned[inst.a as usize] = 1;
                next_pcs[0] = Some(pc + 1);
            }
            SsaOp::BranchIfNot => {
                next_pcs[0] = Some(pc + 1);
                next_pcs[1] = Some(inst.b as usize);
            }
            SsaOp::Ret => {
                if depth != 0 {
                    return Err(VerifyError::new(
                        "UnbalancedPcStack",
                        "ret reached with non-zero pc_push depth",
                    ));
                }
                require_assigned_reg(&reg_types, &assigned, inst.a, Some(func.return_type))?;
            }
            _ => {
                next_pcs[0] = Some(pc + 1);
            }
        }
        if let Some((dst, _)) = spec.dst {
            assigned[dst as usize] = 1;
        }

        for succ in next_pcs.into_iter().flatten() {
            if succ >= n {
                return Err(VerifyError::new(
                    "FallthroughPastEnd",
                    "instruction falls off end without ret",
                ));
            }
            let succ_off = succ * reg_count;
            let prev_depth = visited_depth[succ];
            if prev_depth == usize::MAX {
                visited_depth[succ] = depth;
                visited_assigned[succ_off..succ_off + reg_count].copy_from_slice(&assigned);
                queue.push(succ);
            } else {
                if prev_depth != depth {
                    return Err(VerifyError::new(
                        "UnbalancedPcStack",
                        "conflicting pc_push depths at control-flow join",
                    ));
                }
                let prev_slice = &mut visited_assigned[succ_off..succ_off + reg_count];
                let mut changed = false;
                for r in 0..reg_count {
                    let merged = prev_slice[r] & assigned[r];
                    if prev_slice[r] != merged {
                        prev_slice[r] = merged;
                        changed = true;
                    }
                }
                if changed {
                    queue.push(succ);
                }
            }
        }
    }

    // Verify every reachable forward conditional `branch_if_not` is covered by
    // an active `pc_push` region that remains open until `targetPc` (except on
    // immediate return or outward depth-balanced jump unwinds).
    let mut active_branches: Vec<u64> = Vec::new();
    for (pc, inst) in func.instructions.iter().enumerate() {
        let d = visited_depth[pc];
        if d == usize::MAX {
            continue;
        }
        active_branches.retain(|&packed| ((packed & 0xFFFF) as usize) > pc);
        if inst.op == SsaOp::BranchIfNot {
            let target = inst.b as usize;
            let is_const_bool = matches!(
                reg_const_flags[inst.a as usize],
                REG_CONST_FALSE | REG_CONST_BOOL
            );
            if target > pc && !is_const_bool {
                if d == 0 {
                    return Err(VerifyError::new(
                        "UnprotectedBranch",
                        "forward conditional branch_if_not requires active pc_push",
                    ));
                }
                let packed = ((d as u64) << 32) | ((pc as u64) << 16) | (target as u64);
                active_branches.push(packed);
            }
        } else if inst.op == SsaOp::PcPop {
            let unwind = classify_pc_pop_unwind(&func.instructions, pc, &reg_const_flags);
            for &packed in &active_branches {
                let branch_depth = (packed >> 32) as usize;
                let branch_pc = ((packed >> 16) & 0xFFFF) as usize;
                let target = (packed & 0xFFFF) as usize;
                if d <= branch_depth {
                    let allowed = match unwind {
                        PcPopUnwind::ToRet => true,
                        PcPopUnwind::ToJump(jt) => jt <= branch_pc || jt >= target,
                        PcPopUnwind::None => false,
                    };
                    if !allowed {
                        return Err(VerifyError::new(
                            "UnprotectedBranch",
                            "pc_pop exits pc_push region before branch_if_not targetPc",
                        ));
                    }
                }
            }
        }
    }

    Ok(())
}

#[inline(never)]
fn set_reg_type(
    reg_types: &mut [u8],
    idx: usize,
    ty: SsaValueType,
    _pc: usize,
) -> Result<(), VerifyError> {
    let raw = reg_types[idx];
    if raw == UNSET_TYPE {
        reg_types[idx] = ty as u8;
        Ok(())
    } else if raw == ty as u8 {
        Ok(())
    } else {
        let existing_is_cap = SsaValueType::from_u8(raw).is_ok_and(SsaValueType::is_cap);
        Err(VerifyError::new(
            if ty.is_cap() || existing_is_cap {
                "CapabilityForgery"
            } else {
                "TypeMismatch"
            },
            "register redefined with conflicting type",
        ))
    }
}

//
// Linear-time Thompson NFA regex compiler and leftmost-longest matcher
//

const PROP_EXTENDED_PICTOGRAPHIC: u8 = 1;
const PROP_EMOJI: u8 = 2;

/// Returns `true` when `cp` is in the Unicode `Extended_Pictographic` scalar set.
#[inline(never)]
pub fn is_extended_pictographic(cp: u32) -> bool {
    matches!(
        cp,
        0x00A9
            | 0x00AE
            | 0x203C
            | 0x2049
            | 0x2122
            | 0x2139
            | 0x2194..=0x2199
            | 0x21A9..=0x21AA
            | 0x231A..=0x231B
            | 0x2328
            | 0x23CF
            | 0x23E9..=0x23F3
            | 0x23F8..=0x23FA
            | 0x24C2
            | 0x25AA..=0x25AB
            | 0x25B6
            | 0x25C0
            | 0x25FB..=0x25FE
            | 0x2600..=0x27BF
            | 0x2934..=0x2935
            | 0x2B05..=0x2B07
            | 0x2B1B..=0x2B1C
            | 0x2B50
            | 0x2B55
            | 0x3030
            | 0x303D
            | 0x3297
            | 0x3299
            | 0x1F000..=0x1FAFF
    )
}

/// Returns `true` when `cp` has the Unicode `Emoji` binary property (UTS #51),
/// which includes `#`, `*`, `0`–`9` keycap bases alongside pictographic scalars.
#[inline(never)]
pub fn is_emoji_scalar(cp: u32) -> bool {
    matches!(cp, 0x0023 | 0x002A | 0x0030..=0x0039) || is_extended_pictographic(cp)
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone)]
pub enum CharMatcher {
    Literal(char),
    AnyNonNewline,
    Class {
        negated: bool,
        prop_flags: u8,
        ranges: Vec<u64>,
    },
}

#[inline]
fn pack_char_range(lo: char, hi: char) -> u64 {
    ((lo as u32 as u64) << 32) | (hi as u32 as u64)
}

#[inline(never)]
fn push_char_range(ranges: &mut Vec<u64>, lo: char, hi: char) {
    ranges.push(pack_char_range(lo, hi));
}

#[inline(never)]
fn push_preset_class(ranges: &mut Vec<u64>, kind: char) {
    match kind {
        'd' | 'D' => push_char_range(ranges, '0', '9'),
        'w' | 'W' => {
            push_char_range(ranges, 'A', 'Z');
            push_char_range(ranges, 'a', 'z');
            push_char_range(ranges, '0', '9');
            push_char_range(ranges, '_', '_');
        }
        _ => {
            push_char_range(ranges, ' ', ' ');
            push_char_range(ranges, '\t', '\n');
            push_char_range(ranges, '\r', '\r');
        }
    }
}

impl CharMatcher {
    #[inline(never)]
    fn matches(&self, ch: char) -> bool {
        match self {
            Self::Literal(c) => ch == *c,
            Self::AnyNonNewline => ch != '\n',
            Self::Class {
                negated,
                prop_flags,
                ranges,
            } => {
                let cp = ch as u32;
                let mut hit = ((*prop_flags & PROP_EXTENDED_PICTOGRAPHIC) != 0
                    && is_extended_pictographic(cp))
                    || ((*prop_flags & PROP_EMOJI) != 0 && is_emoji_scalar(cp));
                if !hit {
                    for &packed in ranges {
                        let lo = (packed >> 32) as u32;
                        let hi = packed as u32;
                        if cp >= lo && cp <= hi {
                            hit = true;
                            break;
                        }
                    }
                }
                if *negated { !hit } else { hit }
            }
        }
    }
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone)]
pub enum NfaState {
    Char(CharMatcher, usize),
    Split(usize, usize),
    AnchorStart(usize),
    AnchorEnd(usize),
    Match,
}

#[cfg_attr(test, derive(Debug))]
#[derive(Clone)]
pub struct NfaProgram {
    pub states: Vec<NfaState>,
    pub start: usize,
}

#[cfg_attr(test, derive(Debug))]
enum RegexAst {
    Empty,
    Matcher(CharMatcher),
    AnchorStart,
    AnchorEnd,
    Concat(Vec<RegexAst>),
    Alt(Vec<RegexAst>),
    Repeat {
        inner: Box<RegexAst>,
        min: u8,
        unbounded: bool,
    },
}

struct RegexParser {
    chars: Vec<char>,
    pos: usize,
}

impl RegexParser {
    fn new(pattern: &str) -> Self {
        Self {
            chars: collect_chars(pattern),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }

    #[cold]
    #[inline(never)]
    fn parse_alt(&mut self) -> Result<RegexAst, &'static str> {
        let mut branches = vec![self.parse_concat()?];
        while self.peek() == Some('|') {
            self.next();
            branches.push(self.parse_concat()?);
        }
        if branches.len() == 1 {
            Ok(branches.remove(0))
        } else {
            Ok(RegexAst::Alt(branches))
        }
    }

    #[cold]
    #[inline(never)]
    fn parse_concat(&mut self) -> Result<RegexAst, &'static str> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == ')' || c == '|' {
                break;
            }
            items.push(self.parse_repeat()?);
        }
        if items.is_empty() {
            Ok(RegexAst::Empty)
        } else if items.len() == 1 {
            Ok(items.remove(0))
        } else {
            Ok(RegexAst::Concat(items))
        }
    }

    #[cold]
    #[inline(never)]
    fn parse_repeat(&mut self) -> Result<RegexAst, &'static str> {
        let mut atom = self.parse_atom()?;
        while let Some(q) = self.peek() {
            let (min, unbounded) = match q {
                '*' => (0, true),
                '+' => (1, true),
                '?' => (0, false),
                _ => break,
            };
            self.next();
            if matches!(atom, RegexAst::AnchorStart | RegexAst::AnchorEnd) {
                return Err("cannot quantify anchor");
            }
            atom = RegexAst::Repeat {
                inner: Box::new(atom),
                min,
                unbounded,
            };
        }
        Ok(atom)
    }

    #[cold]
    #[inline(never)]
    fn parse_atom(&mut self) -> Result<RegexAst, &'static str> {
        let c = self.next().ok_or("unexpected end of pattern")?;
        match c {
            '*' | '+' | '?' => Err("dangling quantifier"),
            '.' => Ok(RegexAst::Matcher(CharMatcher::AnyNonNewline)),
            '^' => Ok(RegexAst::AnchorStart),
            '$' => Ok(RegexAst::AnchorEnd),
            '(' => {
                if self.peek() == Some('?') && self.chars.get(self.pos + 1) == Some(&':') {
                    self.pos += 2;
                }
                let inner = self.parse_alt()?;
                if self.next() != Some(')') {
                    return Err("unclosed '(' group");
                }
                Ok(inner)
            }
            '[' => self.parse_class(),
            '\\' => self.parse_escape(),
            other => Ok(RegexAst::Matcher(CharMatcher::Literal(other))),
        }
    }

    #[cold]
    #[inline(never)]
    fn parse_unicode_property(&mut self) -> Result<u8, &'static str> {
        if self.next() != Some('{') {
            return Err("expected '{' after \\p");
        }
        let start = self.pos;
        while let Some(ch) = self.next() {
            if ch == '}' {
                let slice = &self.chars[start..self.pos - 1];
                if slice.len() == 5 && slice == ['E', 'm', 'o', 'j', 'i'] {
                    return Ok(PROP_EMOJI);
                }
                if slice.len() == 21 && slice.iter().copied().eq("Extended_Pictographic".chars()) {
                    return Ok(PROP_EXTENDED_PICTOGRAPHIC);
                }
                return Err("unsupported Unicode property escape");
            }
        }
        Err("unclosed \\p{...} property escape")
    }

    #[cold]
    #[inline(never)]
    fn parse_escape(&mut self) -> Result<RegexAst, &'static str> {
        let esc = self.next().ok_or("trailing backslash in regex")?;
        let matcher = match esc {
            'd' | 'D' | 'w' | 'W' | 's' | 'S' => {
                let mut ranges = Vec::new();
                push_preset_class(&mut ranges, esc);
                CharMatcher::Class {
                    negated: matches!(esc, 'D' | 'W' | 'S'),
                    prop_flags: 0,
                    ranges,
                }
            }
            'p' | 'P' => {
                let prop_flags = self.parse_unicode_property()?;
                CharMatcher::Class {
                    negated: esc == 'P',
                    prop_flags,
                    ranges: Vec::new(),
                }
            }
            'n' => CharMatcher::Literal('\n'),
            'r' => CharMatcher::Literal('\r'),
            't' => CharMatcher::Literal('\t'),
            other => CharMatcher::Literal(other),
        };
        Ok(RegexAst::Matcher(matcher))
    }

    #[cold]
    #[inline(never)]
    fn parse_class(&mut self) -> Result<RegexAst, &'static str> {
        let negated = if self.peek() == Some('^') {
            self.next();
            true
        } else {
            false
        };
        let mut prop_flags = 0u8;
        let mut ranges = Vec::new();
        let mut first = true;

        while let Some(c) = self.next() {
            if c == ']' && !first {
                return Ok(RegexAst::Matcher(CharMatcher::Class {
                    negated,
                    prop_flags,
                    ranges,
                }));
            }
            first = false;
            if c == '\\' {
                let esc = self.next().ok_or("unterminated escape in char class")?;
                match esc {
                    'd' | 'w' | 's' => push_preset_class(&mut ranges, esc),
                    'p' => {
                        prop_flags |= self.parse_unicode_property()?;
                    }
                    'P' => return Err("negated \\P{...} not supported in character class"),
                    'n' => push_char_range(&mut ranges, '\n', '\n'),
                    'r' => push_char_range(&mut ranges, '\r', '\r'),
                    't' => push_char_range(&mut ranges, '\t', '\t'),
                    other => push_char_range(&mut ranges, other, other),
                }
                continue;
            }
            if self.peek() == Some('-') {
                if let Some(hi) = self.chars.get(self.pos + 1).copied() {
                    if hi != ']' {
                        self.next();
                        let raw_end = self.next().unwrap_or(hi);
                        let end = if raw_end == '\\' {
                            match self.next().ok_or("invalid range escape")? {
                                'd' | 'w' | 's' | 'p' | 'P' => {
                                    return Err("invalid character range");
                                }
                                'n' => '\n',
                                'r' => '\r',
                                't' => '\t',
                                other => other,
                            }
                        } else {
                            raw_end
                        };
                        if c > end {
                            return Err("invalid character range");
                        }
                        push_char_range(&mut ranges, c, end);
                        continue;
                    }
                }
            }
            push_char_range(&mut ranges, c, c);
        }
        Err("unclosed '[' character class")
    }
}

struct NfaBuilder {
    states: Vec<NfaState>,
}

impl NfaBuilder {
    fn new() -> Self {
        Self { states: Vec::new() }
    }

    #[inline(never)]
    fn push(&mut self, state: NfaState) -> usize {
        let id = self.states.len();
        self.states.push(state);
        id
    }

    #[cold]
    #[inline(never)]
    fn compile(&mut self, ast: RegexAst, next: usize) -> usize {
        match ast {
            RegexAst::Empty => next,
            RegexAst::Matcher(m) => self.push(NfaState::Char(m, next)),
            RegexAst::AnchorStart => self.push(NfaState::AnchorStart(next)),
            RegexAst::AnchorEnd => self.push(NfaState::AnchorEnd(next)),
            RegexAst::Concat(items) => {
                let mut cur = next;
                for item in items.into_iter().rev() {
                    cur = self.compile(item, cur);
                }
                cur
            }
            RegexAst::Alt(mut branches) => {
                let Some(last) = branches.pop() else {
                    return next;
                };
                let mut entry = self.compile(last, next);
                for b in branches.into_iter().rev() {
                    let b_entry = self.compile(b, next);
                    entry = self.push(NfaState::Split(b_entry, entry));
                }
                entry
            }
            RegexAst::Repeat {
                inner,
                min: 0,
                unbounded: false,
            } => {
                let inner_entry = self.compile(*inner, next);
                self.push(NfaState::Split(inner_entry, next))
            }
            RegexAst::Repeat {
                inner,
                min: 0,
                unbounded: true,
            } => {
                let split_id = self.push(NfaState::Split(0, next));
                let inner_entry = self.compile(*inner, split_id);
                self.states[split_id] = NfaState::Split(inner_entry, next);
                split_id
            }
            RegexAst::Repeat {
                inner,
                min: 1,
                unbounded: true,
            } => {
                let split_id = self.push(NfaState::Split(0, next));
                let inner_entry = self.compile(*inner, split_id);
                self.states[split_id] = NfaState::Split(inner_entry, next);
                inner_entry
            }
            RegexAst::Repeat { .. } => next,
        }
    }
}

/// Compiles `pattern` into a linear-time Thompson NFA program.
#[cold]
#[inline(never)]
pub fn compile_regex(pattern: &str) -> Result<NfaProgram, &'static str> {
    let mut parser = RegexParser::new(pattern);
    let ast = parser.parse_alt()?;
    if parser.pos != parser.chars.len() {
        return Err("unexpected trailing ')' in pattern");
    }
    let mut builder = NfaBuilder::new();
    let match_id = builder.push(NfaState::Match);
    let start = builder.compile(ast, match_id);
    Ok(NfaProgram {
        states: builder.states,
        start,
    })
}

#[inline]
fn pack_pair(a: usize, b: usize) -> u64 {
    ((a as u64) << 32) | (b as u64)
}

#[inline]
fn unpack_pair(v: u64) -> (usize, usize) {
    ((v >> 32) as usize, (v & 0xFFFF_FFFF) as usize)
}

#[inline(never)]
fn regex_find_chars(
    program: &NfaProgram,
    chars: &[char],
    start_offset: usize,
) -> Option<(usize, usize)> {
    let total = chars.len();
    let num_states = program.states.len();

    let mut current: Vec<u64> = Vec::new();
    let mut best_match: Option<(usize, usize)> = None;

    #[inline(never)]
    fn add_state(
        program: &NfaProgram,
        state_id: usize,
        start_pos: usize,
        char_pos: usize,
        total: usize,
        list: &mut Vec<u64>,
        seen: &mut [usize],
        best_match: &mut Option<(usize, usize)>,
        stack: &mut Vec<u64>,
    ) {
        stack.clear();
        stack.push(pack_pair(state_id, start_pos));
        while let Some(packed) = stack.pop() {
            let (sid, sp) = unpack_pair(packed);
            if seen[sid] <= sp {
                continue;
            }
            seen[sid] = sp;
            match &program.states[sid] {
                NfaState::Split(o1, o2) => {
                    stack.push(pack_pair(*o2, sp));
                    stack.push(pack_pair(*o1, sp));
                }
                NfaState::AnchorStart(next) => {
                    if char_pos == 0 {
                        stack.push(pack_pair(*next, sp));
                    }
                }
                NfaState::AnchorEnd(next) => {
                    if char_pos == total {
                        stack.push(pack_pair(*next, sp));
                    }
                }
                NfaState::Match => {
                    let update = match *best_match {
                        None => true,
                        Some((bs, be)) => sp < bs || (sp == bs && char_pos > be),
                    };
                    if update {
                        *best_match = Some((sp, char_pos));
                    }
                }
                NfaState::Char(_, _) => {
                    list.push(pack_pair(sid, sp));
                }
            }
        }
    }

    let mut seen = vec![usize::MAX; num_states];
    let mut stack = Vec::new();

    let mut pos = start_offset;
    while pos <= total {
        if best_match.is_none() {
            seen.fill(usize::MAX);
            for &packed in &current {
                let (sid, sp) = unpack_pair(packed);
                seen[sid] = sp;
            }
            add_state(
                program,
                program.start,
                pos,
                pos,
                total,
                &mut current,
                &mut seen,
                &mut best_match,
                &mut stack,
            );
        }

        if let Some((bs, _)) = best_match {
            current.retain(|&packed| unpack_pair(packed).1 <= bs);
        }
        if pos == total || (best_match.is_some() && current.is_empty()) {
            break;
        }
        if current.is_empty() {
            if pos > 0 {
                pos = total;
            } else {
                pos += 1;
            }
            continue;
        }

        let ch = chars[pos];
        let mut next_list: Vec<u64> = Vec::new();
        seen.fill(usize::MAX);

        for &packed in &current {
            let (sid, sp) = unpack_pair(packed);
            if let NfaState::Char(ref matcher, next_state) = program.states[sid] {
                if matcher.matches(ch) {
                    add_state(
                        program,
                        next_state,
                        sp,
                        pos + 1,
                        total,
                        &mut next_list,
                        &mut seen,
                        &mut best_match,
                        &mut stack,
                    );
                }
            }
        }
        current = next_list;
        if let Some((bs, _)) = best_match {
            current.retain(|&packed| unpack_pair(packed).1 <= bs);
        }
        if best_match.is_some() && current.is_empty() {
            break;
        }
        pos += 1;
    }

    best_match
}

/// Finds the leftmost-longest match of `program` in `slice`, returning char
/// offsets `(start_char, end_char, matched_string)` if found.
#[inline(never)]
pub fn regex_find_nfa(program: &NfaProgram, slice: &str) -> Option<(usize, usize, String)> {
    let chars = collect_chars(slice);
    let (s, e) = regex_find_chars(program, &chars, 0)?;
    Some((s, e, chars_to_string(&chars[s..e])))
}

/// Returns `true` when `program` matches anywhere in `text` (respecting `^`/`$`).
#[inline(never)]
pub fn regex_match_nfa(program: &NfaProgram, text: &str) -> bool {
    let chars = collect_chars(text);
    regex_find_chars(program, &chars, 0).is_some()
}

/// Extracts the leftmost-longest match of `program` in `text`, or `""` if none.
#[inline(never)]
pub fn regex_extract_nfa(program: &NfaProgram, text: &str) -> String {
    regex_find_nfa(program, text).map_or_else(String::new, |(_, _, m)| m)
}

#[inline]
fn pack_span_seq(s: usize, e: usize, seq: usize) -> u64 {
    ((s as u64) << 42) | ((e as u64) << 21) | (seq as u64)
}

#[inline]
fn unpack_span_seq(v: u64) -> (usize, usize, usize) {
    (
        (v >> 42) as usize,
        ((v >> 21) & 0x1F_FFFF) as usize,
        (v & 0x1F_FFFF) as usize,
    )
}

#[inline(never)]
fn span_less(a: u64, b: u64, chars: &[char], by_seq_only: bool) -> bool {
    let (sa, ea, seqa) = unpack_span_seq(a);
    let (sb, eb, seqb) = unpack_span_seq(b);
    if by_seq_only {
        return seqa < seqb;
    }
    let la = ea - sa;
    let lb = eb - sb;
    let min_len = la.min(lb);
    for i in 0..min_len {
        let ca = chars[sa + i];
        let cb = chars[sb + i];
        if ca != cb {
            return ca < cb;
        }
    }
    if la != lb { la < lb } else { seqa < seqb }
}

#[inline(never)]
fn heapsort_spans(spans: &mut [u64], chars: &[char], by_seq_only: bool) {
    let n = spans.len();
    if n <= 1 {
        return;
    }
    let mut phase = 0u8;
    let mut start = n / 2;
    let mut end = n;
    loop {
        let mut root = if phase == 0 {
            if start == 0 {
                phase = 1;
                end = n - 1;
                if end == 0 {
                    break;
                }
                spans.swap(0, end);
                0
            } else {
                start -= 1;
                start
            }
        } else {
            end -= 1;
            if end == 0 {
                break;
            }
            spans.swap(0, end);
            0
        };
        loop {
            let child = 2 * root + 1;
            if child >= end {
                break;
            }
            let mut swap_idx = root;
            if span_less(spans[swap_idx], spans[child], chars, by_seq_only) {
                swap_idx = child;
            }
            if child + 1 < end && span_less(spans[swap_idx], spans[child + 1], chars, by_seq_only) {
                swap_idx = child + 1;
            }
            if swap_idx == root {
                break;
            }
            spans.swap(root, swap_idx);
            root = swap_idx;
        }
    }
}

/// Scans `text` left-to-right repeatedly with `program`, collecting non-empty
/// matches deduplicated in first-seen order (`O(M log M)`) and joined with `"\n"`.
#[inline(never)]
pub fn regex_extract_all_nfa(program: &NfaProgram, text: &str) -> String {
    let chars = collect_chars(text);
    let mut spans: Vec<u64> = Vec::new();
    let mut offset = 0usize;
    while offset <= chars.len() {
        let Some((s, e)) = regex_find_chars(program, &chars, offset) else {
            break;
        };
        if e > s {
            let seq = spans.len();
            spans.push(pack_span_seq(s, e, seq));
            offset = e;
        } else if s < chars.len() {
            offset = s + 1;
        } else {
            break;
        }
    }
    if spans.is_empty() {
        return String::new();
    }
    heapsort_spans(&mut spans, &chars, false);
    let mut write = 1usize;
    for read in 1..spans.len() {
        let (ps, pe, _) = unpack_span_seq(spans[write - 1]);
        let (cs, ce, _) = unpack_span_seq(spans[read]);
        if chars[ps..pe] != chars[cs..ce] {
            spans[write] = spans[read];
            write += 1;
        }
    }
    spans.truncate(write);
    heapsort_spans(&mut spans, &chars, true);

    let mut out = String::new();
    for (idx, &packed) in spans.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let (s, e, _) = unpack_span_seq(packed);
        for &ch in &chars[s..e] {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_types::{InstExtra, SlotWrite};

    fn base_fn(role: FunctionRole, instructions: Vec<SsaInstruction>) -> TypedSsaFunction {
        TypedSsaFunction {
            name: "test".to_string(),
            role,
            param_types: vec![],
            return_type: SsaValueType::I64,
            register_count: 4,
            max_fuel: 100,
            declared_read_relations: vec![1],
            declared_write_relations: vec![2],
            instructions,
        }
    }

    #[test]
    fn rejects_capability_forgery_and_widening() {
        let forge = base_fn(
            FunctionRole::Kernel,
            vec![
                SsaInstruction {
                    extra: InstExtra::I64(42),
                    ..SsaInstruction::op1(SsaOp::ConstI64, 0)
                },
                SsaInstruction {
                    right: CapRight::Compare,
                    ..SsaInstruction::op2(SsaOp::CapNarrow, 1, 0)
                },
                SsaInstruction::op1(SsaOp::Ret, 0),
            ],
        );
        assert_eq!(
            verify_ssa_function(&forge).unwrap_err().code,
            "CapabilityForgery"
        );

        let mut widen = base_fn(
            FunctionRole::Kernel,
            vec![
                SsaInstruction {
                    ty: SsaValueType::CapCompare,
                    ..SsaInstruction::op2(SsaOp::LoadArg, 0, 0)
                },
                SsaInstruction {
                    right: CapRight::Read,
                    ..SsaInstruction::op2(SsaOp::CapNarrow, 1, 0)
                },
                SsaInstruction {
                    extra: InstExtra::I64(1),
                    ..SsaInstruction::op1(SsaOp::ConstI64, 2)
                },
                SsaInstruction::op1(SsaOp::Ret, 2),
            ],
        );
        widen.param_types = vec![SsaValueType::CapCompare];
        assert_eq!(
            verify_ssa_function(&widen).unwrap_err().code,
            "CapabilityWidening"
        );
    }

    #[test]
    fn rejects_kernel_mutations_and_unbalanced_pc_stack() {
        let kwrite = base_fn(
            FunctionRole::Kernel,
            vec![
                SsaInstruction {
                    extra: InstExtra::Str("k".to_string()),
                    ..SsaInstruction::op1(SsaOp::ConstUtf8, 0)
                },
                SsaInstruction {
                    extra: InstExtra::I64(1),
                    ..SsaInstruction::op1(SsaOp::ConstI64, 1)
                },
                SsaInstruction {
                    extra: InstExtra::Slots(vec![SlotWrite { slot_id: 0, reg: 1 }]),
                    ..SsaInstruction::op3(SsaOp::WriteTuple, 2, 0, 0)
                },
                SsaInstruction::op1(SsaOp::Ret, 1),
            ],
        );
        assert_eq!(
            verify_ssa_function(&kwrite).unwrap_err().code,
            "KernelMutationForbidden"
        );

        let unbalanced = base_fn(
            FunctionRole::Kernel,
            vec![
                SsaInstruction::op2(SsaOp::ConstBool, 0, 1),
                SsaInstruction::op1(SsaOp::PcPush, 0),
                SsaInstruction {
                    extra: InstExtra::I64(1),
                    ..SsaInstruction::op1(SsaOp::ConstI64, 1)
                },
                SsaInstruction::op1(SsaOp::Ret, 1),
            ],
        );
        assert_eq!(
            verify_ssa_function(&unbalanced).unwrap_err().code,
            "UnbalancedPcStack"
        );

        let mut uncovered_branch = base_fn(
            FunctionRole::Kernel,
            vec![
                SsaInstruction {
                    ty: SsaValueType::Bool,
                    ..SsaInstruction::op2(SsaOp::LoadArg, 0, 0)
                },
                SsaInstruction {
                    extra: InstExtra::I64(1),
                    ..SsaInstruction::op1(SsaOp::ConstI64, 1)
                },
                SsaInstruction::op2(SsaOp::BranchIfNot, 0, 4),
                SsaInstruction {
                    extra: InstExtra::I64(2),
                    ..SsaInstruction::op1(SsaOp::ConstI64, 1)
                },
                SsaInstruction::op1(SsaOp::Ret, 1),
            ],
        );
        uncovered_branch.param_types = vec![SsaValueType::Bool];
        assert_eq!(
            verify_ssa_function(&uncovered_branch).unwrap_err().code,
            "UnprotectedBranch"
        );

        let mut early_pop_repush = base_fn(
            FunctionRole::Kernel,
            vec![
                SsaInstruction {
                    ty: SsaValueType::Bool,
                    ..SsaInstruction::op2(SsaOp::LoadArg, 0, 0)
                },
                SsaInstruction {
                    extra: InstExtra::I64(1),
                    ..SsaInstruction::op1(SsaOp::ConstI64, 1)
                },
                SsaInstruction::op1(SsaOp::PcPush, 0),
                SsaInstruction::op2(SsaOp::BranchIfNot, 0, 7),
                SsaInstruction::empty(SsaOp::PcPop),
                SsaInstruction {
                    extra: InstExtra::I64(2),
                    ..SsaInstruction::op1(SsaOp::ConstI64, 1)
                },
                SsaInstruction::op1(SsaOp::PcPush, 0),
                SsaInstruction::empty(SsaOp::PcPop),
                SsaInstruction::op1(SsaOp::Ret, 1),
            ],
        );
        early_pop_repush.param_types = vec![SsaValueType::Bool];
        assert_eq!(
            verify_ssa_function(&early_pop_repush).unwrap_err().code,
            "UnprotectedBranch"
        );
    }

    #[test]
    fn nfa_extracts_mentions_and_avoids_backtracking_blowup() {
        let mention_prog = compile_regex(r"@top/[0-9]+").unwrap();
        assert_eq!(
            regex_extract_nfa(&mention_prog, "ping @top/42 now"),
            "@top/42"
        );
        assert_eq!(regex_extract_nfa(&mention_prog, "no match"), "");

        let pathological = compile_regex(r"(a|aa)+b").unwrap();
        let text = format!("{}c", "a".repeat(2000));
        assert_eq!(regex_extract_nfa(&pathological, &text), "");

        assert_eq!(
            regex_extract_all_nfa(&mention_prog, "cc @top/42 and @top/7 and @top/42!"),
            "@top/42\n@top/7"
        );

        let emoji_prog = compile_regex(r"^\p{Extended_Pictographic}+$").unwrap();
        assert!(regex_match_nfa(&emoji_prog, "👍🚀"));
        assert!(!regex_match_nfa(&emoji_prog, "👍a"));
        assert!(!regex_match_nfa(&emoji_prog, "5"));
        assert!(!regex_match_nfa(&emoji_prog, "#"));

        let unicode_emoji_prog = compile_regex(r"^\p{Emoji}+$").unwrap();
        assert!(regex_match_nfa(&unicode_emoji_prog, "👍🚀"));
        assert!(regex_match_nfa(&unicode_emoji_prog, "0123456789#*"));
        assert!(!regex_match_nfa(&unicode_emoji_prog, "a"));

        let anchored_start = compile_regex(r"^(a|b)").unwrap();
        assert_eq!(regex_extract_all_nfa(&anchored_start, "ab"), "a");
        let anchored_end = compile_regex(r"(a|b)$").unwrap();
        assert_eq!(regex_extract_all_nfa(&anchored_end, "ab"), "b");
    }

    #[test]
    fn verifies_extended_opcodes_and_rejects_invalid_forms() {
        let bad_sep = base_fn(
            FunctionRole::Kernel,
            vec![
                SsaInstruction {
                    extra: InstExtra::Str("a".to_string()),
                    ..SsaInstruction::op1(SsaOp::ConstUtf8, 0)
                },
                SsaInstruction {
                    extra: InstExtra::Str(String::new()),
                    ..SsaInstruction::op2(SsaOp::StrSplitCount, 1, 0)
                },
                SsaInstruction::op1(SsaOp::Ret, 1),
            ],
        );
        assert_eq!(
            verify_ssa_function(&bad_sep).unwrap_err().code,
            "InvalidSeparator"
        );

        let kernel_mint = base_fn(
            FunctionRole::Kernel,
            vec![
                SsaInstruction {
                    extra: InstExtra::Str("did:cf:s".to_string()),
                    ..SsaInstruction::op1(SsaOp::ConstUtf8, 0)
                },
                SsaInstruction {
                    right: CapRight::Write,
                    extra: InstExtra::Str("item".to_string()),
                    ..SsaInstruction::op2(SsaOp::MintCap, 1, 0)
                },
                SsaInstruction {
                    extra: InstExtra::I64(0),
                    ..SsaInstruction::op1(SsaOp::ConstI64, 2)
                },
                SsaInstruction::op1(SsaOp::Ret, 2),
            ],
        );
        assert_eq!(
            verify_ssa_function(&kernel_mint).unwrap_err().code,
            "KernelMutationForbidden"
        );

        let forge_handle = base_fn(
            FunctionRole::Kernel,
            vec![
                SsaInstruction {
                    extra: InstExtra::Str("fake".to_string()),
                    ..SsaInstruction::op1(SsaOp::ConstUtf8, 0)
                },
                SsaInstruction::op2(SsaOp::CapHandleId, 1, 0),
                SsaInstruction {
                    extra: InstExtra::I64(0),
                    ..SsaInstruction::op1(SsaOp::ConstI64, 2)
                },
                SsaInstruction::op1(SsaOp::Ret, 2),
            ],
        );
        assert_eq!(
            verify_ssa_function(&forge_handle).unwrap_err().code,
            "CapabilityForgery"
        );
    }
}
