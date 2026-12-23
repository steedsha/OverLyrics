//! Lightweight WASAPI loopback monitor for low-frequency bass-envelope reactivity.
//!
//! Runs on a background thread, isolates sub-150 Hz energy with a 1-pole
//! low-pass filter, and publishes a smoothed 0..1 breathing envelope via an
//! atomic float. Fails gracefully to 0.0 if no audio device is available.

#![allow(unsafe_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE, eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::core::GUID;

// KSDATAFORMAT_SUBTYPE_PCM: {00000001-0000-0010-8000-00aa00389b71}
const SUBTYPE_PCM: GUID = GUID::from_values(
    0x0000_0001,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
);
// KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: {00000003-0000-0010-8000-00aa00389b71}
const SUBTYPE_IEEE_FLOAT: GUID = GUID::from_values(
    0x0000_0003,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SampleFormat {
    Float32,
    Pcm16,
    Pcm32,
    Unsupported,
}

fn classify_mix_format(
    format_tag: u16,
    bits_per_sample: u16,
    sub_format: Option<GUID>,
) -> SampleFormat {
    match (format_tag, bits_per_sample) {
        (3, 32) => SampleFormat::Float32,
        (1, 16) => SampleFormat::Pcm16,
        (1, 32) => SampleFormat::Pcm32,
        (0xFFFE, 32) => match sub_format {
            Some(g) if g == SUBTYPE_IEEE_FLOAT => SampleFormat::Float32,
            Some(g) if g == SUBTYPE_PCM => SampleFormat::Pcm32,
            _ => SampleFormat::Unsupported,
        },
        (0xFFFE, 16) => match sub_format {
            Some(g) if g == SUBTYPE_PCM => SampleFormat::Pcm16,
            _ => SampleFormat::Unsupported,
        },
        _ => SampleFormat::Unsupported,
    }
}

pub const DEFAULT_FLASH_THRESHOLD: f32 = 1.08;
pub const DEFAULT_FLASH_STRENGTH: f32 = 1.15;
pub const DEFAULT_WOBBLE_THRESHOLD: f32 = 1.10;
pub const DEFAULT_WOBBLE_STRENGTH: f32 = 1.20;

pub struct AudioMonitor {
    level: Arc<AtomicU32>,
    beat: Arc<AtomicU32>,
    wobble: Arc<AtomicU32>,
    flash_threshold: Arc<AtomicU32>,
    wobble_threshold: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl AudioMonitor {
    pub fn spawn() -> Self {
        let level = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let beat = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let wobble = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let flash_threshold = Arc::new(AtomicU32::new(DEFAULT_FLASH_THRESHOLD.to_bits()));
        let wobble_threshold = Arc::new(AtomicU32::new(DEFAULT_WOBBLE_THRESHOLD.to_bits()));
        let stop = Arc::new(AtomicBool::new(false));
        let level_bg = level.clone();
        let beat_bg = beat.clone();
        let wobble_bg = wobble.clone();
        let flash_thr_bg = flash_threshold.clone();
        let wobble_thr_bg = wobble_threshold.clone();
        let stop_bg = stop.clone();

        let worker = thread::Builder::new()
            .name("wasapi-loopback".into())
            .spawn(move || {
                let _ = run_loopback(
                    &level_bg,
                    &beat_bg,
                    &wobble_bg,
                    &flash_thr_bg,
                    &wobble_thr_bg,
                    &stop_bg,
                );
            })
            .ok();

        Self {
            level,
            beat,
            wobble,
            flash_threshold,
            wobble_threshold,
            stop,
            worker,
        }
    }

    pub fn set_flash_threshold(&self, threshold: f32) {
        self.flash_threshold
            .store(threshold.clamp(1.01, 2.0).to_bits(), Ordering::Relaxed);
    }

    pub fn set_wobble_threshold(&self, threshold: f32) {
        self.wobble_threshold
            .store(threshold.clamp(1.02, 2.5).to_bits(), Ordering::Relaxed);
    }

    /// Returns the current smoothed bass energy envelope in `0.0..=1.0`.
    pub fn bass_level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed)).clamp(0.0, 1.0)
    }

    /// Returns the adaptive drum-kick onset intensity in `0.0..=1.0`.
    pub fn beat_pulse(&self) -> f32 {
        f32::from_bits(self.beat.load(Ordering::Relaxed)).clamp(0.0, 1.0)
    }

    /// Returns the spring-damped elastic subwoofer displacement in `-0.45..=1.35`.
    pub fn beat_wobble(&self) -> f32 {
        f32::from_bits(self.wobble.load(Ordering::Relaxed)).clamp(-0.45, 1.35)
    }

    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

impl Drop for AudioMonitor {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_loopback(
    level: &AtomicU32,
    beat: &AtomicU32,
    wobble: &AtomicU32,
    flash_threshold: &AtomicU32,
    wobble_threshold: &AtomicU32,
    stop: &AtomicBool,
) -> windows::core::Result<()> {
    let owns_com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let mut last_err = Ok(());
    let mut backoff_ticks = 6u32; // 300 ms initial, exponential up to 2000 ms (40 * 50 ms)
    while !stop.load(Ordering::Relaxed) {
        match loopback_inner(level, beat, wobble, flash_threshold, wobble_threshold, stop) {
            Ok(()) => {
                last_err = Ok(());
                break;
            }
            Err(err) => {
                // Default endpoint changes (headphones/Bluetooth) invalidate
                // the loopback client. Back off exponentially and re-acquire cleanly.
                last_err = Err(err);
                level.store(0.0f32.to_bits(), Ordering::Relaxed);
                beat.store(0.0f32.to_bits(), Ordering::Relaxed);
                wobble.store(0.0f32.to_bits(), Ordering::Relaxed);
                for _ in 0..backoff_ticks {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                backoff_ticks = (backoff_ticks.saturating_mul(2)).min(40);
            }
        }
    }
    if owns_com {
        unsafe {
            CoUninitialize();
        }
    }
    last_err
}

fn loopback_inner(
    level: &AtomicU32,
    beat: &AtomicU32,
    wobble: &AtomicU32,
    flash_threshold: &AtomicU32,
    wobble_threshold: &AtomicU32,
    stop: &AtomicBool,
) -> windows::core::Result<()> {
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole)? };
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None)? };

    let fmt_ptr: *mut WAVEFORMATEX = unsafe { client.GetMixFormat()? };
    if fmt_ptr.is_null() {
        return Ok(());
    }
    let (channels, sample_rate, sample_fmt) = unsafe {
        let f = &*fmt_ptr;
        let sub_format = if f.wFormatTag == 0xFFFE && f.cbSize >= 22 {
            let ext = &*(fmt_ptr as *const WAVEFORMATEXTENSIBLE);
            Some(std::ptr::addr_of!(ext.SubFormat).read_unaligned())
        } else {
            None
        };
        (
            f.nChannels.max(1) as usize,
            f.nSamplesPerSec.max(8000) as f32,
            classify_mix_format(f.wFormatTag, f.wBitsPerSample, sub_format),
        )
    };
    if matches!(sample_fmt, SampleFormat::Unsupported) {
        unsafe { CoTaskMemFree(Some(fmt_ptr as *const _)) };
        return Ok(());
    }

    // 50 ms shared loopback buffer (in 100-ns units).
    let init_res = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            500_000,
            0,
            fmt_ptr,
            None,
        )
    };
    unsafe {
        CoTaskMemFree(Some(fmt_ptr as *const _));
    }
    init_res?;

    let capture: IAudioCaptureClient = unsafe { client.GetService()? };
    unsafe { client.Start()? };

    // 1-pole low-pass filter around 140 Hz to isolate kick/bass energy.
    let lp_alpha = 1.0 - (-2.0 * std::f32::consts::PI * 140.0 / sample_rate).exp();
    let mut lp_state = 0.0f32;
    let mut env = 0.0f32;
    let mut avg_rms = 0.0f32;
    let mut peak_flash = 0.030f32;
    let mut peak_onset = 0.050f32;
    let mut prev_wobble_kick = 0.0f32;
    let mut density_stack = 0.0f32;
    let mut pulse = 0.0f32;
    let mut spr_pos = 0.0f32;
    let mut spr_vel = 0.0f32;
    let bytes_per_sample = match sample_fmt {
        SampleFormat::Float32 | SampleFormat::Pcm32 => 4usize,
        SampleFormat::Pcm16 => 2usize,
        SampleFormat::Unsupported => 0usize,
    };
    let mut idle_sleep = false;

    while !stop.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(if idle_sleep { 40 } else { 12 }));

        let mut energy_sum = 0.0f32;
        let mut frame_count = 0usize;

        loop {
            let packet_len = match unsafe { capture.GetNextPacketSize() } {
                Ok(0) => break,
                Ok(n) => n,
                Err(err) => {
                    let _ = unsafe { client.Stop() };
                    return Err(err);
                }
            };
            let _ = packet_len;

            let mut data_ptr = std::ptr::null_mut();
            let mut num_frames = 0u32;
            let mut flags = 0u32;
            if let Err(err) = unsafe {
                capture.GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
            } {
                let _ = unsafe { client.Stop() };
                return Err(err);
            }

            let frames = num_frames as usize;
            if frames > 0
                && !data_ptr.is_null()
                && bytes_per_sample > 0
                && (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) == 0
            {
                if let Some(frame_bytes) = channels.checked_mul(bytes_per_sample) {
                    if let Some(byte_len) = frames.checked_mul(frame_bytes) {
                        let raw = unsafe { std::slice::from_raw_parts(data_ptr, byte_len) };
                        let inv_ch = 1.0 / channels as f32;
                        match sample_fmt {
                            SampleFormat::Float32 => {
                                for ch_bytes in raw.chunks_exact(frame_bytes) {
                                    let mut sum = 0.0f32;
                                    for s in ch_bytes.chunks_exact(4) {
                                        let v = f32::from_ne_bytes([s[0], s[1], s[2], s[3]]);
                                        if v.is_finite() {
                                            sum += v;
                                        }
                                    }
                                    let mono = sum * inv_ch;
                                    lp_state += lp_alpha * (mono - lp_state);
                                    energy_sum += lp_state * lp_state;
                                }
                                frame_count += frames;
                            }
                            SampleFormat::Pcm16 => {
                                for ch_bytes in raw.chunks_exact(frame_bytes) {
                                    let mut sum = 0.0f32;
                                    for s in ch_bytes.chunks_exact(2) {
                                        sum += i16::from_ne_bytes([s[0], s[1]]) as f32 / 32768.0;
                                    }
                                    let mono = sum * inv_ch;
                                    lp_state += lp_alpha * (mono - lp_state);
                                    energy_sum += lp_state * lp_state;
                                }
                                frame_count += frames;
                            }
                            SampleFormat::Pcm32 => {
                                for ch_bytes in raw.chunks_exact(frame_bytes) {
                                    let mut sum = 0.0f32;
                                    for s in ch_bytes.chunks_exact(4) {
                                        sum += i32::from_ne_bytes([s[0], s[1], s[2], s[3]]) as f32
                                            / 2_147_483_648.0;
                                    }
                                    let mono = sum * inv_ch;
                                    lp_state += lp_alpha * (mono - lp_state);
                                    energy_sum += lp_state * lp_state;
                                }
                                frame_count += frames;
                            }
                            SampleFormat::Unsupported => {}
                        }
                    }
                }
            }

            let _ = unsafe { capture.ReleaseBuffer(num_frames) };
        }

        if !lp_state.is_finite() {
            lp_state = 0.0;
        }
        let rms = if frame_count > 0 && energy_sum.is_finite() {
            (energy_sum / frame_count as f32).sqrt()
        } else {
            0.0
        };
        let target = (rms * 4.5).clamp(0.0, 1.0);

        // Smooth bass envelope (for breathing/speed).
        let coeff = if target > env { 0.30 } else { 0.07 };
        env += coeff * (target - env);
        level.store(env.to_bits(), Ordering::Relaxed);

        // Two-tier adaptive drum-kick detector:
        // Tier 1 (lower threshold): triggers softer peripheral flash without wobble.
        // Tier 2 (stricter threshold): triggers BOTH flash and smooth elastic blob wobble,
        // smoothly stacking intensity when kicks arrive densely instead of snapping.
        let flash_thr =
            f32::from_bits(flash_threshold.load(Ordering::Relaxed)).clamp(1.01, 2.0);
        let wobble_thr =
            f32::from_bits(wobble_threshold.load(Ordering::Relaxed)).clamp(1.02, 2.5);

        let flash_onset = (rms - avg_rms * flash_thr).max(0.0);
        peak_flash = (peak_flash * 0.996).max(flash_onset).max(0.022);
        let flash_kick = (flash_onset / peak_flash).clamp(0.0, 1.0).powf(1.25) * 0.86;

        let wobble_onset = (rms - avg_rms * wobble_thr).max(0.0);
        peak_onset = (peak_onset * 0.9965).max(wobble_onset).max(0.032);
        let wobble_kick = (wobble_onset / peak_onset).clamp(0.0, 1.0).powf(1.20);

        let avg_alpha = if rms > avg_rms { 0.035 } else { 0.065 };
        avg_rms += avg_alpha * (rms - avg_rms);

        if flash_kick > pulse {
            pulse += 0.65 * (flash_kick - pulse);
        } else {
            pulse *= 0.85;
        }
        beat.store(pulse.to_bits(), Ordering::Relaxed);

        // Original silky underdamped spring (k=115, c=11) with continuous
        // dense-kick intensity stacking (zero position snapping) and a lifted
        // low-beat curve that keeps peak impulse identical at wobble_kick = 1.0.
        let dt = 0.012f32;
        density_stack *= 0.985;
        if wobble_kick > 0.16 {
            if wobble_kick > prev_wobble_kick + 0.02 && spr_pos.abs() > 0.06 {
                density_stack = (density_stack + 0.22).min(1.0);
            }
            let stack_gain = 1.0 + density_stack * 0.40;
            let norm = ((wobble_kick - 0.16) / 0.84).clamp(0.0, 1.0);
            let impulse = norm.powf(1.15) * 9.2 * stack_gain;
            if impulse > spr_vel {
                spr_vel = impulse.min(15.5);
            } else if wobble_kick > prev_wobble_kick + 0.04 {
                spr_vel = (spr_vel + impulse * 0.28).min(15.5);
            }
        }
        prev_wobble_kick = wobble_kick;

        let max_pos = 0.85 + density_stack * 0.25;
        let accel = -115.0 * spr_pos - 11.0 * spr_vel;
        spr_vel += accel * dt;
        spr_pos = (spr_pos + spr_vel * dt).clamp(-0.40, max_pos);
        if !env.is_finite() {
            env = 0.0;
        }
        if !avg_rms.is_finite() {
            avg_rms = 0.0;
        }
        if !pulse.is_finite() {
            pulse = 0.0;
        }
        if !spr_pos.is_finite() || !spr_vel.is_finite() {
            spr_pos = 0.0;
            spr_vel = 0.0;
        }
        wobble.store(spr_pos.to_bits(), Ordering::Relaxed);
        idle_sleep = frame_count == 0
            && env < 1e-4
            && pulse < 1e-4
            && spr_pos.abs() < 1e-4
            && spr_vel.abs() < 1e-4;
    }

    let _ = unsafe { client.Stop() };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{SUBTYPE_IEEE_FLOAT, SUBTYPE_PCM, SampleFormat, classify_mix_format};
    use windows::core::GUID;

    #[test]
    fn classifies_extensible_pcm_vs_float_without_misinterpreting_int32() {
        assert_eq!(classify_mix_format(3, 32, None), SampleFormat::Float32);
        assert_eq!(classify_mix_format(1, 16, None), SampleFormat::Pcm16);
        assert_eq!(classify_mix_format(1, 32, None), SampleFormat::Pcm32);
        assert_eq!(
            classify_mix_format(0xFFFE, 32, Some(SUBTYPE_IEEE_FLOAT)),
            SampleFormat::Float32
        );
        assert_eq!(
            classify_mix_format(0xFFFE, 32, Some(SUBTYPE_PCM)),
            SampleFormat::Pcm32
        );
        assert_eq!(
            classify_mix_format(0xFFFE, 16, Some(SUBTYPE_PCM)),
            SampleFormat::Pcm16
        );
        // Unknown extensible subtype or missing SubFormat must not coerce into f32.
        assert_eq!(classify_mix_format(0xFFFE, 32, None), SampleFormat::Unsupported);
        assert_eq!(
            classify_mix_format(0xFFFE, 32, Some(GUID::zeroed())),
            SampleFormat::Unsupported
        );
    }
}
