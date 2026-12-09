#![forbid(unsafe_code)]

//! Linear-time static `PlanVerifier` for `TypedSsaFunction` programs and
//! Thompson NFA regex compiler (`O(|pattern|)` states, zero backtracking).

use crate::core_types::{
    collect_chars, CapRight, FunctionRole, SsaInstruction, SsaValueType, TypedSsaFunction,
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

#[inline(never)]
fn require_assigned_reg(
    reg_types: &[Option<SsaValueType>],
    assigned: &[bool],
    reg: u32,
    expected: Option<SsaValueType>,
) -> Result<SsaValueType, VerifyError> {
    let idx = reg as usize;
    if !assigned[idx] {
        return Err(VerifyError::new(
            "UninitializedRegister",
            "register read before assignment",
        ));
    }
    let actual = reg_types[idx]
        .ok_or_else(|| VerifyError::new("UninitializedRegister", "register has no static type"))?;
    if let Some(exp) = expected {
        if actual != exp {
            return Err(VerifyError::new("TypeMismatch", "register type mismatch"));
        }
    }
    Ok(actual)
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

#[inline(never)]
fn inst_spec(inst: &SsaInstruction) -> InstSpec {
    match inst {
        SsaInstruction::ConstNull { dst } => InstSpec::new(Some((*dst, SsaValueType::Null)), &[]),
        SsaInstruction::ConstBool { dst, .. } => {
            InstSpec::new(Some((*dst, SsaValueType::Bool)), &[])
        }
        SsaInstruction::ConstI64 { dst, .. }
        | SsaInstruction::SeededRandU64 { dst, .. } => {
            InstSpec::new(Some((*dst, SsaValueType::I64)), &[])
        }
        SsaInstruction::ConstF64 { dst, .. } => {
            InstSpec::new(Some((*dst, SsaValueType::F64)), &[])
        }
        SsaInstruction::ConstUtf8 { dst, .. } => {
            InstSpec::new(Some((*dst, SsaValueType::Utf8)), &[])
        }
        SsaInstruction::LoadArg {
            dst, expected_type, ..
        } => InstSpec::new(Some((*dst, *expected_type)), &[]),
        SsaInstruction::AddI64 { dst, lhs, rhs }
        | SsaInstruction::SubI64 { dst, lhs, rhs }
        | SsaInstruction::MulI64 { dst, lhs, rhs }
        | SsaInstruction::DivI64 { dst, lhs, rhs } => InstSpec::new(
            Some((*dst, SsaValueType::I64)),
            &[
                (*lhs, Some(SsaValueType::I64)),
                (*rhs, Some(SsaValueType::I64)),
            ],
        ),
        SsaInstruction::AddF64 { dst, lhs, rhs }
        | SsaInstruction::SubF64 { dst, lhs, rhs }
        | SsaInstruction::MulF64 { dst, lhs, rhs }
        | SsaInstruction::DivF64 { dst, lhs, rhs } => InstSpec::new(
            Some((*dst, SsaValueType::F64)),
            &[
                (*lhs, Some(SsaValueType::F64)),
                (*rhs, Some(SsaValueType::F64)),
            ],
        ),
        SsaInstruction::Eq { dst, lhs, rhs } | SsaInstruction::CapEq { dst, lhs, rhs } => {
            InstSpec::new(Some((*dst, SsaValueType::Bool)), &[(*lhs, None), (*rhs, None)])
        }
        SsaInstruction::LtI64 { dst, lhs, rhs } | SsaInstruction::LeI64 { dst, lhs, rhs } => {
            InstSpec::new(
                Some((*dst, SsaValueType::Bool)),
                &[
                    (*lhs, Some(SsaValueType::I64)),
                    (*rhs, Some(SsaValueType::I64)),
                ],
            )
        }
        SsaInstruction::AndBool { dst, lhs, rhs } | SsaInstruction::OrBool { dst, lhs, rhs } => {
            InstSpec::new(
                Some((*dst, SsaValueType::Bool)),
                &[
                    (*lhs, Some(SsaValueType::Bool)),
                    (*rhs, Some(SsaValueType::Bool)),
                ],
            )
        }
        SsaInstruction::NotBool { dst, src } => InstSpec::new(
            Some((*dst, SsaValueType::Bool)),
            &[(*src, Some(SsaValueType::Bool))],
        ),
        SsaInstruction::StrConcat { dst, lhs, rhs } => InstSpec::new(
            Some((*dst, SsaValueType::Utf8)),
            &[
                (*lhs, Some(SsaValueType::Utf8)),
                (*rhs, Some(SsaValueType::Utf8)),
            ],
        ),
        SsaInstruction::StrLenUtf16 { dst, src }
        | SsaInstruction::Utf8ToI64 { dst, src }
        | SsaInstruction::StrSplitCount { dst, src, .. } => InstSpec::new(
            Some((*dst, SsaValueType::I64)),
            &[(*src, Some(SsaValueType::Utf8))],
        ),
        SsaInstruction::StrSliceUtf16 {
            dst,
            src,
            start,
            end,
        } => InstSpec::new(
            Some((*dst, SsaValueType::Utf8)),
            &[
                (*src, Some(SsaValueType::Utf8)),
                (*start, Some(SsaValueType::I64)),
                (*end, Some(SsaValueType::I64)),
            ],
        ),
        SsaInstruction::RegexExtract { dst, src, .. }
        | SsaInstruction::RegexExtractAll { dst, src, .. }
        | SsaInstruction::StrTrim { dst, src }
        | SsaInstruction::StrToLower { dst, src } => InstSpec::new(
            Some((*dst, SsaValueType::Utf8)),
            &[(*src, Some(SsaValueType::Utf8))],
        ),
        SsaInstruction::I64ToUtf8 { dst, src } => InstSpec::new(
            Some((*dst, SsaValueType::Utf8)),
            &[(*src, Some(SsaValueType::I64))],
        ),
        SsaInstruction::StrSplitAt {
            dst,
            src,
            index_reg,
            ..
        } => InstSpec::new(
            Some((*dst, SsaValueType::Utf8)),
            &[
                (*src, Some(SsaValueType::Utf8)),
                (*index_reg, Some(SsaValueType::I64)),
            ],
        ),
        SsaInstruction::IsSingleEmoji { dst, src } => InstSpec::new(
            Some((*dst, SsaValueType::Bool)),
            &[(*src, Some(SsaValueType::Utf8))],
        ),
        SsaInstruction::CapNarrow {
            dst,
            src,
            target_right,
        } => InstSpec::new(
            Some((*dst, SsaValueType::from_cap_right(*target_right))),
            &[(*src, None)],
        ),
        SsaInstruction::MintCap {
            dst,
            target_space_reg,
            right,
            ..
        } => InstSpec::new(
            Some((*dst, SsaValueType::from_cap_right(*right))),
            &[(*target_space_reg, Some(SsaValueType::Utf8))],
        ),
        SsaInstruction::CapHandleId { dst, src }
        | SsaInstruction::CapTargetSpace { dst, src } => {
            InstSpec::new(Some((*dst, SsaValueType::Utf8)), &[(*src, None)])
        }
        SsaInstruction::TupleGet {
            dst,
            tuple_reg,
            expected_type,
            ..
        } => InstSpec::new(
            Some((*dst, *expected_type)),
            &[(*tuple_reg, Some(SsaValueType::Tuple))],
        ),
        SsaInstruction::TupleSlotIsNull { dst, tuple_reg, .. } => InstSpec::new(
            Some((*dst, SsaValueType::Bool)),
            &[(*tuple_reg, Some(SsaValueType::Tuple))],
        ),
        SsaInstruction::ArgIsNull { dst, .. } => {
            InstSpec::new(Some((*dst, SsaValueType::Bool)), &[])
        }
        SsaInstruction::ReadTuple { dst, key_reg, .. }
        | SsaInstruction::MakeTuple { dst, key_reg, .. } => InstSpec::new(
            Some((*dst, SsaValueType::Tuple)),
            &[(*key_reg, Some(SsaValueType::Utf8))],
        ),
        SsaInstruction::TupleExists { dst, key_reg, .. } => InstSpec::new(
            Some((*dst, SsaValueType::Bool)),
            &[(*key_reg, Some(SsaValueType::Utf8))],
        ),
        SsaInstruction::WriteTuple { key_reg, .. }
        | SsaInstruction::DeleteTuple { key_reg, .. } => {
            InstSpec::new(None, &[(*key_reg, Some(SsaValueType::Utf8))])
        }
        SsaInstruction::StageOutbox {
            destination_reg,
            payload_reg,
            idempotency_key_reg,
            ..
        } => InstSpec::new(
            None,
            &[
                (*destination_reg, Some(SsaValueType::Utf8)),
                (*payload_reg, Some(SsaValueType::Utf8)),
                (*idempotency_key_reg, Some(SsaValueType::Utf8)),
            ],
        ),
        SsaInstruction::PcPush { cond_reg }
        | SsaInstruction::BranchIfNot { cond_reg, .. }
        | SsaInstruction::AssertTrue { cond_reg, .. } => {
            InstSpec::new(None, &[(*cond_reg, Some(SsaValueType::Bool))])
        }
        SsaInstruction::PcPop => InstSpec::new(None, &[]),
        SsaInstruction::Select {
            cond_reg,
            when_true_reg,
            when_false_reg,
            ..
        } => InstSpec::new(
            None,
            &[
                (*cond_reg, Some(SsaValueType::Bool)),
                (*when_true_reg, None),
                (*when_false_reg, None),
            ],
        ),
        SsaInstruction::Ret { src } => InstSpec::new(None, &[(*src, None)]),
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

#[inline(never)]
fn verify_pass1(
    func: &TypedSsaFunction,
    reg_types: &mut [Option<SsaValueType>],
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
        }
        match inst {
            SsaInstruction::LoadArg {
                arg_index,
                expected_type,
                ..
            } => {
                let param_ty = func
                    .param_types
                    .get(*arg_index as usize)
                    .copied()
                    .ok_or_else(|| {
                        VerifyError::new("ArgIndexOutOfBounds", "argIndex out of bounds")
                    })?;
                if param_ty != *expected_type {
                    return Err(VerifyError::new(
                        "TypeMismatch",
                        "load_arg expectedType does not match paramTypes",
                    ));
                }
            }
            SsaInstruction::ArgIsNull { arg_index, .. } => {
                if (*arg_index as usize) >= func.param_types.len() {
                    return Err(VerifyError::new(
                        "ArgIndexOutOfBounds",
                        "argIndex out of bounds",
                    ));
                }
            }
            SsaInstruction::RegexExtract { pattern, .. }
            | SsaInstruction::RegexExtractAll { pattern, .. } => {
                compile_regex(pattern).map_err(|msg| VerifyError::new("InvalidRegex", msg))?;
            }
            SsaInstruction::StrSplitCount { sep, .. } | SsaInstruction::StrSplitAt { sep, .. } => {
                if sep.is_empty() {
                    return Err(VerifyError::new(
                        "InvalidSeparator",
                        "split separator must not be empty",
                    ));
                }
            }
            SsaInstruction::CapNarrow { target_right, .. } => {
                if !matches!(target_right, CapRight::Compare | CapRight::Read) {
                    return Err(VerifyError::new(
                        "CapabilityWidening",
                        "cap_narrow targetRight must be compare or read",
                    ));
                }
            }
            SsaInstruction::StageOutbox { .. } | SsaInstruction::MintCap { .. } => {
                check_mutation_role(func.role, &func.declared_write_relations, None)?;
            }
            SsaInstruction::ReadTuple { relation_id, .. }
            | SsaInstruction::TupleExists { relation_id, .. } => {
                if !func.declared_read_relations.contains(relation_id) {
                    return Err(VerifyError::new(
                        "UndeclaredRelationRead",
                        "relation not in declaredReadRelations",
                    ));
                }
            }
            SsaInstruction::MakeTuple { slot_values, .. } => {
                for sv in slot_values {
                    check_reg_bound(sv.reg, reg_count)?;
                }
            }
            SsaInstruction::WriteTuple {
                relation_id,
                slot_values,
                ..
            } => {
                check_mutation_role(func.role, &func.declared_write_relations, Some(*relation_id))?;
                for sv in slot_values {
                    check_reg_bound(sv.reg, reg_count)?;
                }
            }
            SsaInstruction::DeleteTuple { relation_id, .. } => {
                check_mutation_role(func.role, &func.declared_write_relations, Some(*relation_id))?;
            }
            SsaInstruction::Select {
                dst,
                when_true_reg,
                when_false_reg,
                ..
            } => {
                let t_ty = reg_types[*when_true_reg as usize].ok_or_else(|| {
                    VerifyError::new("UninitializedRegister", "select whenTrueReg type unknown")
                })?;
                let f_ty = reg_types[*when_false_reg as usize].ok_or_else(|| {
                    VerifyError::new("UninitializedRegister", "select whenFalseReg type unknown")
                })?;
                if t_ty != f_ty {
                    return Err(VerifyError::new("TypeMismatch", "select branch types mismatch"));
                }
                let d = check_reg_bound(*dst, reg_count)?;
                set_reg_type(reg_types, d, t_ty, pc)?;
            }
            SsaInstruction::BranchIfNot { target_pc, .. } => {
                let target = *target_pc as usize;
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
    if !matches!(func.instructions.last(), Some(SsaInstruction::Ret { .. })) {
        return Err(VerifyError::new(
            "MissingTerminalRet",
            "TypedSsaFunction must end with a ret instruction",
        ));
    }

    let reg_count = func.register_count as usize;
    let mut reg_types: Vec<Option<SsaValueType>> = vec![None; reg_count];
    verify_pass1(func, &mut reg_types)?;
    let n = func.instructions.len();
    let mut visited_depth: Vec<Option<usize>> = vec![None; n];
    let mut visited_assigned: Vec<bool> = vec![false; n * reg_count];
    let mut assigned: Vec<bool> = vec![false; reg_count];
    let mut queue: Vec<usize> = Vec::new();

    visited_depth[0] = Some(0);
    queue.push(0);

    while let Some(pc) = queue.pop() {
        let mut depth = visited_depth[pc].unwrap_or(0);
        let base_off = pc * reg_count;
        assigned.copy_from_slice(&visited_assigned[base_off..base_off + reg_count]);
        let inst = &func.instructions[pc];
        let spec = inst_spec(inst);

        for i in 0..spec.src_len as usize {
            let (reg, expected) = spec.srcs[i];
            require_assigned_reg(&reg_types, &assigned, reg, expected)?;
        }

        let mut next_pcs: [Option<usize>; 2] = [None, None];
        match inst {
            SsaInstruction::Eq { lhs, rhs, .. } => {
                let lt = reg_types[*lhs as usize].unwrap_or(SsaValueType::Null);
                let rt = reg_types[*rhs as usize].unwrap_or(SsaValueType::Null);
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
            SsaInstruction::CapEq { lhs, rhs, .. } => {
                let lt = reg_types[*lhs as usize].unwrap_or(SsaValueType::Null);
                let rt = reg_types[*rhs as usize].unwrap_or(SsaValueType::Null);
                if !lt.is_cap() || !rt.is_cap() {
                    return Err(VerifyError::new(
                        "TypeMismatch",
                        "cap_eq requires capability operands",
                    ));
                }
                next_pcs[0] = Some(pc + 1);
            }
            SsaInstruction::CapNarrow {
                src, target_right, ..
            } => {
                let src_ty = reg_types[*src as usize].unwrap_or(SsaValueType::Null);
                let src_right = src_ty.as_cap_right().ok_or_else(|| {
                    VerifyError::new(
                        "CapabilityForgery",
                        "cap_narrow src register is not a capability",
                    )
                })?;
                if !src_right.allows_narrow_to(*target_right) {
                    return Err(VerifyError::new(
                        "CapabilityWidening",
                        "cap_narrow cannot widen capability right",
                    ));
                }
                next_pcs[0] = Some(pc + 1);
            }
            SsaInstruction::CapHandleId { src, .. }
            | SsaInstruction::CapTargetSpace { src, .. } => {
                let src_ty = reg_types[*src as usize].unwrap_or(SsaValueType::Null);
                if !src_ty.is_cap() {
                    return Err(VerifyError::new(
                        "CapabilityForgery",
                        "cap accessor src register is not a capability",
                    ));
                }
                next_pcs[0] = Some(pc + 1);
            }
            SsaInstruction::WriteTuple { slot_values, .. }
            | SsaInstruction::MakeTuple { slot_values, .. } => {
                for sv in slot_values {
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
            SsaInstruction::PcPush { .. } => {
                depth += 1;
                next_pcs[0] = Some(pc + 1);
            }
            SsaInstruction::PcPop => {
                if depth == 0 {
                    return Err(VerifyError::new(
                        "UnbalancedPcStack",
                        "pc_pop with empty pc stack",
                    ));
                }
                depth -= 1;
                next_pcs[0] = Some(pc + 1);
            }
            SsaInstruction::Select {
                dst,
                when_true_reg,
                when_false_reg,
                ..
            } => {
                let tt = reg_types[*when_true_reg as usize].unwrap_or(SsaValueType::Null);
                let ft = reg_types[*when_false_reg as usize].unwrap_or(SsaValueType::Null);
                if tt != ft {
                    return Err(VerifyError::new("TypeMismatch", "select branch types mismatch"));
                }
                assigned[*dst as usize] = true;
                next_pcs[0] = Some(pc + 1);
            }
            SsaInstruction::BranchIfNot { target_pc, .. } => {
                next_pcs[0] = Some(pc + 1);
                next_pcs[1] = Some(*target_pc as usize);
            }
            SsaInstruction::Ret { src } => {
                if depth != 0 {
                    return Err(VerifyError::new(
                        "UnbalancedPcStack",
                        "ret reached with non-zero pc_push depth",
                    ));
                }
                require_assigned_reg(&reg_types, &assigned, *src, Some(func.return_type))?;
            }
            _ => {
                next_pcs[0] = Some(pc + 1);
            }
        }
        if let Some((dst, _)) = spec.dst {
            assigned[dst as usize] = true;
        }

        for succ in next_pcs.into_iter().flatten() {
            if succ >= n {
                return Err(VerifyError::new(
                    "FallthroughPastEnd",
                    "instruction falls off end without ret",
                ));
            }
            let succ_off = succ * reg_count;
            match visited_depth[succ] {
                None => {
                    visited_depth[succ] = Some(depth);
                    visited_assigned[succ_off..succ_off + reg_count].copy_from_slice(&assigned);
                    queue.push(succ);
                }
                Some(prev_depth) => {
                    if prev_depth != depth {
                        return Err(VerifyError::new(
                            "UnbalancedPcStack",
                            "conflicting pc_push depths at control-flow join",
                        ));
                    }
                    let prev_slice = &mut visited_assigned[succ_off..succ_off + reg_count];
                    let mut changed = false;
                    for r in 0..reg_count {
                        let merged = prev_slice[r] && assigned[r];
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
    }

    Ok(())
}

#[inline(never)]
fn set_reg_type(
    reg_types: &mut [Option<SsaValueType>],
    idx: usize,
    ty: SsaValueType,
    _pc: usize,
) -> Result<(), VerifyError> {
    match reg_types[idx] {
        None => {
            reg_types[idx] = Some(ty);
            Ok(())
        }
        Some(existing) if existing == ty => Ok(()),
        Some(existing) => Err(VerifyError::new(
            if ty.is_cap() || existing.is_cap() {
                "CapabilityForgery"
            } else {
                "TypeMismatch"
            },
            "register redefined with conflicting type",
        )),
    }
}

//
// Linear-time Thompson NFA regex compiler and leftmost-longest matcher
//

#[cfg_attr(test, derive(Debug))]
#[derive(Clone)]
pub enum CharMatcher {
    Literal(char),
    AnyNonNewline,
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
        singles: Vec<char>,
    },
}

impl CharMatcher {
    #[inline(never)]
    fn matches(&self, ch: char) -> bool {
        match self {
            Self::Literal(c) => ch == *c,
            Self::AnyNonNewline => ch != '\n',
            Self::Class {
                negated,
                ranges,
                singles,
            } => {
                let mut hit = singles.contains(&ch);
                if !hit {
                    for &(lo, hi) in ranges {
                        if ch >= lo && ch <= hi {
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
#[derive(Clone)]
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

    #[inline(never)]
    fn parse_repeat(&mut self) -> Result<RegexAst, &'static str> {
        let mut atom = self.parse_atom()?;
        while let Some(q) = self.peek() {
            match q {
                '*' => {
                    self.next();
                    if matches!(atom, RegexAst::AnchorStart | RegexAst::AnchorEnd) {
                        return Err("cannot quantify anchor");
                    }
                    atom = RegexAst::Repeat {
                        inner: Box::new(atom),
                        min: 0,
                        unbounded: true,
                    };
                }
                '+' => {
                    self.next();
                    if matches!(atom, RegexAst::AnchorStart | RegexAst::AnchorEnd) {
                        return Err("cannot quantify anchor");
                    }
                    atom = RegexAst::Repeat {
                        inner: Box::new(atom),
                        min: 1,
                        unbounded: true,
                    };
                }
                '?' => {
                    self.next();
                    if matches!(atom, RegexAst::AnchorStart | RegexAst::AnchorEnd) {
                        return Err("cannot quantify anchor");
                    }
                    atom = RegexAst::Repeat {
                        inner: Box::new(atom),
                        min: 0,
                        unbounded: false,
                    };
                }
                _ => break,
            }
        }
        Ok(atom)
    }

    #[inline(never)]
    fn parse_atom(&mut self) -> Result<RegexAst, &'static str> {
        let c = self
            .next()
            .ok_or("unexpected end of pattern")?;
        match c {
            '*' | '+' | '?' => Err("dangling quantifier"),
            '.' => Ok(RegexAst::Matcher(CharMatcher::AnyNonNewline)),
            '^' => Ok(RegexAst::AnchorStart),
            '$' => Ok(RegexAst::AnchorEnd),
            '(' => {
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

    #[inline(never)]
    fn parse_escape(&mut self) -> Result<RegexAst, &'static str> {
        let esc = self
            .next()
            .ok_or("trailing backslash in regex")?;
        let matcher = match esc {
            'd' => CharMatcher::Class {
                negated: false,
                ranges: vec![('0', '9')],
                singles: vec![],
            },
            'w' => CharMatcher::Class {
                negated: false,
                ranges: vec![('A', 'Z'), ('a', 'z'), ('0', '9')],
                singles: vec!['_'],
            },
            's' => CharMatcher::Class {
                negated: false,
                ranges: vec![],
                singles: vec![' ', '\t', '\n', '\r'],
            },
            'n' => CharMatcher::Literal('\n'),
            'r' => CharMatcher::Literal('\r'),
            't' => CharMatcher::Literal('\t'),
            other => CharMatcher::Literal(other),
        };
        Ok(RegexAst::Matcher(matcher))
    }

    #[inline(never)]
    fn parse_class(&mut self) -> Result<RegexAst, &'static str> {
        let negated = if self.peek() == Some('^') {
            self.next();
            true
        } else {
            false
        };
        let mut ranges = Vec::new();
        let mut singles = Vec::new();
        let mut first = true;

        while let Some(c) = self.next() {
            if c == ']' && !first {
                return Ok(RegexAst::Matcher(CharMatcher::Class {
                    negated,
                    ranges,
                    singles,
                }));
            }
            first = false;
            if c == '\\' {
                let esc = self
                    .next()
                    .ok_or("unterminated escape in char class")?;
                match esc {
                    'd' => ranges.push(('0', '9')),
                    'w' => {
                        ranges.push(('A', 'Z'));
                        ranges.push(('a', 'z'));
                        ranges.push(('0', '9'));
                        singles.push('_');
                    }
                    's' => singles.extend_from_slice(&[' ', '\t', '\n', '\r']),
                    'n' => singles.push('\n'),
                    'r' => singles.push('\r'),
                    't' => singles.push('\t'),
                    other => singles.push(other),
                }
                continue;
            }
            if self.peek() == Some('-') {
                let ahead = self.chars.get(self.pos + 1).copied();
                if let Some(hi) = ahead {
                    if hi != ']' {
                        self.next(); // '-'
                        let end = self.next().unwrap_or(hi);
                        let end = if end == '\\' {
                            self.next().ok_or("invalid range escape")?
                        } else {
                            end
                        };
                        if c > end {
                            return Err("invalid character range");
                        }
                        ranges.push((c, end));
                        continue;
                    }
                }
            }
            singles.push(c);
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

    #[inline(never)]
    fn compile(&mut self, ast: &RegexAst, next: usize) -> usize {
        match ast {
            RegexAst::Empty => next,
            RegexAst::Matcher(m) => self.push(NfaState::Char(m.clone(), next)),
            RegexAst::AnchorStart => self.push(NfaState::AnchorStart(next)),
            RegexAst::AnchorEnd => self.push(NfaState::AnchorEnd(next)),
            RegexAst::Concat(items) => {
                let mut cur = next;
                for item in items.iter().rev() {
                    cur = self.compile(item, cur);
                }
                cur
            }
            RegexAst::Alt(branches) => {
                if branches.is_empty() {
                    return next;
                }
                let mut entry = self.compile(&branches[branches.len() - 1], next);
                for b in branches[..branches.len() - 1].iter().rev() {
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
                let inner_entry = self.compile(inner, next);
                self.push(NfaState::Split(inner_entry, next))
            }
            RegexAst::Repeat {
                inner,
                min: 0,
                unbounded: true,
            } => {
                let split_id = self.push(NfaState::Split(0, next));
                let inner_entry = self.compile(inner, split_id);
                self.states[split_id] = NfaState::Split(inner_entry, next);
                split_id
            }
            RegexAst::Repeat {
                inner,
                min: 1,
                unbounded: true,
            } => {
                let split_id = self.push(NfaState::Split(0, next));
                let inner_entry = self.compile(inner, split_id);
                self.states[split_id] = NfaState::Split(inner_entry, next);
                inner_entry
            }
            RegexAst::Repeat { .. } => next,
        }
    }
}

/// Compiles `pattern` into a linear-time Thompson NFA program.
#[inline(never)]
pub fn compile_regex(pattern: &str) -> Result<NfaProgram, &'static str> {
    let mut parser = RegexParser::new(pattern);
    let ast = parser.parse_alt()?;
    if parser.pos != parser.chars.len() {
        return Err("unexpected trailing ')' in pattern");
    }
    let mut builder = NfaBuilder::new();
    let match_id = builder.push(NfaState::Match);
    let start = builder.compile(&ast, match_id);
    Ok(NfaProgram {
        states: builder.states,
        start,
    })
}

#[inline(never)]
fn regex_find_chars(program: &NfaProgram, chars: &[char]) -> Option<(usize, usize)> {
    let total = chars.len();
    let num_states = program.states.len();

    let mut current: Vec<(usize, usize)> = Vec::new();
    let mut best_match: Option<(usize, usize)> = None;

    #[inline(never)]
    fn add_state(
        program: &NfaProgram,
        state_id: usize,
        start_pos: usize,
        char_pos: usize,
        total: usize,
        list: &mut Vec<(usize, usize)>,
        seen: &mut [usize],
        best_match: &mut Option<(usize, usize)>,
        stack: &mut Vec<(usize, usize)>,
    ) {
        stack.clear();
        stack.push((state_id, start_pos));
        while let Some((sid, sp)) = stack.pop() {
            if seen[sid] <= sp {
                continue;
            }
            seen[sid] = sp;
            match &program.states[sid] {
                NfaState::Split(o1, o2) => {
                    stack.push((*o2, sp));
                    stack.push((*o1, sp));
                }
                NfaState::AnchorStart(next) => {
                    if char_pos == 0 {
                        stack.push((*next, sp));
                    }
                }
                NfaState::AnchorEnd(next) => {
                    if char_pos == total {
                        stack.push((*next, sp));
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
                    list.push((sid, sp));
                }
            }
        }
    }

    let mut seen = vec![usize::MAX; num_states];
    let mut stack = Vec::new();

    for pos in 0..=total {
        // Inject a fresh start thread at `pos` only if no match has been found yet.
        // Pre-populate `seen` from `current` so existing earlier-start threads keep
        // priority and `current` stays strictly deduplicated by state ID.
        if best_match.is_none() {
            seen.fill(usize::MAX);
            for &(sid, sp) in &current {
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
            current.retain(|&(_, sp)| sp <= bs);
        }
        if pos == total || (best_match.is_some() && current.is_empty()) {
            break;
        }
        if current.is_empty() {
            continue;
        }

        let ch = chars[pos];
        let mut next_list: Vec<(usize, usize)> = Vec::new();
        seen.fill(usize::MAX);

        // `current` is ordered by ascending `sp`, so the first thread reaching
        // any target state always has the earliest `sp` and `next_list` stays
        // deduplicated and ordered by ascending `sp`.
        for &(sid, sp) in &current {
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
            current.retain(|&(_, sp)| sp <= bs);
        }
        if best_match.is_some() && current.is_empty() {
            break;
        }
    }

    best_match
}

#[inline(never)]
fn slice_chars_to_string(chars: &[char]) -> String {
    let mut out = String::new();
    for &c in chars {
        out.push(c);
    }
    out
}

/// Finds the leftmost-longest match of `program` in `slice`, returning char
/// offsets `(start_char, end_char, matched_string)` if found.
#[inline(never)]
pub fn regex_find_nfa(program: &NfaProgram, slice: &str) -> Option<(usize, usize, String)> {
    let chars = collect_chars(slice);
    let (s, e) = regex_find_chars(program, &chars)?;
    Some((s, e, slice_chars_to_string(&chars[s..e])))
}

/// Extracts the leftmost-longest match of `program` in `text`, or `""` if none.
#[inline(never)]
pub fn regex_extract_nfa(program: &NfaProgram, text: &str) -> String {
    regex_find_nfa(program, text).map_or_else(String::new, |(_, _, m)| m)
}

/// Scans `text` left-to-right repeatedly with `program`, collecting non-empty
/// matches deduplicated in first-seen order and joined with `"\n"`.
#[inline(never)]
pub fn regex_extract_all_nfa(program: &NfaProgram, text: &str) -> String {
    let chars = collect_chars(text);
    let mut results: Vec<String> = Vec::new();
    let mut offset = 0usize;
    while offset <= chars.len() {
        let Some((s, e)) = regex_find_chars(program, &chars[offset..]) else {
            break;
        };
        if e > s {
            let matched = slice_chars_to_string(&chars[offset + s..offset + e]);
            if !results.contains(&matched) {
                results.push(matched);
            }
            offset += e;
        } else if offset + s < chars.len() {
            offset += s + 1;
        } else {
            break;
        }
    }
    let mut out = String::new();
    for (idx, item) in results.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(item);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_types::SlotWrite;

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
                SsaInstruction::ConstI64 { dst: 0, value: 42 },
                SsaInstruction::CapNarrow {
                    dst: 1,
                    src: 0,
                    target_right: CapRight::Compare,
                },
                SsaInstruction::Ret { src: 0 },
            ],
        );
        assert_eq!(verify_ssa_function(&forge).unwrap_err().code, "CapabilityForgery");

        let mut widen = base_fn(
            FunctionRole::Kernel,
            vec![
                SsaInstruction::LoadArg {
                    dst: 0,
                    arg_index: 0,
                    expected_type: SsaValueType::CapCompare,
                },
                SsaInstruction::CapNarrow {
                    dst: 1,
                    src: 0,
                    target_right: CapRight::Read,
                },
                SsaInstruction::ConstI64 { dst: 2, value: 1 },
                SsaInstruction::Ret { src: 2 },
            ],
        );
        widen.param_types = vec![SsaValueType::CapCompare];
        assert_eq!(verify_ssa_function(&widen).unwrap_err().code, "CapabilityWidening");
    }

    #[test]
    fn rejects_kernel_mutations_and_unbalanced_pc_stack() {
        let kwrite = base_fn(
            FunctionRole::Kernel,
            vec![
                SsaInstruction::ConstUtf8 {
                    dst: 0,
                    value: "k".to_string(),
                },
                SsaInstruction::ConstI64 { dst: 1, value: 1 },
                SsaInstruction::WriteTuple {
                    relation_id: 2,
                    key_reg: 0,
                    slot_values: vec![SlotWrite { slot_id: 0, reg: 1 }],
                    target_max_conf_id: 0,
                },
                SsaInstruction::Ret { src: 1 },
            ],
        );
        assert_eq!(
            verify_ssa_function(&kwrite).unwrap_err().code,
            "KernelMutationForbidden"
        );

        let unbalanced = base_fn(
            FunctionRole::Kernel,
            vec![
                SsaInstruction::ConstBool {
                    dst: 0,
                    value: true,
                },
                SsaInstruction::PcPush { cond_reg: 0 },
                SsaInstruction::ConstI64 { dst: 1, value: 1 },
                SsaInstruction::Ret { src: 1 },
            ],
        );
        assert_eq!(
            verify_ssa_function(&unbalanced).unwrap_err().code,
            "UnbalancedPcStack"
        );
    }

    #[test]
    fn nfa_extracts_mentions_and_avoids_backtracking_blowup() {
        let mention_prog = compile_regex(r"@top/[0-9]+").unwrap();
        assert_eq!(regex_extract_nfa(&mention_prog, "ping @top/42 now"), "@top/42");
        assert_eq!(regex_extract_nfa(&mention_prog, "no match"), "");

        let pathological = compile_regex(r"(a|aa)+b").unwrap();
        let text = format!("{}c", "a".repeat(2000));
        assert_eq!(regex_extract_nfa(&pathological, &text), "");

        assert_eq!(
            regex_extract_all_nfa(&mention_prog, "cc @top/42 and @top/7 and @top/42!"),
            "@top/42\n@top/7"
        );
    }

    #[test]
    fn verifies_extended_opcodes_and_rejects_invalid_forms() {
        let bad_sep = base_fn(
            FunctionRole::Kernel,
            vec![
                SsaInstruction::ConstUtf8 {
                    dst: 0,
                    value: "a".to_string(),
                },
                SsaInstruction::StrSplitCount {
                    dst: 1,
                    src: 0,
                    sep: String::new(),
                },
                SsaInstruction::Ret { src: 1 },
            ],
        );
        assert_eq!(
            verify_ssa_function(&bad_sep).unwrap_err().code,
            "InvalidSeparator"
        );

        let kernel_mint = base_fn(
            FunctionRole::Kernel,
            vec![
                SsaInstruction::ConstUtf8 {
                    dst: 0,
                    value: "did:cf:s".to_string(),
                },
                SsaInstruction::MintCap {
                    dst: 1,
                    target_space_reg: 0,
                    domain_tag: "item".to_string(),
                    right: CapRight::Write,
                },
                SsaInstruction::ConstI64 { dst: 2, value: 0 },
                SsaInstruction::Ret { src: 2 },
            ],
        );
        assert_eq!(
            verify_ssa_function(&kernel_mint).unwrap_err().code,
            "KernelMutationForbidden"
        );

        let forge_handle = base_fn(
            FunctionRole::Kernel,
            vec![
                SsaInstruction::ConstUtf8 {
                    dst: 0,
                    value: "fake".to_string(),
                },
                SsaInstruction::CapHandleId { dst: 1, src: 0 },
                SsaInstruction::ConstI64 { dst: 2, value: 0 },
                SsaInstruction::Ret { src: 2 },
            ],
        );
        assert_eq!(
            verify_ssa_function(&forge_handle).unwrap_err().code,
            "CapabilityForgery"
        );
    }
}
