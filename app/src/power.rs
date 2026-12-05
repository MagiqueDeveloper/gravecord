//! EcoQoS for the process while it is in the background: Windows runs a throttled process on its efficiency cores at
//! lower clocks. The official client sets it with `SetProcessInformation(ProcessPowerThrottling)` as its window state
//! changes. Here it is on while no window of the client is focused and nothing plays in real time: no voice connection
//! (the audio threads must never be throttled) and no video that can be seen or heard (`VideoHub::media_playing`).
//! Otherwise it is explicitly off, so Windows does not throttle a call on its own either.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Execution speed throttled (EcoQoS).
    Eco,
    /// Execution speed never throttled.
    Full,
}

/// The mode for the client's state.
pub(crate) fn mode(focused: bool, voice_connected: bool, video_playing: bool) -> Mode {
    if focused || voice_connected || video_playing {
        Mode::Full
    } else {
        Mode::Eco
    }
}

thread_local! {
    static APPLIED: std::cell::Cell<Option<Mode>> = const { std::cell::Cell::new(None) };
}

/// Applies `mode` to the process unless it already is. Called on the UI thread.
pub(crate) fn apply(mode: Mode) {
    #[cfg(feature = "capture")]
    if crate::perf::legacy("eco") {
        return;
    }
    if APPLIED.get() == Some(mode) {
        return;
    }
    if set(mode) {
        APPLIED.set(Some(mode));
    }
}

#[cfg(windows)]
fn set(mode: Mode) -> bool {
    use windows::Win32::System::Threading::{
        GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
        ProcessPowerThrottling, SetProcessInformation,
    };
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: match mode {
            Mode::Eco => PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            Mode::Full => 0,
        },
    };
    let result = unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            std::ptr::from_ref(&state).cast(),
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    };
    if let Err(error) = &result {
        tracing::debug!(?mode, %error, "power: EcoQoS failed");
    }
    result.is_ok()
}

#[cfg(not(windows))]
fn set(_mode: Mode) -> bool {
    true
}

/// The mode last applied and the process's throttling as Windows reports it, for the perf harness.
#[cfg_attr(not(feature = "capture"), allow(dead_code))]
pub(crate) fn describe() -> String {
    let applied = APPLIED.get();
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{
            GetCurrentProcess, GetProcessInformation, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling,
        };
        let mut state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ..Default::default()
        };
        let read = unsafe {
            GetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                std::ptr::from_mut(&mut state).cast(),
                std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            )
        };
        format!(
            "applied={applied:?} read_ok={} control_mask={} state_mask={}",
            read.is_ok(),
            state.ControlMask,
            state.StateMask
        )
    }
    #[cfg(not(windows))]
    format!("applied={applied:?}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_idle_background_client_is_throttled() {
        assert_eq!(mode(false, false, false), Mode::Eco);
        assert_eq!(mode(true, false, false), Mode::Full);
        // A call keeps its audio threads at full speed, focused or not.
        assert_eq!(mode(false, true, false), Mode::Full);
        assert_eq!(mode(false, false, true), Mode::Full);
    }
}
