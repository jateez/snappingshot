//! Opt-in timing trace: set `SNAPPINGSHOT_TRACE=1` to print milestones to stderr.
//! Disabled cost is one relaxed atomic load per call site.

use std::{
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

static START: OnceLock<Instant> = OnceLock::new();
static ENABLED: AtomicBool = AtomicBool::new(false);

pub fn init() {
    START.get_or_init(Instant::now);
    ENABLED.store(std::env::var_os("SNAPPINGSHOT_TRACE").is_some(), Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn mark(what: impl std::fmt::Display) {
    if enabled() {
        let ms = START.get().map_or(0.0, |s| s.elapsed().as_secs_f64() * 1000.0);
        eprintln!("[{ms:8.1} ms] {what}");
    }
}
