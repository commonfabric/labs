//! Scoped, value-free diagnostics for trusted executor callers.

use super::ir::{HoleId, PlanHash, SinkClass, TemplateId, ViewId};
use crate::Refusal;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
};

/// Only static coordinates and fixed categories can enter a diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    SinkCheck {
        sink: SinkKind,
        view: ViewId,
        template: TemplateId,
        hole: HoleId,
    },
    /// An element hands out that it is there, and a label of what decided that
    /// does not admit everyone.
    PlaceCheck {
        template: TemplateId,
    },
    Clearance,
    Policy,
    Integrity,
    ChildInput,
}

/// Sink categories omit policy expressions and property names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SinkKind {
    Text,
    Attribute,
    Url,
    Style,
    Trusted,
    Property,
    Editor,
}

impl From<&SinkClass> for SinkKind {
    fn from(sink: &SinkClass) -> Self {
        match sink {
            SinkClass::Text | SinkClass::Title => Self::Text,
            SinkClass::Attribute => Self::Attribute,
            SinkClass::InsideLink
            | SinkClass::OutsideLink
            | SinkClass::Url
            | SinkClass::BlobSource => Self::Url,
            SinkClass::Style => Self::Style,
            SinkClass::Trusted { .. } => Self::Trusted,
            SinkClass::ComponentProperty { .. } => Self::Property,
        }
    }
}

/// A component and one of its properties, as a template names them.
pub type ComponentProperty = (String, String);
type Withheld = BTreeSet<(PlanHash, ComponentProperty)>;

thread_local! {
    static FIRST: Cell<Option<Option<Cause>>> = const { Cell::new(None) };
    static WITHHELD: RefCell<Option<Withheld>> = const { RefCell::new(None) };
}

/// Collects the first denied check within one synchronous operation, including
/// checks that redact a field. Keep this evidence inside the trusted host.
pub fn diagnose<T>(run: impl FnOnce() -> T) -> (T, Option<Cause>) {
    struct Restore(Option<Option<Cause>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            FIRST.set(self.0);
        }
    }
    let _scope = Restore(FIRST.replace(Some(None)));
    (run(), FIRST.get().flatten())
}

/// Collects the component properties that did not get their value within one
/// synchronous operation, for the log of the trusted host.
pub fn withheld_properties<T>(run: impl FnOnce() -> T) -> (T, Withheld) {
    struct Restore(Option<Withheld>);
    impl Drop for Restore {
        fn drop(&mut self) {
            WITHHELD.set(self.0.take());
        }
    }
    let _scope = Restore(WITHHELD.replace(Some(BTreeSet::new())));
    (run(), WITHHELD.take().unwrap_or_default())
}

/// Reports a component property that does not get its value. Finds its name only
/// if somebody collects them.
pub(crate) fn withhold_property(plan: PlanHash, name: impl FnOnce() -> Option<ComponentProperty>) {
    WITHHELD.with_borrow_mut(|withheld| {
        if let Some(withheld) = withheld {
            withheld.extend(name().map(|property| (plan, property)));
        }
    });
}

impl Cause {
    pub(crate) fn refused(self) -> Refusal {
        if FIRST.get() == Some(None) {
            FIRST.set(Some(Some(self)));
        }
        Refusal::Refused
    }
}
