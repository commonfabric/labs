//! The records of what a run has depended on so far.
//!
//! The engine changes them only through the functions here. `commonfabric/specs`
//! proves what each function does, and that a run which follows these steps shows
//! a viewer nothing that depends on data they may not read.

use crate::{KernelFault, LabelDictionary, LedBy, Observed, TimedLabel};

/// What a run has depended on so far.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RunLabels {
    /// What decided that the run came to this point. A test of a value adds
    /// what led to that value, and nothing takes it away again.
    branch: Observed,
    /// What the current instruction has read.
    operands: Observed,
    /// Everything that the run has read. It decides who may learn how much work
    /// the run did.
    work: Observed,
}

impl RunLabels {
    /// The records of a run that `branch` led to, such as the label of an event.
    pub fn new(branch: Observed) -> Self {
        Self {
            branch,
            operands: Observed::default(),
            work: Observed::default(),
        }
    }

    /// What decided that the run came to this point.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn branch(&self) -> &Observed {
        &self.branch
    }

    /// What the current instruction has read.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn operands(&self) -> &Observed {
        &self.operands
    }

    /// Everything that the run has read.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn work(&self) -> &Observed {
        &self.work
    }

    /// Starts the next instruction. It has read nothing yet.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn next(&mut self) {
        self.operands = Observed::default();
    }

    /// The run read a value that the instruction does not use.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn observe(
        &mut self,
        labels: &mut LabelDictionary,
        label: &TimedLabel,
    ) -> Result<(), KernelFault> {
        labels.depend(&mut self.work, label)
    }

    /// The instruction read a value.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn operand(
        &mut self,
        labels: &mut LabelDictionary,
        label: &TimedLabel,
    ) -> Result<(), KernelFault> {
        labels.depend(&mut self.work, label)?;
        labels.depend(&mut self.operands, label)
    }

    /// What led to the instruction, with its operands.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn led_by(&self, labels: &mut LabelDictionary) -> Result<Observed, KernelFault> {
        labels.combined(&self.branch, &self.operands)
    }

    /// The label of a value that the instruction computes (LABEL-108).
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn computed(&self, labels: &mut LabelDictionary) -> Result<TimedLabel, KernelFault> {
        let led_by = self.led_by(labels)?;
        Ok(labels.computed(&led_by))
    }

    /// The label of a value that the instruction passes on unchanged.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn passed(
        &self,
        labels: &mut LabelDictionary,
        value: &TimedLabel,
    ) -> Result<TimedLabel, KernelFault> {
        let led_by = self.led_by(labels)?;
        labels.passed_on(&[value], LedBy::Data(&led_by))
    }

    /// The label of a value that a block, a variable or a result receives. What
    /// else the instruction read did not lead to it.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn carried(
        &self,
        labels: &mut LabelDictionary,
        value: &TimedLabel,
    ) -> Result<TimedLabel, KernelFault> {
        labels.passed_on(&[value], LedBy::Data(&self.branch))
    }

    /// The instruction tests what it read. What the run does from here on
    /// depends on it.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn branch_on(&mut self, labels: &mut LabelDictionary) -> Result<(), KernelFault> {
        self.branch = self.led_by(labels)?;
        Ok(())
    }

    /// The instruction tested a value, and `label` is what led to it. It has the
    /// limits of `computed`, with the evidence of the value.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn branch_on_label(
        &mut self,
        labels: &mut LabelDictionary,
        label: &TimedLabel,
    ) -> Result<(), KernelFault> {
        self.branch = labels.observed(label)?;
        Ok(())
    }

    /// Ends the reading of values that the instruction only puts into a new
    /// container. `shape` is what it had read before. The label of each value
    /// stays on that value. It does not say how many there are, or where they
    /// are (LABEL-117).
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn put(&mut self, shape: Observed) {
        self.operands = shape;
    }

    /// Ends the reading of values that the instruction adds to a container. The
    /// container keeps only the certificates that they have too.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn added(
        &mut self,
        labels: &mut LabelDictionary,
        mut shape: Observed,
    ) -> Result<(), KernelFault> {
        if !shape.is_empty() {
            labels.certify_together(&mut shape, &self.operands)?;
            self.operands = shape;
        }
        Ok(())
    }

    /// Goes on from the records that an equal run had at this point.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn resume(&mut self, branch: &Observed, work: &Observed) {
        self.branch = branch.clone();
        self.work = work.clone();
    }
}
