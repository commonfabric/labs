//! Verified recomputation, event admission, subscription delivery, and browser prediction.

#![forbid(unsafe_code)]

#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod across;
pub mod availability;
pub mod cfc;
pub mod client;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod demand;
pub mod eval;
#[cfg(not(target_arch = "wasm32"))]
pub mod firing;
mod footprint;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod instances;
pub mod issues;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod kept;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod label_test;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod members;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod pattern_refs;
pub mod render;
#[cfg(not(target_arch = "wasm32"))]
pub mod requests;
#[cfg(not(target_arch = "wasm32"))]
pub mod roles;
pub mod runtime;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod scalar;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod sources;
pub mod streams;
pub mod subs;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod wish;

pub use crate::runtime::{Datum, Reference, Row, RowKey, Value, World};
use commonfabric_core_ir::plan::PlanTable;
pub use commonfabric_core_verify::{InstalledPlan, VerifiedPlan};

/// The executor could not complete a check.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Internal {
    Kernel(commonfabric_core_kernel::KernelFault),
    Missing(&'static str),
}

/// The outcome of an executor boundary. Only a kernel decision can carry a denial.
#[derive(Debug, Eq, PartialEq)]
pub enum Refusal {
    Denied(commonfabric_core_kernel::Denied),
    /// A decision the machine already attached to a fault observation.
    #[cfg(not(target_arch = "wasm32"))]
    Observed(Box<commonfabric_core_store::schema::outcome::Reason>),
    Fault(Internal),
    InvalidInput,
    Limit,
    Missing,
    Evidence,
    Unsupported,
    Unavailable,
    Handler,
}

impl From<commonfabric_core_kernel::KernelFault> for Refusal {
    fn from(fault: commonfabric_core_kernel::KernelFault) -> Self {
        Self::Fault(Internal::Kernel(fault))
    }
}

impl Refusal {
    /// A cached view can stay withheld. Its denial belongs to the original
    /// check and cannot supply the reason for a new invocation.
    pub fn withheld(&self) -> Self {
        match self {
            Self::Denied(_) | Self::Unavailable => Self::Unavailable,
            #[cfg(not(target_arch = "wasm32"))]
            Self::Observed(_) => Self::Unavailable,
            Self::Fault(cause) => Self::Fault(*cause),
            Self::Limit => Self::Limit,
            Self::InvalidInput => Self::InvalidInput,
            Self::Evidence => Self::Evidence,
            Self::Missing => Self::Missing,
            Self::Handler => Self::Handler,
            Self::Unsupported => Self::Unsupported,
        }
    }

    pub fn fault(part: &'static str) -> Self {
        Self::Fault(Internal::Missing(part))
    }

    pub fn checked(access: commonfabric_core_kernel::Access) -> Result<(), Self> {
        match access {
            commonfabric_core_kernel::Access::Allowed => Ok(()),
            commonfabric_core_kernel::Access::Refused(denied) => Err(Self::Denied(denied)),
        }
    }
}

// Only lookup and first occurrence matter. Never enumerate these tables
// to determine output order or charge execution fuel.
commonfabric_core_oplib::select_build! {
    browser {
        use commonfabric_core_ir::plan::{PlanMap as Index, PlanSet as Seen};

        /// Reuses the owned batch as the backing storage for a flat table.
        fn table<K: Ord, V>(entries: Vec<(K, V)>) -> PlanTable<K, V> {
            PlanTable::from_entries(entries)
        }

        fn positions<K>(_capacity: usize) -> Index<K, usize> {
            Index::new()
        }

        #[inline(never)]
        fn position<K: Ord>(positions: &mut Index<K, usize>, key: K, next: usize) -> usize {
            if let Some(&previous) = positions.get(&key) {
                return previous;
            }
            positions.insert(key, next);
            next
        }
    }
    full {
        use std::collections::{HashMap as Index, HashSet as Seen};

        fn table<K: Ord, V>(entries: Vec<(K, V)>) -> PlanTable<K, V> {
            entries.into_iter().collect()
        }

        fn positions<K>(capacity: usize) -> Index<K, usize> {
            Index::with_capacity(capacity)
        }

        fn position<K: Eq + std::hash::Hash>(
            positions: &mut Index<K, usize>,
            key: K,
            next: usize,
        ) -> usize {
            *positions.entry(key).or_insert(next)
        }
    }
}

type Positions = Index<commonfabric_core_ir::identity::Id, usize>;

/// Look up a unique row in the previous window. Stable positions need no
/// index. On a move, sort the index in bulk for the browser's flat table.
fn previous_position<T>(
    rows: &[T],
    positions: &mut Option<PlanTable<commonfabric_core_ir::identity::Id, usize>>,
    at: usize,
    key: commonfabric_core_ir::identity::Id,
    id: fn(&T) -> commonfabric_core_ir::identity::Id,
) -> Option<usize> {
    if rows.get(at).is_some_and(|row| id(row) == key) {
        return Some(at);
    }
    let index = positions.get_or_insert_with(|| {
        table(
            rows.iter()
                .enumerate()
                .map(|(i, row)| (id(row), i))
                .collect(),
        )
    });
    index.get(&key).copied()
}

/// Converts bounded inputs in order, stopping at the first failure.
/// A direct loop avoids specializing the fallible iterator adapters for
/// every pair of value representations in the browser module.
fn try_map<I: IntoIterator, T, E>(
    items: I,
    mut convert: impl FnMut(I::Item) -> Result<T, E>,
) -> Result<Vec<T>, E> {
    let items = items.into_iter();
    let mut output = Vec::with_capacity(items.size_hint().0);
    for item in items {
        output.push(convert(item)?);
    }
    Ok(output)
}

/// Collects one output per input without the iterator specialization
/// for each destination vector.
fn map_vec<I: IntoIterator, T>(items: I, mut convert: impl FnMut(I::Item) -> T) -> Vec<T> {
    let items = items.into_iter();
    let mut output = Vec::with_capacity(items.size_hint().0);
    for item in items {
        output.push(convert(item));
    }
    output
}

/// Returns a stable permutation, charging each pass before its first
/// comparison. Both the charge and comparison order are observable.
fn merge_order<C, E>(
    context: &mut C,
    len: usize,
    charge: fn(&mut C, usize) -> Result<(), E>,
    mut after: impl FnMut(&mut C, usize, usize) -> Result<bool, E>,
) -> Result<Vec<usize>, E> {
    let mut order: Vec<_> = (0..len).collect();
    let mut scratch = Vec::with_capacity(len);
    let mut width = 1;
    while width < len {
        charge(context, len)?;
        scratch.clear();
        for pair in order.chunks(width * 2) {
            let (mut left, mut right) = pair.split_at(width.min(pair.len()));
            while let (Some(&a), Some(&b)) = (left.first(), right.first()) {
                if after(context, a, b)? {
                    scratch.push(b);
                    right = &right[1..];
                } else {
                    scratch.push(a);
                    left = &left[1..];
                }
            }
            scratch.extend_from_slice(left);
            scratch.extend_from_slice(right);
        }
        std::mem::swap(&mut order, &mut scratch);
        width *= 2;
    }
    Ok(order)
}

pub mod effects;
#[cfg(not(target_arch = "wasm32"))]
pub mod outbox;

#[cfg(test)]
extern crate self as commonfabric_core_exec;

#[cfg(test)]
#[path = "../../tests/browser/fixture.rs"]
mod browser_fixture;

#[cfg(test)]
#[path = "../../tests/recompute/mod.rs"]
mod recompute;

pub mod mirror;
pub mod remote;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod space_instance;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod upgrade;
