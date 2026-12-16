//! The agent harness's binary: its commands, the control protocol, and the
//! wiring of the loop, the store, the model gateway, and the tool providers
//! (module 28 of the compiled row runtime's specification).
//!
//! [`service`] holds the sessions of one store, and every command that opens
//! a session goes through it. [`connection`] speaks the control protocol
//! over any stream of bytes: a Unix socket, standard input and output, or
//! the pipe inside the process that `run` uses (RUN-1). `README.md` states
//! the harness's home, its configuration, and the bounds of a connection.

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

// No release can hold a defect or a fault: a build without debug
// assertions does not compile with the feature (HTEST-8).
#[cfg(all(feature = "faults", not(debug_assertions)))]
compile_error!("the feature `faults` is for builds with debug assertions, and no release has it");

pub mod commands;
pub mod configuration;
pub mod connection;
mod console;
pub mod describe;
pub mod export;
#[cfg(feature = "faults")]
pub mod faults;
pub mod home;
mod hub;
mod inline;
pub mod private;
mod run;
pub mod service;
mod sign_in;
pub mod socket;
pub mod surfaces;
mod unread;
mod wiring;
mod worker;
