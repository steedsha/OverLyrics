//! Rate-limited Windows process memory compaction and working-set trimming.
//!
//! Calls `HeapCompact(GetProcessHeap(), 0)` and `SetProcessWorkingSetSizeEx(-1, -1)`
//! on a low-overhead background thread ONLY when entering sustained deep-idle or
//! hidden states, gated by a 60-second cooldown so active playback and UI animations
//! never suffer page-fault stalls.

#![allow(unsafe_code)]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Minimum interval between OS working-set trim requests.
pub const DEFAULT_TRIM_COOLDOWN_MS: u64 = 60_000;

static LAST_TRIM_MS: AtomicU64 = AtomicU64::new(0);
static TRIM_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static MONO_EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

fn mono_now_ms() -> u64 {
    let start = MONO_EPOCH.get_or_init(Instant::now);
    // Add 1 so 0 remains the "never trimmed" sentinel.
    start.elapsed().as_millis().min(u64::MAX as u128 - 1) as u64 + 1
}

/// Atomically claims a trim slot if at least `cooldown_ms` has elapsed since `last_ms`.
pub fn try_claim_trim_slot(last_ms: &AtomicU64, now_ms: u64, cooldown_ms: u64) -> bool {
    let mut cur = last_ms.load(Ordering::Acquire);
    loop {
        if cur != 0 && now_ms.saturating_sub(cur) < cooldown_ms {
            return false;
        }
        match last_ms.compare_exchange_weak(cur, now_ms, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return true,
            Err(observed) => cur = observed,
        }
    }
}

/// Schedules a non-blocking, cooldown-gated OS heap compaction & working-set trim.
/// Returns `true` if a trim job was spawned, `false` if skipped due to cooldown or in-flight work.
pub fn request_process_working_set_trim(cooldown: Duration) -> bool {
    let cooldown_ms = cooldown.as_millis().min(u64::MAX as u128) as u64;
    let now = mono_now_ms();
    if !try_claim_trim_slot(&LAST_TRIM_MS, now, cooldown_ms) {
        return false;
    }
    if TRIM_IN_FLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return false;
    }
    let spawned = std::thread::Builder::new()
        .name("oly-mem-trim".into())
        .spawn(|| {
            struct Guard;
            impl Drop for Guard {
                fn drop(&mut self) {
                    TRIM_IN_FLIGHT.store(false, Ordering::Release);
                }
            }
            let _guard = Guard;
            perform_trim_now();
        });
    if spawned.is_err() {
        TRIM_IN_FLIGHT.store(false, Ordering::Release);
        return false;
    }
    true
}

#[cfg(windows)]
fn perform_trim_now() {
    use windows::Win32::System::Memory::{
        GetProcessHeap, HEAP_FLAGS, HeapCompact, SETPROCESSWORKINGSETSIZEEX_FLAGS,
        SetProcessWorkingSetSizeEx,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;

    unsafe {
        if let Ok(heap) = GetProcessHeap() {
            let _ = HeapCompact(heap, HEAP_FLAGS(0));
        }
        let proc = GetCurrentProcess();
        let _ = SetProcessWorkingSetSizeEx(
            proc,
            usize::MAX,
            usize::MAX,
            SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
        );
    }
}

#[cfg(not(windows))]
fn perform_trim_now() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cooldown_gate_rate_limits_trim_slots() {
        let last = AtomicU64::new(0);
        assert!(try_claim_trim_slot(&last, 1_000, 60_000));
        assert!(!try_claim_trim_slot(&last, 1_000, 60_000));
        assert!(!try_claim_trim_slot(&last, 60_999, 60_000));
        assert!(try_claim_trim_slot(&last, 61_000, 60_000));
        assert!(!try_claim_trim_slot(&last, 100_000, 60_000));
        assert!(try_claim_trim_slot(&last, 121_000, 60_000));
    }
}
