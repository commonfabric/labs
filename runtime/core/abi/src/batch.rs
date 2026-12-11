//! Runs all lanes against a prepared scalar entry and encodes observations.

use commonfabric_core_ir::function::FunctionId;
use commonfabric_core_kernel::{Confidentiality, FactoredLabel, Label};
use commonfabric_core_reference::{
    ConfidentialityKernel, InterpretError, Labeled, RunFault, interpret,
};
use commonfabric_core_verify::InstalledProgram;

use super::{
    Error, MAX_FUEL, Result,
    wire::{MAX_POLICY_BYTES, Reader, Writer},
};

const MAX_LANES: usize = 4_096;
const MAX_LABELS: usize = 16;
const MAX_BATCH_LABEL_BYTES: usize = 4 * 1024 * 1024;

pub(super) fn evaluate(
    plans: &[InstalledProgram],
    handle_base: u32,
    bytes: &[u8],
) -> Result<Writer> {
    let mut input = Reader::new(bytes)?;
    let handle = input.u32()?;
    let function = input.u32()?.try_into().map_err(|_| Error::Handle)?;
    let entry = handle
        .checked_sub(handle_base)
        .and_then(|offset| offset.checked_sub(1))
        .and_then(|index| plans.get(index as usize))
        .and_then(|plan| plan.entry(FunctionId(function)))
        .ok_or(Error::Handle)?;
    let fuel = input.u64()?;
    if fuel > MAX_FUEL {
        return Err(Error::Limit);
    }
    let labels_count = input.count(MAX_LABELS, 6)?;
    let mut labels: Vec<(Confidentiality, usize)> = Vec::with_capacity(labels_count);
    let mut label_table_bytes = 0;
    for _ in 0..labels_count {
        let (clauses, size): (Confidentiality, _) = input.policy()?;
        // Any join of input labels must fit in one observation field.
        label_table_bytes += size;
        if label_table_bytes > MAX_POLICY_BYTES {
            return Err(Error::Limit);
        }
        FactoredLabel::try_from(Label {
            confidentiality: clauses.clone(),
            integrity: Vec::new(),
        })
        .map_err(|_| Error::Label)?;
        labels.push((clauses, size));
    }
    let arity = entry.function().parameters.len();
    let count = input.count(MAX_LANES, arity * 2)?;
    if fuel * count as u64 > MAX_FUEL {
        return Err(Error::Limit);
    }

    let mut output = Writer::success();
    output.len(count)?;
    let mut label_budget = MAX_BATCH_LABEL_BYTES;
    for _ in 0..count {
        let arguments = (0..arity)
            .map(|_| {
                let value = input.scalar()?;
                let label = match input.byte()? {
                    0 => Vec::new(),
                    index => {
                        let (label, size) =
                            labels.get(usize::from(index - 1)).ok_or(Error::Label)?;
                        label_budget = label_budget.checked_sub(*size).ok_or(Error::Limit)?;
                        label.clone()
                    }
                };
                Ok(Labeled { value, label })
            })
            .collect::<Result<Vec<_>>>()?;
        let observation = interpret(&entry, &arguments, fuel, &ConfidentialityKernel).map_err(
            |error| match error {
                InterpretError::InvalidArguments => Error::Arguments,
                InterpretError::LabelJoin => Error::Label,
            },
        )?;
        match observation.result {
            Ok(result) => {
                output.byte(0)?;
                output.scalar(&result.value)?;
                output.policy(&result.label)?;
            }
            Err(fault) => {
                output.byte(1)?;
                let code = match &fault.value {
                    RunFault::FuelExhausted => 0,
                    RunFault::CallDepth => 1,
                    RunFault::IntegerOverflow => 2,
                    RunFault::StringLimit => 3,
                    RunFault::DivisionByZero => 4,
                    RunFault::FailedAssertion(_) => 5,
                };
                output.byte(code)?;
                if let RunFault::FailedAssertion(reason) = fault.value {
                    output.text(&reason)?;
                }
                output.policy(&fault.label)?;
            }
        }
        output.u64(observation.fuel.value)?;
        output.policy(&observation.fuel.label)?;
    }
    input.finish()?;
    Ok(output)
}
