//! What the kernel says when a label or its evidence forbids something. Only the
//! checks below create a [`Denied`], so whoever holds one knows that the kernel
//! decided, and not a role, a limit or a missing part of the host.

use crate::{Clearance, KernelFault, LabelDictionary, LabelId, TimedLabel};

/// What was missing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Check {
    /// The person may not read the value.
    Readers,

    /// Somebody who can read the field may not read the value.
    Writers,

    /// The value has no evidence that meets the declared requirement.
    Integrity,
}

/// A decision of the kernel against one value. It has no public constructor and
/// cannot be copied, so one decision gives one refusal.
#[derive(Debug, Eq, PartialEq)]
pub struct Denied {
    check: Check,
    value: LabelId,
    required: Option<LabelId>,
}

impl Denied {
    pub fn check(&self) -> Check {
        self.check
    }

    /// The label of the value. It can name people, so it goes only to somebody
    /// who may read the value.
    pub fn value(&self) -> LabelId {
        self.value
    }

    /// The label that the field declares, for a write.
    pub fn required(&self) -> Option<LabelId> {
        self.required
    }
}

/// The answer of a check.
#[derive(Debug, Eq, PartialEq)]
#[must_use]
pub enum Access {
    Allowed,
    Refused(Denied),
}

/// A fault says that the kernel could not decide. It is not a refusal.
pub type Checked = Result<Access, KernelFault>;

impl LabelDictionary {
    /// Decides whether this person may read the value. A clearance can also
    /// require evidence. The refusal names that only if the person could read
    /// the value without the requirement.
    pub fn check_read(&mut self, who: &Clearance, value: &TimedLabel) -> Checked {
        if self.can_access_id(who, value)? {
            return Ok(Access::Allowed);
        }
        let readable = self.can_access_id(&who.requiring(&[]), value)?;
        let check = if readable {
            Check::Integrity
        } else {
            Check::Readers
        };
        Ok(refused(check, value, None))
    }

    /// Decides whether everybody who can read the field may read the value.
    pub fn check_write(&mut self, value: &TimedLabel, field: &TimedLabel) -> Checked {
        if self.can_write_ids(value, field)? {
            return Ok(Access::Allowed);
        }
        Ok(refused(Check::Writers, value, Some(field)))
    }

    /// Decides whether the value has the evidence that `floor` requires. It does
    /// not decide whether anybody may read the value.
    pub fn check_evidence(&mut self, floor: &Clearance, value: &TimedLabel) -> Checked {
        if self.satisfies_integrity_id(floor, value)? {
            return Ok(Access::Allowed);
        }
        Ok(refused(Check::Integrity, value, None))
    }
}

fn refused(check: Check, value: &TimedLabel, required: Option<&TimedLabel>) -> Access {
    Access::Refused(Denied {
        check,
        value: value.class_id(),
        required: required.map(TimedLabel::class_id),
    })
}
