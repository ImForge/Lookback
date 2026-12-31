use std::time::{Duration, Instant};

/// The one clock that times both picture and sound, starting at zero.
///
/// If each had its own clock, they would slowly drift apart.
#[derive(Clone, Copy)]
pub struct Clock {
    start: Instant,
    /// The same moment on the clock that Windows stamps sound with.
    system_start: Duration,
}

impl Clock {
    pub fn start() -> Self {
        Self {
            start: Instant::now(),
            system_start: lookback_audio::system_time(),
        }
    }

    pub fn now(&self) -> Duration {
        self.start.elapsed()
    }

    pub fn sleep_until(&self, time: Duration) {
        std::thread::sleep(time.saturating_sub(self.now()));
    }

    /// Converts a system time, or `None` if it was before the start.
    pub fn at_system_time(&self, time: Duration) -> Option<Duration> {
        time.checked_sub(self.system_start)
    }
}
