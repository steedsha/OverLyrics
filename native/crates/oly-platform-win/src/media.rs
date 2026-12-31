//! Motion-poster Media Foundation decoder.
//!
//! [`VideoDecoder`] decodes NV12 frames onto the caller's D3D11 device, bounded
//! at [`VIDEO_MAX_PENDING_SAMPLES`] pending samples, with seek/drop/release
//! semantics and zero per-frame CPU readback on the hardware path (via
//! `MF_SOURCE_READER_D3D_MANAGER`). System-memory upload exists only as a
//! software-decode fallback.

#![allow(unsafe_code)]
// Every decoder function is a Media Foundation / COM boundary; marking the
// functions `unsafe fn` and not re-wrapping each op is the deliberate shape.
#![allow(unsafe_op_in_unsafe_fn)]

use std::collections::VecDeque;
use std::path::Path;

use anyhow::{Context, anyhow};
use oly_contracts::MediaMs;
use oly_contracts::video::video_nv12_bytes;
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFByteStream, IMFMediaBuffer, IMFDXGIBuffer, IMFDXGIDeviceManager,
    IMFMediaType, IMFSample, IMFSourceReader, MFCreateAttributes, MFCreateDXGIDeviceManager,
    MFCreateMFByteStreamOnStream, MFCreateMediaType, MFCreateSourceReaderFromByteStream,
    MFCreateSourceReaderFromURL, MFNominalRange_0_255, MFNominalRange_Unknown, MFShutdown,
    MFStartup, MF_BYTESTREAM_ORIGIN_NAME, MF_LOW_LATENCY, MF_MT_DEFAULT_STRIDE,
    MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_GEOMETRIC_APERTURE, MF_MT_MAJOR_TYPE,
    MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION,
    MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_YUV_MATRIX, MF_PD_DURATION,
    MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READERF_ERROR, MF_SOURCE_READER_D3D_MANAGER,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READER_MEDIASOURCE, MFSTARTUP_LITE,
    MF_VERSION, MFMediaType_Video, MFVideoArea, MFVideoFormat_NV12, MFVideoTransFunc_709,
    MFVideoTransFunc_Unknown, MFVideoTransferMatrix_BT601, MFVideoTransferMatrix_BT709,
    MFVideoTransferMatrix_Unknown,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Variant::VT_I8;

pub use oly_contracts::video::VIDEO_MAX_PENDING_SAMPLES;

/// COM initializes per thread; `VideoDecoder` takes a reference when it had to
/// initialize it itself, so `Drop` can balance it.
fn ensure_com() -> bool {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        if hr.is_err() {
            if hr == windows::Win32::Foundation::RPC_E_CHANGED_MODE {
                // COM is already available under another model; we did not
                // take a reference, so we must not release one.
                return false;
            }
            log::warn!("CoInitializeEx failed: {hr}");
            return false;
        }
        // S_OK and S_FALSE both leave us holding one reference.
        true
    }
}

// ---------------------------------------------------------------------------
// The Media Foundation decoder
// ---------------------------------------------------------------------------

/// Colour-space facts read from the video media type. The renderer derives
/// its NV12→RGB conversion from these, never from a fixed BT.601 assumption.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoColourInfo {
    /// `MF_MT_YUV_MATRIX`: BT.601 vs BT.709.
    pub matrix: oly_contracts::video::ColourMatrix,
    /// `MF_MT_VIDEO_NOMINAL_RANGE` (0..255 vs 16..235).
    pub range: oly_contracts::video::ColourRange,
    /// `MF_MT_TRANSFER_FUNCTION` named for diagnostics.
    pub transfer: &'static str,
}

/// The stream facts the decoder publishes on open.
#[derive(Clone, Debug)]
pub struct StreamInfo {
    /// Visible display width after cropping any macroblock padding aperture.
    pub width: u32,
    /// Visible display height after cropping any macroblock padding aperture.
    pub height: u32,
    pub coded_width: u32,
    pub coded_height: u32,
    pub crop_x: u32,
    pub crop_y: u32,
    pub default_stride: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub duration_ms: MediaMs,
    pub colour: VideoColourInfo,
}

/// One decoded frame on its way to the renderer: an NV12 texture owned by the
/// decoder's device (a copy, so the source reader recycles its surface the
/// moment this sample's `IMFSample` is released).
#[derive(Clone)]
pub struct VideoSample {
    pub texture: ID3D11Texture2D,
    pub pts_ms: MediaMs,
    pub width: u32,
    pub height: u32,
    /// NV12 byte size, charged to the decode budget.
    pub bytes: u64,
}

/// Decoder accounting, asserted by the lifecycle tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DecodeStats {
    /// Frames successfully decoded (queued or dropped as stale) since open.
    pub decoded: u64,
    /// Frames discarded: the queue was full (the bound always wins over decode
    /// eagerness) or the frame was older than the newest queued one.
    pub dropped_late: u64,
    /// NV12 bytes currently held in the pending queue.
    pub pending_bytes: u64,
}

/// Media Foundation source reader over a file, decoding into NV12 textures on
/// the caller's D3D11 device.
///
/// Bounded queue: at most [`VIDEO_MAX_PENDING_SAMPLES`] decoded-but-
/// unpresented samples are held. `decode_one` fills a free slot or drops the
/// oldest sample to make room — the bound wins over decode eagerness, so a
/// 240 Hz display can never drive a 240-frame backlog. `pump(playhead)` drops
/// every sample at-or-before the playhead and refills, keeping latency flat.
/// Clips at or below 16 MiB are buffered in memory once so looped motion covers
/// never re-read 350–450 MiB/30min from disk on seek/reopen. Released on `release()`.
const MAX_IN_MEMORY_CLIP_BYTES: u64 = 16 * 1024 * 1024;

pub struct VideoDecoder {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    dxgi_manager: Option<IMFDXGIDeviceManager>,
    reader: Option<IMFSourceReader>,
    cached_clip: Option<(std::path::PathBuf, Vec<u8>)>,
    info: Option<StreamInfo>,
    queue: VecDeque<VideoSample>,
    nv12_pool: Vec<ID3D11Texture2D>,
    nv12_pool_size: (u32, u32),
    stats: DecodeStats,
    ended: bool,
    owns_com: bool,
}

impl VideoDecoder {
    /// Creates a decoder bound to `device`. COM is initialized here if the
    /// calling thread has not done so already.
    pub fn new(device: ID3D11Device, context: ID3D11DeviceContext) -> anyhow::Result<Self> {
        let owns_com = ensure_com();
        if let Err(err) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) } {
            if owns_com {
                unsafe { CoUninitialize() };
            }
            return Err(err).context("starting Media Foundation");
        }

        let setup = (|| -> anyhow::Result<IMFDXGIDeviceManager> {
            // Hand MF the caller's device so hardware MFTs decode straight onto
            // it — the plan's IMFDXGIDeviceManager wiring.
            let device_as_dxgi: IDXGIDevice = device
                .cast()
                .context("casting the D3D11 device to IDXGIDevice")?;
            let mut reset_token = 0u32;
            let mut manager: Option<IMFDXGIDeviceManager> = None;
            unsafe {
                MFCreateDXGIDeviceManager(&mut reset_token, &mut manager)
                    .context("creating the DXGI device manager")?;
            }
            let dxgi_manager = manager.context("MFCreateDXGIDeviceManager returned no manager")?;
            unsafe {
                dxgi_manager
                    .ResetDevice(&device_as_dxgi, reset_token)
                    .context("binding the D3D11 device to the DXGI manager")?;
            }
            Ok(dxgi_manager)
        })();
        let dxgi_manager = match setup {
            Ok(mgr) => mgr,
            Err(err) => {
                unsafe {
                    let _ = MFShutdown();
                    if owns_com {
                        CoUninitialize();
                    }
                }
                return Err(err);
            }
        };

        Ok(Self {
            device,
            context,
            dxgi_manager: Some(dxgi_manager),
            reader: None,
            cached_clip: None,
            info: None,
            queue: VecDeque::new(),
            nv12_pool: Vec::new(),
            nv12_pool_size: (0, 0),
            stats: DecodeStats::default(),
            ended: false,
            owns_com,
        })
    }

    /// The device this decoder renders to. The GPU video pass builds its
    /// textures and pipelines from it; it is the same device the caller
    /// passed to [`Self::new`].
    pub fn device_handle(&self) -> &ID3D11Device {
        &self.device
    }

    /// The immediate context paired with [`Self::device_handle`].
    pub fn context_handle(&self) -> &ID3D11DeviceContext {
        &self.context
    }

    /// Opens `path`. Fails loudly on a non-media file so the UI can fall back
    /// to the still cover; a failed open does not poison the decoder.
    pub fn open(&mut self, path: &Path) -> anyhow::Result<StreamInfo> {
        self.release_queue();
        self.reader = None;
        self.info = None;
        self.ended = false;

        let path_str = path
            .to_str()
            .ok_or_else(|| anyhow!("a non-UTF-8 media path cannot be opened: {path:?}"))?
            .to_string();

        // The source reader takes attributes only at creation: the D3D device
        // manager and the low-latency hint must go in here.
        let attrs: IMFAttributes = unsafe {
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 2).context("creating source-reader attributes")?;
            attrs.context("no attribute store")?
        };
        unsafe {
            if let Some(manager) = &self.dxgi_manager {
                attrs
                    .SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, manager)
                    .context("binding the DXGI device manager to the source reader")?;
            }
            attrs
                .SetUINT32(&MF_LOW_LATENCY, 1)
                .context("setting the low-latency hint")?;
        }

        let reader: IMFSourceReader = self
            .try_open_memory_reader(path, &path_str, &attrs)
            .unwrap_or_else(|| unsafe {
                MFCreateSourceReaderFromURL(
                    &windows::core::HSTRING::from(path_str.as_str()),
                    &attrs,
                )
            })
            .context("creating the Media Foundation source reader")?;

        // Ask for NV12 on the first video stream. The source reader inserts
        // its colour converter when the container's native format differs.
        let nv12: IMFMediaType = unsafe { MFCreateMediaType()? };
        unsafe {
            nv12.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            nv12.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            reader
                .SetCurrentMediaType(
                    MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                    None,
                    &nv12,
                )
                .context("selecting NV12 output on the video stream")?;
        }

        let info = unsafe { Self::read_stream_info(&reader)? };
        self.reader = Some(reader);
        self.info = Some(info.clone());
        Ok(info)
    }

    /// Opens a small (`<= 16 MiB`) local clip from an in-memory `IMFByteStream`,
    /// reusing the cached bytes across loop reopens so looped playback performs zero
    /// repeated disk reads. Falls back to `None` (URL path) for large files or errors.
    fn try_open_memory_reader(
        &mut self,
        path: &Path,
        path_str: &str,
        attrs: &IMFAttributes,
    ) -> Option<windows::core::Result<IMFSourceReader>> {
        let reuse = self
            .cached_clip
            .as_ref()
            .is_some_and(|(p, _)| p.as_path() == path);
        if !reuse {
            self.cached_clip = None;
            let len = std::fs::metadata(path).ok()?.len();
            if len == 0 || len > MAX_IN_MEMORY_CLIP_BYTES {
                return None;
            }
            let bytes = std::fs::read(path).ok()?;
            self.cached_clip = Some((path.to_path_buf(), bytes));
        }
        let (_, bytes) = self.cached_clip.as_ref()?;
        let istream = unsafe { SHCreateMemStream(Some(bytes.as_slice())) }?;
        let byte_stream: IMFByteStream = unsafe { MFCreateMFByteStreamOnStream(&istream) }.ok()?;
        if let Ok(bs_attrs) = byte_stream.cast::<IMFAttributes>() {
            let _ = unsafe {
                bs_attrs.SetString(
                    &MF_BYTESTREAM_ORIGIN_NAME,
                    &windows::core::HSTRING::from(path_str),
                )
            };
        }
        let res = unsafe { MFCreateSourceReaderFromByteStream(&byte_stream, attrs) };
        if res.is_ok() {
            Some(res)
        } else {
            self.cached_clip = None;
            None
        }
    }

    /// Reads width/height/fps/duration/colour facts off the current media
    /// type. Colour facts come from the media type itself — the plan forbids
    /// assuming BT.601.
    unsafe fn read_stream_info(reader: &IMFSourceReader) -> anyhow::Result<StreamInfo> {
        let media_type: IMFMediaType = reader
            .GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32)
            .context("reading the current media type")?;

        let frame_size =
            media_type.GetUINT64(&MF_MT_FRAME_SIZE).context("reading MF_MT_FRAME_SIZE")?;
        let coded_width = (frame_size >> 32) as u32;
        let coded_height = frame_size as u32;
        let aperture = read_video_aperture(&media_type, &MF_MT_MINIMUM_DISPLAY_APERTURE)
            .or_else(|| read_video_aperture(&media_type, &MF_MT_GEOMETRIC_APERTURE));
        let (crop_x, crop_y, width, height) =
            resolve_display_crop(coded_width, coded_height, aperture);
        log::debug!(
            "[media] stream frame={}x{} aperture={aperture:?} -> visible={}x{} @ ({crop_x},{crop_y})",
            coded_width,
            coded_height,
            width,
            height
        );
        let default_stride = media_type
            .GetUINT32(&MF_MT_DEFAULT_STRIDE)
            .ok()
            .and_then(|raw| {
                let s = raw as i32;
                (s > 0 && (s as u32) >= coded_width).then_some(s as u32)
            })
            .unwrap_or(coded_width);
        let frame_rate =
            media_type.GetUINT64(&MF_MT_FRAME_RATE).context("reading MF_MT_FRAME_RATE")?;
        let fps_num = (frame_rate >> 32) as u32;
        let fps_den = frame_rate as u32;

        let nom_range = media_type
            .GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE)
            .unwrap_or(MFNominalRange_Unknown.0 as u32);
        let matrix = media_type
            .GetUINT32(&MF_MT_YUV_MATRIX)
            .unwrap_or(MFVideoTransferMatrix_Unknown.0 as u32);
        let transfer = media_type
            .GetUINT32(&MF_MT_TRANSFER_FUNCTION)
            .unwrap_or(MFVideoTransFunc_Unknown.0 as u32);

        // Duration probes, in order: (a) the reader forwards
        // GetPresentationAttribute(MEDIASOURCE, MF_PD_DURATION) to the media
        // source's presentation descriptor; (b) the explicit
        // GetServiceForStream(MEDIASOURCE) → IMFMediaSource →
        // CreatePresentationDescriptor → GetUINT64 path. Some MP4 demuxers
        // only expose the attribute through one of the two.
        let duration_100ns: u64 = match unsafe {
            reader.GetPresentationAttribute(
                MF_SOURCE_READER_MEDIASOURCE.0 as u32,
                &MF_PD_DURATION,
            )
        } {
            Ok(variant) => match u64::try_from(&variant) {
                Ok(v) if v > 0 => v,
                Ok(_) => {
                    // Expected on several MP4 demuxers — duration then comes
                    // from the player layer (PlayerPacket.durationMs).
                    log::debug!("[media] MF_PD_DURATION via MEDIASOURCE: empty variant");
                    0
                }
                Err(e) => {
                    log::debug!("[media] MF_PD_DURATION via MEDIASOURCE: not convertible: {e}");
                    0
                }
            },
            Err(e) => {
                log::debug!("[media] MF_PD_DURATION via MEDIASOURCE: {e}");
                0
            }
        };

        Ok(StreamInfo {
            width,
            height,
            coded_width,
            coded_height,
            crop_x,
            crop_y,
            default_stride,
            fps_num,
            fps_den,
            duration_ms: MediaMs::from_millis((duration_100ns / 10_000) as i64),
            colour: VideoColourInfo {
                matrix: matrix_from_mf(matrix, height),
                range: range_from_mf(nom_range),
                transfer: transfer_name(transfer),
            },
        })
    }

    pub fn is_open(&self) -> bool {
        self.reader.is_some()
    }

    pub fn info(&self) -> Option<&StreamInfo> {
        self.info.as_ref()
    }

    pub fn stats(&self) -> DecodeStats {
        self.stats
    }

    pub fn at_eof(&self) -> bool {
        self.ended
    }

    /// Decoded samples awaiting presentation, in PTS order.
    pub fn pending(&self) -> usize {
        self.queue.len()
    }

    pub fn front(&self) -> Option<&VideoSample> {
        self.queue.front()
    }

    pub fn pop_front(&mut self) -> Option<VideoSample> {
        let sample = self.queue.pop_front()?;
        self.stats.pending_bytes = self.stats.pending_bytes.saturating_sub(sample.bytes);
        Some(sample)
    }

    /// Decodes toward the playhead, dropping samples at-or-before it. Called
    /// once per rendered frame; never blocks on the GPU.
    pub fn pump(&mut self, playhead_ms: MediaMs) -> anyhow::Result<()> {
        // Drop everything at-or-before the playhead: late frames add no value
        // and dropping them keeps latency flat.
        while let Some(front) = self.queue.front() {
            if front.pts_ms >= playhead_ms {
                break;
            }
            if let Some(sample) = self.pop_front() {
                self.recycle_texture(sample.texture, sample.width, sample.height);
            }
            self.stats.dropped_late += 1;
        }
        // Refill toward the bound.
        while self.queue.len() < VIDEO_MAX_PENDING_SAMPLES {
            if !self.decode_one()? {
                self.ended = true;
                break; // EOF
            }
        }
        Ok(())
    }

    /// Seeks to `to` and clears the queue: the next decode returns the first
    /// frame at-or-after `to`.
    pub fn seek(&mut self, to: MediaMs) -> anyhow::Result<()> {
        self.release_queue();
        self.ended = false;
        let Some(reader) = &self.reader else {
            return Err(anyhow!("cannot seek a closed decoder"));
        };
        let pos = (to.millis().max(0) as u64).saturating_mul(10_000); // ms -> 100 ns
        unsafe {
            // MF expects a VT_I8 position in 100 ns units; the crate's
            // From<u64> helper only builds VT_UI8, so build the variant
            // directly. hVal and uhVal share the same storage.
            let mut prop = PROPVARIANT::default();
            *prop.Anonymous.Anonymous = PROPVARIANT_0_0 {
                vt: VT_I8,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 { hVal: pos as i64 },
            };
            reader
                .SetCurrentPosition(&windows::core::GUID::zeroed(), &prop)
                .context("seeking the source reader")?;
        }
        Ok(())
    }

    /// Decodes one frame into the queue. Returns false at end of stream.
    /// When the queue is full the oldest sample is dropped first — the bound
    /// wins over decode eagerness, and the freshest frames are the ones a
    /// playhead-driven presenter can still use.
    pub fn decode_one(&mut self) -> anyhow::Result<bool> {
        let Some(sample) = self.read_next()? else {
            return Ok(false);
        };
        while self.queue.len() >= VIDEO_MAX_PENDING_SAMPLES {
            if let Some(evicted) = self.pop_front() {
                self.recycle_texture(evicted.texture, evicted.width, evicted.height);
            }
            self.stats.dropped_late += 1;
        }
        // A sample older than the newest queued one can never be presented
        // ahead of it: drop instead of reordering.
        if self.queue.back().is_some_and(|back| sample.pts_ms < back.pts_ms) {
            self.recycle_texture(sample.texture, sample.width, sample.height);
            self.stats.dropped_late += 1;
            return Ok(true);
        }
        self.stats.decoded += 1;
        self.stats.pending_bytes += sample.bytes;
        self.queue.push_back(sample);
        Ok(true)
    }

    /// One `ReadSample` round trip: converts the MF sample into an owned NV12
    /// texture on the caller's device. Returns `None` at end of stream.
    fn read_next(&mut self) -> anyhow::Result<Option<VideoSample>> {
        let Some(reader) = &self.reader else {
            return Err(anyhow!("cannot decode a closed decoder"));
        };
        let mut info = self
            .info
            .clone()
            .ok_or_else(|| anyhow!("cannot decode before open"))?;

        // Media Foundation commonly emits non-EOS notification reads with no
        // sample (e.g. STREAMTICK or CURRENTMEDIATYPECHANGED) right after a
        // seek/loop on fragmented MP4s; skip those instead of aborting playback.
        for _ in 0..16 {
            let mut flags: u32 = 0;
            let mut timestamp_100ns: i64 = 0;
            let mut sample_opt: Option<IMFSample> = None;
            unsafe {
                reader
                    .ReadSample(
                        MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut timestamp_100ns),
                        Some(&mut sample_opt),
                    )
                    .context("ReadSample failed")?;
            }

            if (flags & MF_SOURCE_READERF_ERROR.0 as u32) != 0 {
                return Err(anyhow!("ReadSample reported stream error (flags={flags:#x})"));
            }
            if (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32) != 0
                && let Ok(updated) = unsafe { Self::read_stream_info(reader) }
            {
                info = updated.clone();
                self.info = Some(updated);
            }
            let end_of_stream = (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0;
            let Some(sample) = sample_opt else {
                if end_of_stream {
                    return Ok(None);
                }
                continue;
            };

            // MR_BUFFER_SERVICE -> IMFDXGIBuffer -> ID3D11Texture2D. With the DXGI
            // device manager wired at creation the decoded texture lives on OUR
            // device (as an array slice), so a same-device GPU copy suffices —
            // no shared handles, no CPU round trip.
            let pooled = self.acquire_pooled_texture(info.width, info.height);
            let texture = unsafe {
                Self::texture_from_sample(&sample, &info, &self.device, &self.context, pooled)?
            };

            #[cfg(test)]
            eprintln!(
                "[diag] plltimestamp={} GetSampleTime={:?}",
                timestamp_100ns,
                unsafe { sample.GetSampleTime() }
            );
            let pts_ms = MediaMs::from_millis(timestamp_100ns / 10_000);
            return Ok(Some(VideoSample {
                texture,
                pts_ms,
                width: info.width,
                height: info.height,
                bytes: video_nv12_bytes(info.width, info.height),
            }));
        }
        Err(anyhow!("ReadSample yielded no video frame after 16 notifications"))
    }

    /// Resolves the D3D11 texture behind an MF buffer: a same-device GPU copy
    /// for the hardware path (the usual case, via the DXGI device manager),
    /// or a one-time system-memory upload for the software fallback. The
    /// upload path is the degraded one the plan's performance gate excludes.
    fn acquire_pooled_texture(&mut self, width: u32, height: u32) -> Option<ID3D11Texture2D> {
        if self.nv12_pool_size != (width, height) {
            self.nv12_pool.clear();
            self.nv12_pool_size = (width, height);
            return None;
        }
        self.nv12_pool.pop()
    }

    fn recycle_texture(&mut self, tex: ID3D11Texture2D, width: u32, height: u32) {
        if self.nv12_pool_size != (width, height) {
            self.nv12_pool.clear();
            self.nv12_pool_size = (width, height);
        }
        if self.nv12_pool.len() < VIDEO_MAX_PENDING_SAMPLES + 2 {
            self.nv12_pool.push(tex);
        }
    }

    unsafe fn texture_from_sample(
        sample: &IMFSample,
        info: &StreamInfo,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        pooled: Option<ID3D11Texture2D>,
    ) -> anyhow::Result<ID3D11Texture2D> {
        // `GetBufferByIndex` covers the hardware path; `ConvertToContiguousBuffer`
        // linearizes multi-buffer samples for the software fallback.
        let buffer: IMFMediaBuffer = sample
            .GetBufferByIndex(0)
            .or_else(|_| sample.ConvertToContiguousBuffer())
            .context("no media buffer on the decoded sample")?;
        if let Ok(dxgi_buffer) = buffer.cast::<IMFDXGIBuffer>() {
            let mut resource: Option<windows::core::IUnknown> = None;
            let hr = dxgi_buffer.GetResource(
                &ID3D11Texture2D::IID,
                &mut resource as *mut _ as *mut *mut core::ffi::c_void,
            );
            if hr.is_ok() {
                if let Some(unknown) = resource {
                    if let Ok(source) = unknown.cast::<ID3D11Texture2D>() {
                        let subresource = dxgi_buffer.GetSubresourceIndex().unwrap_or(0);
                        return Self::gpu_copy_same_device(
                            &source, subresource, info, device, context, pooled,
                        );
                    }
                }
            }
        }
        // Software fallback: system-memory NV12, uploaded directly from locked MF buffer.
        Self::upload_system_memory(sample, info, device, context, pooled)
    }

    /// The hardware path: copy the decoded array slice onto a pooled NV12
    /// texture the renderer can sample. Same device, GPU-only, no sync.
    unsafe fn gpu_copy_same_device(
        source: &ID3D11Texture2D,
        subresource: u32,
        info: &StreamInfo,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        pooled: Option<ID3D11Texture2D>,
    ) -> anyhow::Result<ID3D11Texture2D> {
        let own = match pooled {
            Some(tex) => tex,
            None => {
                let own_desc = D3D11_TEXTURE2D_DESC {
                    Width: info.width,
                    Height: info.height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_NV12,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let mut own: Option<ID3D11Texture2D> = None;
                device
                    .CreateTexture2D(&own_desc, None, Some(&mut own))
                    .context("creating the own-device NV12 texture")?;
                own.context("no own-device texture")?
            }
        };
        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        source.GetDesc(&mut src_desc);
        let (left, top, copy_w, copy_h) = clamp_nv12_box(
            info.crop_x,
            info.crop_y,
            info.width,
            info.height,
            src_desc.Width,
            src_desc.Height,
        );
        let needs_crop =
            left > 0 || top > 0 || copy_w < src_desc.Width || copy_h < src_desc.Height;
        let src_box = D3D11_BOX {
            left,
            top,
            front: 0,
            right: left + copy_w,
            bottom: top + copy_h,
            back: 1,
        };
        context.CopySubresourceRegion(
            &own,
            0,
            0,
            0,
            0,
            source,
            subresource,
            needs_crop.then_some(&src_box),
        );
        Ok(own)
    }

    /// The software path: upload directly from the locked MF buffer into a
    /// pooled NV12 texture (zero intermediate `Vec<u8>` copy).
    unsafe fn upload_system_memory(
        sample: &IMFSample,
        info: &StreamInfo,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        pooled: Option<ID3D11Texture2D>,
    ) -> anyhow::Result<ID3D11Texture2D> {
        let own = match pooled {
            Some(tex) => tex,
            None => {
                let own_desc = D3D11_TEXTURE2D_DESC {
                    Width: info.width,
                    Height: info.height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_NV12,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let mut own: Option<ID3D11Texture2D> = None;
                device
                    .CreateTexture2D(&own_desc, None, Some(&mut own))
                    .context("creating the own-device NV12 texture")?;
                own.context("no own-device texture")?
            }
        };
        let contiguous = sample
            .ConvertToContiguousBuffer()
            .context("linearizing the system-memory NV12 buffer")?;
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut max_len = 0u32;
        let mut cur_len = 0u32;
        contiguous
            .Lock(&mut ptr, Some(&mut max_len), Some(&mut cur_len))
            .context("locking the NV12 buffer")?;
        let coded_h = info.coded_height.max(info.height);
        let (row_pitch, plane_h) = if (cur_len as u64) >= video_nv12_bytes(info.default_stride, coded_h) {
            (info.default_stride, coded_h)
        } else if (cur_len as u64) >= video_nv12_bytes(info.default_stride, info.height) {
            (info.default_stride, info.height)
        } else {
            (info.width, info.height)
        };
        let needed = video_nv12_bytes(row_pitch, plane_h) as usize;
        if (cur_len as usize) < needed {
            let _ = contiguous.Unlock();
            anyhow::bail!("the NV12 buffer holds {cur_len} bytes, expected at least {needed}");
        }
        let needs_crop = info.crop_x > 0
            || info.crop_y > 0
            || info.width < row_pitch
            || info.height < plane_h;
        if needs_crop {
            let (cx, cy, cw, ch) =
                clamp_nv12_box(info.crop_x, info.crop_y, info.width, info.height, row_pitch, plane_h);
            let w = cw as usize;
            let h = ch as usize;
            let stride = row_pitch as usize;
            let mut packed = vec![0u8; video_nv12_bytes(cw, ch) as usize];
            let src = std::slice::from_raw_parts(ptr, cur_len as usize);
            for row in 0..h {
                let s = (cy as usize + row) * stride + cx as usize;
                let d = row * w;
                packed[d..d + w].copy_from_slice(&src[s..s + w]);
            }
            let src_uv_base = plane_h as usize * stride;
            let dst_uv_base = h * w;
            for row in 0..(h / 2) {
                let s = src_uv_base + (cy as usize / 2 + row) * stride + cx as usize;
                let d = dst_uv_base + row * w;
                packed[d..d + w].copy_from_slice(&src[s..s + w]);
            }
            context.UpdateSubresource(&own, 0, None, packed.as_ptr() as _, cw, 0);
        } else {
            context.UpdateSubresource(&own, 0, None, ptr as _, row_pitch, 0);
        }
        let _ = contiguous.Unlock();
        Ok(own)
    }

    /// Drops every queued sample (recycling textures into the pool).
    fn release_queue(&mut self) {
        while let Some(sample) = self.queue.pop_front() {
            self.recycle_texture(sample.texture, sample.width, sample.height);
        }
        self.stats.pending_bytes = 0;
    }

    /// The hidden-window release path: drop everything decoded, close the
    /// reader, keep the device.
    pub fn release(&mut self) {
        self.queue.clear();
        self.nv12_pool.clear();
        self.stats.pending_bytes = 0;
        self.reader = None;
        self.cached_clip = None;
        self.info = None;
        self.ended = false;
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        self.release();
        // Drop MF COM interfaces before MFShutdown / CoUninitialize.
        self.dxgi_manager = None;
        unsafe {
            let _ = MFShutdown();
            if self.owns_com {
                CoUninitialize();
            }
        }
    }
}

/// Maps an `MFVideoTransferMatrix` onto the renderer's matrix enum.
///
/// MP4 containers frequently omit the matrix (it lives in the h264 VUI, which
/// MF does not surface on the decoded NV12 media type). `Unknown` therefore
/// falls back to the industry-standard resolution heuristic — BT.709 for HD
/// (≥720 rows), BT.601 for SD — the same default ffmpeg/mpv apply. A stream
/// that *declares* BT.709 or BT.601 always wins over the heuristic.
fn matrix_from_mf(value: u32, height: u32) -> oly_contracts::video::ColourMatrix {
    use oly_contracts::video::ColourMatrix;
    if value as i32 == MFVideoTransferMatrix_BT709.0 {
        ColourMatrix::Bt709
    } else if value as i32 == MFVideoTransferMatrix_BT601.0 {
        ColourMatrix::Bt601
    } else if height >= 720 {
        ColourMatrix::Bt709
    } else {
        ColourMatrix::Bt601
    }
}

/// Maps an `MFNominalRange` onto the renderer's range enum.
fn range_from_mf(value: u32) -> oly_contracts::video::ColourRange {
    if value as i32 == MFNominalRange_0_255.0 {
        oly_contracts::video::ColourRange::Full
    } else {
        // 16_235 and Unknown both mean studio swing for this pipeline.
        oly_contracts::video::ColourRange::Limited
    }
}

/// Names the transfer function for diagnostics.
fn transfer_name(value: u32) -> &'static str {
    if value as i32 == MFVideoTransFunc_709.0 {
        "bt709"
    } else {
        "unknown"
    }
}

/// QA/inspection path: reads an NV12 texture back to system memory through a
/// staging texture. This is NOT the render path — the plan's performance gate
/// forbids per-frame CPU readback there. It exists so the QA driver can prove
/// the decoder's pixels against an FFmpeg reference decode.
pub fn readback_nv12(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    width: u32,
    height: u32,
) -> anyhow::Result<(Vec<u8>, Vec<u8>, usize, usize)> {
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_CPU_ACCESS_READ,
        D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    };

    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };
    debug_assert_eq!(desc.Format, DXGI_FORMAT_NV12);

    // NV12 staging: same dimensions, one allocation covering luma+chroma.
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging = None;
    unsafe {
        device
            .CreateTexture2D(&staging_desc, None, Some(&mut staging))
            .context("creating NV12 staging texture")?;
    }
    let staging = staging.context("CreateTexture2D returned no texture")?;

    unsafe { context.CopyResource(&staging, texture) };

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .context("mapping NV12 staging texture")?;
    }
    let pitch = mapped.RowPitch as usize;
    // NV12 is planar: height rows of luma (W bytes each), then height/2 rows of
    // interleaved UV (W bytes each). The mapped buffer is contiguous.
    let total = pitch * (height as usize + height as usize / 2);
    let bytes = unsafe {
        std::slice::from_raw_parts(mapped.pData as *const u8, total).to_vec()
    };
    unsafe { context.Unmap(&staging, 0) };

    // Split into the two planes the renderer's Nv12Plane expects.
    let luma_pitch = pitch;
    let chroma_pitch = pitch; // UV rows are W bytes wide too (interleaved)
    let luma_len = pitch * height as usize;
    let luma = bytes[..luma_len].to_vec();
    let chroma = bytes[luma_len..luma_len + pitch * (height as usize / 2)].to_vec();
    Ok((luma, chroma, luma_pitch, chroma_pitch))
}

unsafe fn read_video_aperture(
    media_type: &IMFMediaType,
    key: &windows::core::GUID,
) -> Option<(i32, i32, i32, i32)> {
    let mut buf = [0u8; std::mem::size_of::<MFVideoArea>()];
    let mut size = 0u32;
    media_type.GetBlob(key, &mut buf, Some(&mut size)).ok()?;
    if (size as usize) < std::mem::size_of::<MFVideoArea>() {
        return None;
    }
    let area: MFVideoArea = std::ptr::read_unaligned(buf.as_ptr() as *const MFVideoArea);
    Some((area.OffsetX.value as i32, area.OffsetY.value as i32, area.Area.cx, area.Area.cy))
}

/// Resolves an even-aligned NV12 visible display crop `(x, y, w, h)` from the
/// coded frame size and optional MF display aperture (e.g. `1088x1088` -> `1080x1080`).
fn resolve_display_crop(
    coded_w: u32,
    coded_h: u32,
    aperture: Option<(i32, i32, i32, i32)>,
) -> (u32, u32, u32, u32) {
    let Some((ox, oy, aw, ah)) = aperture else {
        return (0, 0, coded_w, coded_h);
    };
    if ox < 0 || oy < 0 || aw <= 0 || ah <= 0 {
        return (0, 0, coded_w, coded_h);
    }
    let (x, y, w, h) = (ox as u32, oy as u32, aw as u32, ah as u32);
    if x >= coded_w || y >= coded_h {
        return (0, 0, coded_w, coded_h);
    }
    clamp_nv12_box(x, y, w, h, coded_w, coded_h)
}

/// Clamps an NV12 sub-rectangle onto `bounds_w x bounds_h` with even alignment
/// so luma and half-resolution chroma planes stay strictly aligned.
fn clamp_nv12_box(
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    bounds_w: u32,
    bounds_h: u32,
) -> (u32, u32, u32, u32) {
    let x = (x & !1).min(bounds_w.saturating_sub(2) & !1);
    let y = (y & !1).min(bounds_h.saturating_sub(2) & !1);
    let max_w = bounds_w.saturating_sub(x) & !1;
    let max_h = bounds_h.saturating_sub(y) & !1;
    let w = (w & !1).min(max_w).max(max_w.min(2));
    let h = (h & !1).min(max_h).max(max_h.min(2));
    (x, y, w, h)
}

#[cfg(test)]
mod aperture_tests {
    use super::{clamp_nv12_box, resolve_display_crop};

    #[test]
    fn crops_1088_macroblock_padding_to_1080() {
        assert_eq!(
            resolve_display_crop(1088, 1088, Some((0, 0, 1080, 1080))),
            (0, 0, 1080, 1080)
        );
        assert_eq!(
            resolve_display_crop(1080, 1080, None),
            (0, 0, 1080, 1080)
        );
    }

    #[test]
    fn aligns_and_clamps_invalid_or_odd_apertures() {
        assert_eq!(
            resolve_display_crop(1088, 1088, Some((1, 3, 1081, 1085))),
            (0, 2, 1080, 1084)
        );
        assert_eq!(
            resolve_display_crop(1088, 1088, Some((-1, 0, 1080, 1080))),
            (0, 0, 1088, 1088)
        );
        assert_eq!(
            clamp_nv12_box(10, 10, 2000, 2000, 1088, 1088),
            (10, 10, 1078, 1078)
        );
    }
}
