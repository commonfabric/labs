//! Typed construction of executable plans for hand-written workloads and tests.

#![forbid(unsafe_code)]

use commonfabric_core_abi::SCALAR_PROFILE;
use commonfabric_core_ir::{
    function::{Type, Value},
    plan::{
        self, Block, CodecError, Constant, ConstantId, EffectSummary, ExecutablePlan, Function,
        FunctionId, FunctionKind, Header, LabelExpr, LineageId, Literal, Number, TypeDef, TypeId,
    },
};

#[path = "../document_control/mod.rs"]
pub mod document_control;
mod examples;
#[path = "../fabrichat/mod.rs"]
pub mod fabrichat;
#[path = "../home/mod.rs"]
pub mod home;
pub mod lunch_poll;
#[path = "../mixed/mod.rs"]
pub mod mixed;
#[path = "../document_control/plan.rs"]
mod tables;
#[path = "../topics/mod.rs"]
pub mod topics;
pub use examples::{generated_plan, sample_flow_check, sample_plan};

/// Assembles typed plan sections in the same order the executable codec uses.
pub struct PlanBuilder {
    plan: ExecutablePlan,
}

impl PlanBuilder {
    /// Starts a pure scalar plan with an explicit workload lineage.
    pub fn new(lineage: LineageId) -> Self {
        Self {
            plan: ExecutablePlan {
                header: Header {
                    format_version: 1,
                    language_version: 1,
                    execution_profile: SCALAR_PROFILE,
                    lineage,
                },
                types: Vec::new(),
                relations: Default::default(),
                inputs: Default::default(),
                queries: Default::default(),
                views: Default::default(),
                constants: Vec::new(),
                functions: Vec::new(),
                handlers: Default::default(),
                rules: Default::default(),
                effects: Default::default(),
                templates: Default::default(),
                sub_plans: Default::default(),
                policies: Default::default(),
                labels: Default::default(),
                interface: Default::default(),
            },
        }
    }

    /// Interns a type and returns its plan-local identifier.
    pub fn ty(&mut self, ty: TypeDef) -> TypeId {
        if let Some(index) = self.plan.types.iter().position(|known| *known == ty) {
            return TypeId(index as u32);
        }
        let id = TypeId(self.plan.types.len() as u32);
        self.plan.types.push(ty);
        id
    }

    /// Interns the plan type corresponding to a scalar function type.
    pub fn scalar(&mut self, ty: Type) -> TypeId {
        self.ty(match ty {
            Type::Bool => TypeDef::Bool,
            Type::Int => TypeDef::Int,
            Type::Number => TypeDef::Number,
            Type::String => TypeDef::String,
            Type::Unit => TypeDef::Unit,
        })
    }

    /// Interns a scalar constant with its canonical plan type.
    pub fn constant(&mut self, value: Value) -> ConstantId {
        let ty = self.scalar(value.ty());
        let value = match value {
            Value::Unit => Literal::Unit,
            Value::Bool(value) => Literal::Bool { value },
            Value::Int(value) => Literal::Int { value },
            Value::Number(bits) => Literal::Number {
                value: Number::new(f64::from_bits(bits)),
            },
            Value::String(units) => Literal::String {
                value: plan::Text::from_utf16(&units),
            },
        };
        let constant = Constant::Value { ty, value };
        if let Some(index) = self
            .plan
            .constants
            .iter()
            .position(|known| *known == constant)
        {
            return ConstantId(index as u32);
        }
        let id = ConstantId(self.plan.constants.len() as u32);
        self.plan.constants.push(constant);
        id
    }

    /// Appends a typed declaration and returns its function-table position.
    pub fn function(&mut self, function: Function) -> FunctionId {
        let id = FunctionId(self.plan.functions.len() as u32);
        self.plan.functions.push(function);
        id
    }

    /// Appends a pure scalar body with its signature and explicit callees.
    pub fn pure(
        &mut self,
        result: TypeId,
        body: Block,
        calls: impl IntoIterator<Item = FunctionId>,
    ) -> FunctionId {
        let signature = self.ty(TypeDef::Signature {
            parameters: body.parameters.clone(),
            result,
        });
        self.function(Function {
            signature,
            kind: FunctionKind::Pure,
            locals: Vec::new(),
            body,
            effects: EffectSummary::default(),
            calls: calls.into_iter().collect(),
            result_label: LabelExpr::Dynamic,
        })
    }

    /// Produces the typed executable for verification or canonical encoding.
    pub fn finish(self) -> ExecutablePlan {
        self.plan
    }
}

/// Encodes an install frame, including the executable digest independently
/// checked by the ABI.
pub fn install_frame(plan: &ExecutablePlan) -> Result<Vec<u8>, CodecError> {
    let mut result = b"CRAB\x01".to_vec();
    result.extend_from_slice(&plan::executable_hash(plan)?.0);
    result.extend_from_slice(&plan::encode_executable(plan)?);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use commonfabric_core_abi::Core;
    use commonfabric_core_ir::plan::{decode_executable, encode_executable, executable_hash};

    use super::*;

    #[test]
    fn a_replay_seed_reproduces_the_plan_installed_by_the_core() {
        let first = generated_plan(101);
        let frame = install_frame(&first).unwrap();
        assert_eq!(frame, install_frame(&generated_plan(101)).unwrap());
        assert_ne!(frame, install_frame(&generated_plan(102)).unwrap());
        let installed = Core::default().install(&frame);
        assert_eq!(&installed[..10], b"CRAB\x01\0\x01\0\0\0");
        assert_eq!(&installed[10..], &executable_hash(&first).unwrap().0);
    }

    #[test]
    fn hand_written_plan_encodes_canonically_and_evaluates_a_batch() {
        let plan = sample_plan();
        let bytes = encode_executable(&plan).unwrap();
        assert_eq!(decode_executable(&bytes).unwrap(), plan);
        assert_eq!(encode_executable(&plan).unwrap(), bytes);
        let mut core = Core::default();
        let installed = core.install(&install_frame(&plan).unwrap());
        assert_eq!(&installed[..10], b"CRAB\x01\0\x01\0\0\0");
        assert_eq!(&installed[10..], &executable_hash(&plan).unwrap().0);
        let mut request = b"CRAB\x01".to_vec();
        request.extend(1u32.to_le_bytes());
        request.extend(0u32.to_le_bytes());
        request.extend(100u64.to_le_bytes());
        request.extend(0u32.to_le_bytes());
        request.extend(2u32.to_le_bytes());
        for condition in [0, 1] {
            request.extend([1, condition, 0, 2]);
            request.extend(7i64.to_le_bytes());
            request.extend([0, 2]);
            request.extend(12i64.to_le_bytes());
            request.push(0);
        }
        let mut expected = b"CRAB\x01\0\x02\0\0\0".to_vec();
        for value in [12i64, 7] {
            expected.extend([0, 2]);
            expected.extend(value.to_le_bytes());
            expected.extend(b"\x02\0\0\0[]");
            expected.extend(5u64.to_le_bytes());
            expected.extend(b"\x02\0\0\0[]");
        }
        assert_eq!(core.evaluate_batch(&request), expected);
    }
}

#[cfg(test)]
mod rejected_plans {
    use commonfabric_core_abi::Core;
    use commonfabric_core_ir::plan::{Exit, ValueId};
    use serde_json::{Value, json};

    use super::{install_frame, sample_plan};

    fn refusal(reply: &[u8], code: &str) -> Value {
        assert_eq!(&reply[..6], b"CRAB\x01\x01");
        let code_len = u32::from_le_bytes(reply[6..10].try_into().unwrap()) as usize;
        let offset = 10 + code_len;
        assert_eq!(&reply[10..offset], code.as_bytes());
        let detail_len = u32::from_le_bytes(reply[offset..offset + 4].try_into().unwrap());
        let detail = &reply[offset + 4..];
        assert_eq!(detail.len(), detail_len as usize);
        serde_json::from_slice(detail).unwrap()
    }

    #[test]
    fn refused_plan_does_not_issue_a_handle_or_replace_an_installed_plan() {
        let plan = sample_plan();
        let frame = install_frame(&plan).unwrap();
        let mut core = Core::default();
        let initial = core.install(&frame);
        assert_eq!(&initial[..10], b"CRAB\x01\0\x01\0\0\0");

        let mut invalid = plan;
        invalid.functions[1].body.exit = Exit::Return {
            value: Some(ValueId(999)),
        };
        let reply = core.install(&install_frame(&invalid).unwrap());
        assert_eq!(
            refusal(&reply, "verification_failed"),
            json!({ "rule": "UndefinedValue",
                    "location": { "kind": "entry", "section": "functions", "index": 1 } })
        );
        assert_eq!(core.install(&frame), initial);

        invalid.functions[1].body.exit = Exit::Return {
            value: Some(ValueId(0)),
        };
        invalid.header.lineage.0[0] = 99;
        let reply = core.install(&install_frame(&invalid).unwrap());
        assert_eq!(&reply[..10], b"CRAB\x01\0\x02\0\0\0");
    }

    #[test]
    fn refusal_locates_a_decode_error() {
        let mut core = Core::default();
        let mut frame = install_frame(&sample_plan()).unwrap();
        let executable_end = frame.len() - 37;
        frame.push(0);
        assert_eq!(
            refusal(&core.install(&frame), "invalid_plan"),
            json!({ "rule": "TrailingBytes",
                    "location": { "kind": "byte", "section": "executable", "offset": executable_end } })
        );
    }

    #[test]
    fn refusal_locates_an_unsupported_language_version() {
        let mut core = Core::default();
        let mut plan = sample_plan();
        plan.header.language_version = 2;
        let frame = install_frame(&plan).unwrap();
        assert_eq!(
            refusal(&core.install(&frame), "invalid_plan"),
            json!({ "rule": "language version",
                    "location": { "kind": "field", "section": "header", "field": "language_version" } })
        );
    }

    #[test]
    fn refusal_locates_an_unsupported_execution_profile() {
        let mut core = Core::default();
        let mut plan = sample_plan();
        plan.header.execution_profile.0[0] ^= 1;
        let frame = install_frame(&plan).unwrap();
        assert_eq!(
            refusal(&core.install(&frame), "invalid_plan"),
            json!({ "rule": "execution profile",
                    "location": { "kind": "field", "section": "header", "field": "execution_profile" } })
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub mod pattern_test;
