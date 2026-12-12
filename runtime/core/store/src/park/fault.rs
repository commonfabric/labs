//! Fault controls compiled only into the store's unit-test executable.

use std::{
    cell::Cell,
    io::{self, Read, Write},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::binding::{Error, Result};

thread_local! {
    static FAILED_WAKE: Cell<Option<&'static str>> = const { Cell::new(None) };
    static RESERVATION: Cell<bool> = const { Cell::new(false) };
}

pub(crate) const READY: &str = "At store crash point";

pub(crate) fn fail_wake(step: &'static str) {
    FAILED_WAKE.set(Some(step));
}

pub(crate) fn wake(step: &'static str) -> Result<()> {
    if FAILED_WAKE.get() == Some(step) {
        FAILED_WAKE.set(None);
        return Err(Error::Format(step));
    }
    Ok(())
}

static ARMED: AtomicBool = AtomicBool::new(false);

pub(crate) fn arm() {
    ARMED.store(true, Ordering::Relaxed);
}

pub(crate) fn selected(point: &str) -> bool {
    if !ARMED.load(Ordering::Relaxed) {
        return false;
    }
    static POINT: OnceLock<Option<String>> = OnceLock::new();
    POINT
        .get_or_init(|| std::env::var("CF_STORE_CRASH_POINT").ok())
        .as_deref()
        == Some(point)
}

pub(crate) fn reservation() {
    RESERVATION.set(true);
}

pub(crate) fn before_commit() {
    if RESERVATION.replace(false) {
        crash("before reservation commit");
    }
    crash("before batch commit");
}

pub(crate) fn crash(point: &str) {
    if selected(point) {
        pause_at_crash();
    }
}

fn pause_at_crash() -> ! {
    {
        let mut stdout = io::stdout().lock();
        writeln!(stdout, "{READY}").unwrap();
        stdout.flush().unwrap();
    }
    io::stdin().read_exact(&mut [0]).unwrap();
    panic!("Crash parent wrote to the control pipe");
}
