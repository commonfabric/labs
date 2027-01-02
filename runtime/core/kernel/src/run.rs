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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Atom, IntegrityAtom, Label};

    fn private(labels: &mut LabelDictionary, person: &str) -> TimedLabel {
        let atom = Atom::User(person.into());
        let label = Label {
            confidentiality: vec![vec![atom]],
            integrity: vec![],
        };
        labels.intern(label).unwrap()
    }

    fn certified(labels: &mut LabelDictionary, policies: &[&str]) -> TimedLabel {
        let certificate = |name: &&str| IntegrityAtom::PolicyCertified {
            policy_id: (*name).into(),
            enforcer: None,
        };
        let label = Label {
            confidentiality: vec![],
            integrity: policies.iter().map(certificate).collect(),
        };
        labels.intern(label).unwrap()
    }

    #[test]
    fn a_result_has_the_readers_of_what_led_to_it() {
        let labels = &mut LabelDictionary::new();
        let [tested, used, read, value] =
            ["tested", "used", "read", "value"].map(|person| private(labels, person));
        let both = labels.join_ids(&tested, &used).unwrap();

        let mut run = RunLabels::new(labels.observed(&tested).unwrap());
        run.operand(labels, &used).unwrap();
        run.observe(labels, &read).unwrap();
        assert_eq!(run.computed(labels), Ok(both.clone()));
        assert_eq!(run.passed(labels, &value), labels.join_ids(&both, &value));
        assert_eq!(
            run.carried(labels, &value),
            labels.join_ids(&tested, &value)
        );
        assert_eq!(
            labels.computed(run.work()),
            labels.join_ids(&used, &read).unwrap()
        );

        // The next instruction depends on `used` only after a test of it.
        let mut next = run.clone();
        next.next();
        assert!(next.operands().is_empty());
        assert_eq!(next.computed(labels), Ok(tested));
        run.branch_on(labels).unwrap();
        run.next();
        assert_eq!(run.computed(labels), Ok(both));
        assert_eq!(run.work(), next.work());
    }

    #[test]
    fn a_tested_value_keeps_its_certificates() {
        let labels = &mut LabelDictionary::new();
        let certificate = certified(labels, &["checked"]);
        let public = labels.public();
        let mut run = RunLabels::new(labels.observed(&certificate).unwrap());
        run.operand(labels, &public).unwrap();
        run.branch_on_label(labels, &certificate).unwrap();
        run.next();
        assert_eq!(run.computed(labels), Ok(certificate));
    }

    #[test]
    fn a_container_does_not_get_the_readers_of_the_values_in_it() {
        let labels = &mut LabelDictionary::new();
        let certificates = certified(labels, &["first", "second"]);
        let value = certified(labels, &["second", "third"]);
        let value = labels.join_ids(&value, &value).unwrap();
        let person = private(labels, "alice");
        let value = labels.observe(&value, &person).unwrap();

        let mut run = RunLabels::default();
        run.operand(labels, &certificates).unwrap();
        let shape = run.operands().clone();
        run.operand(labels, &value).unwrap();
        let read = run.clone();
        run.put(shape.clone());
        assert_eq!(run.computed(labels), Ok(certificates.clone()));

        // A value that is added takes away the certificates that it lacks.
        let mut run = read.clone();
        run.added(labels, shape).unwrap();
        let second = certified(labels, &["second"]);
        assert_eq!(run.computed(labels), Ok(second));

        // A container that depends on nothing else has the label of the value.
        let mut run = read;
        let operands = run.operands().clone();
        run.added(labels, Observed::default()).unwrap();
        assert_eq!(*run.operands(), operands);
    }

    #[test]
    fn a_resumed_run_depends_on_what_the_earlier_one_did() {
        let labels = &mut LabelDictionary::new();
        let [tested, used] = ["tested", "used"].map(|person| private(labels, person));
        let mut earlier = RunLabels::new(labels.observed(&tested).unwrap());
        earlier.operand(labels, &used).unwrap();
        let mut run = RunLabels::default();
        run.resume(earlier.branch(), earlier.work());
        assert_eq!(run.branch(), earlier.branch());
        assert_eq!(run.work(), earlier.work());
        assert_eq!(run.computed(labels), Ok(tested));
    }

    #[test]
    fn what_a_handle_leads_to_has_the_readers_of_both() {
        let labels = &mut LabelDictionary::new();
        let [handle, value] = ["handle", "value"].map(|person| private(labels, person));
        let both = labels.join_ids(&handle, &value).unwrap();
        assert_eq!(labels.passed_through(&value, &handle), Ok(both.clone()));
        let led_by = labels.observed(&handle).unwrap();
        assert_eq!(labels.joined_by(&value, &led_by), Ok(both));
        let nothing = Observed::default();
        assert_eq!(labels.joined_by(&value, &nothing), Ok(value));
    }
}
