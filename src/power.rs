use crate::config::AwakeMode;

/// Manages the OS-level wake lock to prevent sleep, standby, and (optionally) display dimming.
///
/// On Windows, this uses `SetThreadExecutionState`, which is per-thread and does not modify
/// permanent Windows power plan settings. Releasing the lock or exiting the process restores
/// normal power management automatically.
#[cfg_attr(not(windows), allow(dead_code))]
pub struct PowerGuard {
    active: bool,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl PowerGuard {
    pub fn new() -> Self {
        Self { active: false }
    }

    /// Applies the desired keep-awake state to the operating system.
    pub fn apply(&mut self, active: bool, mode: AwakeMode) {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Power::{
                SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
            };

            let flags = if active {
                match mode {
                    AwakeMode::Display => ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED,
                    AwakeMode::System => ES_CONTINUOUS | ES_SYSTEM_REQUIRED,
                }
            } else {
                ES_CONTINUOUS
            };

            unsafe {
                SetThreadExecutionState(flags);
            }
        }

        #[cfg(not(windows))]
        {
            let _ = mode;
        }

        self.active = active;
    }

    /// Explicitly releases any active wake lock.
    pub fn release(&mut self) {
        if self.active {
            self.apply(false, AwakeMode::System);
        }
    }
}

impl Default for PowerGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for PowerGuard {
    fn drop(&mut self) {
        self.release();
    }
}
