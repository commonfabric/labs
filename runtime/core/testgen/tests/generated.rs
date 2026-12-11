//! Checks generated positive cases and the exact rejection of each one-fault mutant.

use commonfabric_core_ir::function::{FunctionId, Value, codec};
use commonfabric_core_reference::{LabelKernel, Labeled, interpret};
use commonfabric_core_testgen::{Fault, SEEDS, generate};
use commonfabric_core_verify::{InstallError, InstalledProgram, Rejection};

struct Public;

impl LabelKernel for Public {
    type Label = ();

    fn empty(&self) {}

    fn join(&self, _: &(), _: &()) -> Option<()> {
        Some(())
    }
}

#[test]
fn accepted_programs_match_the_integer_oracle_on_both_arms_and_the_boundary() {
    for seed in SEEDS {
        let case = generate(seed);
        let bytes = codec::encode(&case.program).unwrap();
        let installed = InstalledProgram::install(&bytes)
            .unwrap_or_else(|error| panic!("seed {seed}: {error:?}"));
        let entry = installed.entry(FunctionId(0)).unwrap();
        for (input, expected) in case.inputs.into_iter().zip(case.expected) {
            let observation = interpret(
                &entry,
                &[Labeled {
                    value: Value::Int(input),
                    label: (),
                }],
                1_000,
                &Public,
            )
            .unwrap();
            assert_eq!(
                observation.result,
                Ok(Labeled {
                    value: Value::Int(expected),
                    label: ()
                }),
                "seed {seed}, input {input}"
            );
            assert_ne!(observation.fuel.value, 0, "seed {seed}, input {input}");
        }
    }
}

#[test]
fn invalid_programs_encode_but_cannot_install() {
    for seed in SEEDS {
        let case = generate(seed);
        for fault in Fault::ALL {
            let expected = match fault {
                Fault::FutureSlot | Fault::OuterSlotInArm => Rejection::UndefinedValue,
                Fault::WrongConditionType => Rejection::OperandType,
                Fault::BranchArity => Rejection::BranchSignature,
                Fault::MissingCallee => Rejection::UnresolvedFunction,
                Fault::CallArity => Rejection::CallSignature,
                Fault::WrongResult => Rejection::ResultType,
                Fault::YieldAtEntry => Rejection::InvalidExit,
            };
            let bytes = codec::encode(&case.mutate(fault)).unwrap();
            assert_eq!(
                InstalledProgram::install(&bytes).err(),
                Some(InstallError::Verification(expected)),
                "seed {seed}, fault {fault:?}"
            );
        }
    }
}
