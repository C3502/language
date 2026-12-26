//! Monotonic timing helpers for cooperative scheduling in native hosts.

use std::thread;
use std::time::{Duration, Instant};

/// A process-local monotonic clock origin.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    origin: Instant,
}

impl Clock {
    #[must_use]
    pub fn start() -> Self {
        Self {
            origin: Instant::now(),
        }
    }

    #[must_use]
    pub fn elapsed(&self) -> Duration {
        self.origin.elapsed()
    }

    #[must_use]
    pub fn elapsed_ms(&self) -> u64 {
        self.elapsed().as_millis().try_into().unwrap_or(u64::MAX)
    }
}

/// Returns the number of monotonic milliseconds since the lazily-created origin.
pub fn now_ms() -> u64 {
    static CLOCK: std::sync::OnceLock<Clock> = std::sync::OnceLock::new();
    CLOCK.get_or_init(Clock::start).elapsed_ms()
}

/// Sleeps for a non-negative number of milliseconds.
pub fn sleep_ms(milliseconds: u64) {
    thread::sleep(Duration::from_millis(milliseconds));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_is_monotonic_and_reports_elapsed_millis() {
        let clock = Clock::start();
        sleep_ms(2);
        assert!(clock.elapsed_ms() >= 1);
        assert!(now_ms() <= now_ms());
    }
}
