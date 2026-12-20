//! Shared support for end-to-end gesture tests.

mod bundle;
pub mod driver;
#[allow(dead_code)]
#[path = "../../../tests/browser/fixture.rs"]
mod fixture;
pub mod gesture;
#[allow(dead_code)]
mod socket;

#[allow(dead_code)]
mod installed;
