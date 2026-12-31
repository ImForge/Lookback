use windows::Win32::{
    Media::{TIMERR_NOERROR, timeBeginPeriod, timeEndPeriod},
    System::Threading::{
        GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
        ProcessPowerThrottling, SetProcessInformation,
    },
};

const PERIOD_MS: u32 = 1;

/// Makes waiting precise for as long as this exists.
///
/// Windows normally wakes waiting programs in steps of 15.6 ms, to save power.
/// A frame at 60 per second lasts 16.7 ms, so an encoder that waits for two
/// such steps only manages half the frames.
pub struct PreciseTimers {
    active: bool,
}

impl PreciseTimers {
    pub fn start() -> Self {
        // Windows 11 ignores the request for programs without a visible window,
        // unless they say that they mean it. Windows 10 does not know this
        // setting, and does not need it, so an error is fine.
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
            StateMask: 0,
        };
        // SAFETY: the pointer and size describe `state`, which has the type
        // that this kind of information needs.
        let active = unsafe {
            let _ = SetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                (&raw const state).cast(),
                size_of_val(&state) as u32,
            );
            timeBeginPeriod(PERIOD_MS) == TIMERR_NOERROR
        };
        if !active {
            tracing::warn!("no precise timers, so frames may be skipped");
        }
        Self { active }
    }
}

impl Drop for PreciseTimers {
    fn drop(&mut self) {
        if self.active {
            // SAFETY: this undoes the successful call in `start`.
            unsafe { timeEndPeriod(PERIOD_MS) };
        }
    }
}
