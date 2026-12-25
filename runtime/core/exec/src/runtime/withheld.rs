//! References a handler can hold while their fields stay unreadable.

use std::{cell::Cell, rc::Rc};

use commonfabric_core_ir::{
    identity::Id,
    plan::{ExportFieldId, InputId, InterfaceId, ParameterId, PlanTable, QueryId},
};

/// The space whose instance declares a withheld member.
pub type Source = [u8; 32];

/// Members whose values nothing confirms at commit. Reading one refuses the
/// read and records its space. The host then reports that space as
/// unavailable, because a refusal in the receipt would spend the event.
///
/// Clones share the recorded read. An evaluation can read from a copy of the
/// world that the host gave it.
#[derive(Clone, Default)]
pub struct Withheld {
    instances: PlanTable<Id, Source>,
    members: PlanTable<(Id, InterfaceId, Option<ExportFieldId>), Source>,
    inputs: PlanTable<InputId, Source>,
    parameters: PlanTable<(QueryId, ParameterId), Source>,
    read: Rc<Cell<Option<Source>>>,
}

impl Withheld {
    /// Withholds every member of `instance`.
    pub fn instance(&mut self, instance: Id, source: Source) {
        self.instances.insert(instance, source);
    }

    /// Withholds one member of an instance whose other members are readable.
    pub fn member(&mut self, member: (Id, InterfaceId, Option<ExportFieldId>), source: Source) {
        self.members.insert(member, source);
    }

    /// Withholds an input that the host binds from a withheld member.
    pub fn input(&mut self, input: InputId, source: Source) {
        self.inputs.insert(input, source);
    }

    /// Withholds a query argument that the host binds from a withheld member.
    pub fn parameter(&mut self, parameter: (QueryId, ParameterId), source: Source) {
        self.parameters.insert(parameter, source);
    }

    /// Returns what a mounted child inherits. Its plan numbers its own
    /// inputs and queries.
    pub fn mounted(&self) -> Self {
        Self {
            inputs: Default::default(),
            parameters: Default::default(),
            ..self.clone()
        }
    }

    /// Whether nothing is withheld.
    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
            && self.members.is_empty()
            && self.inputs.is_empty()
            && self.parameters.is_empty()
    }

    /// Whether every member of `instance` is withheld.
    pub fn withholds(&self, instance: &Id) -> bool {
        self.withheld_by(instance).is_some()
    }

    /// Returns the space that withholds every member of `instance`.
    pub fn withheld_by(&self, instance: &Id) -> Option<Source> {
        self.instances.get(instance).copied()
    }

    /// Returns the space that withholds `member`, without reading it.
    pub fn source(&self, member: &(Id, InterfaceId, Option<ExportFieldId>)) -> Option<Source> {
        self.withheld_by(&member.0)
            .or_else(|| self.members.get(member).copied())
    }

    /// Records a read of `member` if it is withheld.
    pub fn read_member(&self, member: &(Id, InterfaceId, Option<ExportFieldId>)) {
        self.record(self.source(member));
    }

    /// Records a read of something other than a member of `instance`, such as
    /// its roster, if the whole instance is withheld.
    pub fn read_instance(&self, instance: &Id) {
        self.record(self.withheld_by(instance));
    }

    /// Records a read of `input` if it is withheld.
    pub fn read_input(&self, input: &InputId) {
        self.record(self.inputs.get(input).copied());
    }

    /// Records a read of a query argument if it is withheld.
    pub fn read_parameter(&self, parameter: &(QueryId, ParameterId)) {
        self.record(self.parameters.get(parameter).copied());
    }

    /// Carries over the read that a provider's own evaluation recorded.
    pub fn record(&self, source: Option<Source>) {
        if self.read.get().is_none() {
            self.read.set(source);
        }
    }

    /// Returns the space of the first withheld read, if any took place.
    pub fn read(&self) -> Option<Source> {
        self.read.get()
    }

    /// Returns what [`Self::read`] does, and starts to record anew.
    pub fn take_read(&self) -> Option<Source> {
        self.read.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_read_of_a_withheld_member_names_its_space() {
        let (held, open) = (Id::from_bytes([1; 32]), Id::from_bytes([2; 32]));
        let title = |id| (id, InterfaceId(1), Some(ExportFieldId(1)));
        let mut withheld = Withheld::default();
        withheld.instance(held, [7; 32]);
        withheld.member(title(open), [8; 32]);
        withheld.read_member(&(open, InterfaceId(1), Some(ExportFieldId(2))));
        withheld.read_instance(&open);
        assert_eq!(withheld.source(&title(held)), Some([7; 32]));
        assert_eq!(withheld.read(), None);

        withheld.clone().read_member(&title(open));
        withheld.read_member(&title(held));
        assert_eq!(withheld.read(), Some([8; 32]));
        assert_eq!(withheld.take_read(), Some([8; 32]));
        assert_eq!(withheld.read(), None);
    }
}
