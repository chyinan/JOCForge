// pattern: Imperative Shell
//! Pointer and unwind boundary for the native ABI in include/jocforge_pcm.h.
#![allow(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]

use jocforge_pipeline::pcm_stream::{
    ChannelLayout, CodecRateProfile, EncodedAccessUnit, JocReconstructionLayout, PcmEncoderSession,
    PcmStreamConfig, PullResult, SelectedDrcProfile,
};
use std::{
    ffi::{CStr, c_char},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice,
};

const OK: i32 = 0;
const NEED_INPUT: i32 = 1;
const FINISHED: i32 = 2;
const BACKPRESSURE: i32 = 3;
const ERROR: i32 = -1;
const PANIC: i32 = -2;

#[repr(C)]
pub struct JocforgePcmConfig {
    channel_layout: *const c_char,
    channel_order: *const c_char,
    line_drc: *const c_char,
    rf_drc: *const c_char,
    sample_rate: u32,
    codec_rate_kbps: u32,
    joc_layout: u8,
    dialnorm: i8,
}

#[repr(C)]
pub struct JocforgePcmError {
    message: [u8; 256],
}

#[repr(C)]
pub struct JocforgePcmAu {
    data: *const u8,
    size: usize,
    pts_samples: u64,
    epoch: u64,
    valid_samples: u32,
    skip_samples: u32,
}

// Rust 1.85 cannot derive Default for the borrowed byte pointer.
impl Default for JocforgePcmAu {
    fn default() -> Self {
        Self {
            data: ptr::null(),
            size: 0,
            pts_samples: 0,
            epoch: 0,
            valid_samples: 0,
            skip_samples: 0,
        }
    }
}

#[repr(C)]
pub struct JocforgePcmLatency {
    codec_delay_samples: u32,
    callback_lookahead_samples: u32,
    first_live_au_input_frames: u32,
    steady_programme_lookahead_samples: u32,
    first_au_produced_at_frames: u64,
    first_au_pulled_at_frames: u64,
    last_live_lookahead_frames: u64,
    accepted_frames: u64,
    delivered_aus: u64,
    has_produced: u8,
    has_pulled: u8,
    has_live_lookahead: u8,
    first_au_produced_after_finish: u8,
}

pub struct JocforgePcmEncoder {
    // Taking the session during each call retires it automatically on panic.
    session: Option<PcmEncoderSession>,
    channels: usize,
    exposed: Option<EncodedAccessUnit>,
}

type Status = Result<i32, String>;

// SAFETY: the optional error output is writable and exclusive during the call.
unsafe fn guard(error: *mut JocforgePcmError, operation: impl FnOnce() -> Status) -> i32 {
    let outcome = catch_unwind(AssertUnwindSafe(operation));
    let (status, message) = match &outcome {
        Ok(Ok(status)) => (*status, ""),
        Ok(Err(message)) => (ERROR, message.as_str()),
        Err(_) => (PANIC, "encoder panicked"),
    };
    // SAFETY: the caller supplies either null or one writable error struct.
    if !error.is_null() {
        let mut result = JocforgePcmError { message: [0; 256] };
        let mut end = message.len().min(result.message.len() - 1);
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        result.message[..end].copy_from_slice(&message.as_bytes()[..end]);
        // SAFETY: initializes the caller's writable output without reading its previous value.
        unsafe { error.write(result) };
    }
    status
}

// SAFETY: the caller provides a valid unique handle and writable optional error.
unsafe fn with_session(
    handle: *mut JocforgePcmEncoder,
    error: *mut JocforgePcmError,
    operation: impl FnOnce(&mut JocforgePcmEncoder, &mut PcmEncoderSession) -> Status,
) -> i32 {
    // SAFETY: the exported entry point preserves guard and handle contracts.
    unsafe {
        guard(error, || {
            let handle = handle.as_mut().ok_or("null encoder")?;
            let mut session = handle.session.take().ok_or("encoder retired after panic")?;
            let result = operation(handle, &mut session);
            handle.session = Some(session);
            result
        })
    }
}

// SAFETY: nonnull must point to a NUL-terminated byte string valid for this borrow.
unsafe fn text<'a>(raw: *const c_char) -> Result<&'a str, String> {
    if raw.is_null() {
        return Err("missing configuration string".into());
    }
    // SAFETY: validated nullness, and the caller guarantees termination and lifetime.
    unsafe { CStr::from_ptr(raw) }
        .to_str()
        .map_err(|error| error.to_string())
}

// SAFETY: raw must designate count initialized, aligned elements for this borrow.
unsafe fn elements<'a, T>(raw: *const T, count: usize) -> Result<&'a [T], String> {
    if count == 0 {
        return Ok(&[]);
    }
    if raw.is_null() || !raw.is_aligned() || count > (isize::MAX as usize) / size_of::<T>() {
        return Err("invalid input buffer or extent".into());
    }
    // SAFETY: size and alignment are checked; caller guarantees readable allocation and lifetime.
    Ok(unsafe { slice::from_raw_parts(raw, count) })
}

/// # Safety
/// Pointers, strings, buffers and exclusive handle access follow the supplied C header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jocforge_pcm_open(
    config: *const JocforgePcmConfig,
    out: *mut *mut JocforgePcmEncoder,
    error: *mut JocforgePcmError,
) -> i32 {
    // SAFETY: caller provides the configuration, strings, optional error and writable handle slot.
    unsafe {
        guard(error, || {
            if out.is_null() {
                return Err("null encoder output".into());
            }
            out.write(ptr::null_mut());
            let config = config.as_ref().ok_or("null configuration")?;
            let channel_layout = text(config.channel_layout)?
                .parse::<ChannelLayout>()
                .map_err(|e| e.to_string())?;
            let channel_order = if config.channel_order.is_null() {
                None
            } else {
                Some(
                    text(config.channel_order)?
                        .split(',')
                        .map(str::parse)
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|e| format!("{e}"))?,
                )
            };
            let drc = |name| {
                SelectedDrcProfile::from_xml_value(name)
                    .ok_or_else(|| format!("unknown DRC profile {name}"))
            };
            let session = PcmEncoderSession::new(PcmStreamConfig {
                channel_layout,
                channel_order,
                sample_rate: config.sample_rate,
                joc_layout: JocReconstructionLayout::from_joc_dmx_config_idx(config.joc_layout)
                    .ok_or("invalid JOC layout index")?,
                codec_rate: CodecRateProfile::from_kbps(config.codec_rate_kbps)
                    .ok_or("invalid carrier bitrate")?,
                dialnorm: config.dialnorm,
                line_drc: drc(text(config.line_drc)?)?,
                rf_drc: drc(text(config.rf_drc)?)?,
            })
            .map_err(|e| e.to_string())?;
            out.write(Box::into_raw(Box::new(JocforgePcmEncoder {
                session: Some(session),
                channels: channel_layout.speakers().len(),
                exposed: None,
            })));
            Ok(OK)
        })
    }
}

/// # Safety
/// The handle is null or a live handle produced by open. It is destroyed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jocforge_pcm_destroy(handle: *mut JocforgePcmEncoder) {
    if !handle.is_null() {
        // SAFETY: open issued this allocation; ownership returns exactly once.
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(handle) })));
    }
}

/// # Safety
/// samples holds frames times the configured channel count floats. consumed is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jocforge_pcm_push_interleaved(
    handle: *mut JocforgePcmEncoder,
    samples: *const f32,
    frames: usize,
    consumed: *mut usize,
    error: *mut JocforgePcmError,
) -> i32 {
    // SAFETY: all borrows stay within the call and the host provides disjoint input/output buffers.
    unsafe {
        with_session(handle, error, |handle, session| {
            if consumed.is_null() {
                return Err("missing consumed frame count".into());
            }
            consumed.write(0);
            let length = frames
                .checked_mul(handle.channels)
                .ok_or("sample count overflow")?;
            let count = session
                .push_interleaved(elements(samples, length)?)
                .map_err(|e| e.to_string())?;
            consumed.write(count);
            Ok(if count < frames { BACKPRESSURE } else { OK })
        })
    }
}

/// # Safety
/// planes holds channels readable pointers, each providing frames floats. consumed is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jocforge_pcm_push_planar(
    handle: *mut JocforgePcmEncoder,
    planes: *const *const f32,
    channels: usize,
    frames: usize,
    consumed: *mut usize,
    error: *mut JocforgePcmError,
) -> i32 {
    // SAFETY: the header specifies each borrowed array extent and exclusive output buffer.
    unsafe {
        with_session(handle, error, |handle, session| {
            if consumed.is_null() {
                return Err("missing consumed frame count".into());
            }
            consumed.write(0);
            if channels != handle.channels {
                return Err("wrong number of input planes".into());
            }
            let planes = elements(planes, channels)?
                .iter()
                .map(|&p| elements(p, frames))
                .collect::<Result<Vec<_>, _>>()?;
            let count = session.push_planar(&planes).map_err(|e| e.to_string())?;
            consumed.write(count);
            Ok(if count < frames { BACKPRESSURE } else { OK })
        })
    }
}

/// # Safety
/// out is writable. Its returned bytes are borrowed until invalidation as described in the header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jocforge_pcm_pull(
    handle: *mut JocforgePcmEncoder,
    out: *mut JocforgePcmAu,
    error: *mut JocforgePcmError,
) -> i32 {
    // SAFETY: out and error are writable and disjoint from the live handle.
    unsafe {
        with_session(handle, error, |handle, session| {
            if out.is_null() {
                return Err("missing access unit output".into());
            }
            out.write(JocforgePcmAu::default());
            handle.exposed = None;
            match session.pull().map_err(|e| e.to_string())? {
                PullResult::AccessUnit(au) => {
                    out.write(JocforgePcmAu {
                        data: au.bytes.as_ptr(),
                        size: au.bytes.len(),
                        pts_samples: au.pts_samples,
                        epoch: au.epoch,
                        valid_samples: au.valid_samples,
                        skip_samples: au.skip_samples,
                    });
                    handle.exposed = Some(au);
                    Ok(OK)
                }
                PullResult::NeedInput => Ok(NEED_INPUT),
                PullResult::Finished => Ok(FINISHED),
            }
        })
    }
}

/// # Safety
/// handle and error follow the C header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jocforge_pcm_finish(
    handle: *mut JocforgePcmEncoder,
    error: *mut JocforgePcmError,
) -> i32 {
    // SAFETY: the caller grants exclusive handle access.
    unsafe {
        with_session(handle, error, |_, session| {
            session.finish().map(|()| OK).map_err(|e| e.to_string())
        })
    }
}

/// # Safety
/// handle and error follow the C header. Previously borrowed packet bytes are invalidated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jocforge_pcm_cancel(
    handle: *mut JocforgePcmEncoder,
    error: *mut JocforgePcmError,
) -> i32 {
    // SAFETY: the caller grants exclusive handle access.
    unsafe {
        with_session(handle, error, |handle, session| {
            handle.exposed = None;
            session.cancel();
            Ok(OK)
        })
    }
}

/// # Safety
/// handle and error follow the C header. Previously borrowed packet bytes are invalidated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jocforge_pcm_reset(
    handle: *mut JocforgePcmEncoder,
    error: *mut JocforgePcmError,
) -> i32 {
    // SAFETY: reset uses the same exclusive handle contract as seek.
    unsafe { jocforge_pcm_seek(handle, 0, error) }
}

/// # Safety
/// handle and error follow the C header. Previously borrowed packet bytes are invalidated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jocforge_pcm_seek(
    handle: *mut JocforgePcmEncoder,
    origin_samples: u64,
    error: *mut JocforgePcmError,
) -> i32 {
    // SAFETY: the caller grants exclusive handle access.
    unsafe {
        with_session(handle, error, |handle, session| {
            handle.exposed = None;
            session
                .seek(origin_samples)
                .map(|()| OK)
                .map_err(|e| e.to_string())
        })
    }
}

/// # Safety
/// out is a writable latency struct. handle and error follow the C header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jocforge_pcm_latency(
    handle: *mut JocforgePcmEncoder,
    out: *mut JocforgePcmLatency,
    error: *mut JocforgePcmError,
) -> i32 {
    // SAFETY: output is a caller-owned non-aliasing struct.
    unsafe {
        with_session(handle, error, |_, session| {
            if out.is_null() {
                return Err("missing latency output".into());
            }
            let delay = session.latency();
            out.write(JocforgePcmLatency {
                codec_delay_samples: delay.codec_delay_samples,
                callback_lookahead_samples: delay.callback_lookahead_samples,
                first_live_au_input_frames: delay.first_live_au_input_frames,
                steady_programme_lookahead_samples: delay.steady_programme_lookahead_samples,
                first_au_produced_at_frames: delay.first_au_produced_at_frames.unwrap_or_default(),
                first_au_pulled_at_frames: delay.first_au_pulled_at_frames.unwrap_or_default(),
                last_live_lookahead_frames: delay.last_live_lookahead_frames.unwrap_or_default(),
                accepted_frames: session.accepted_frames(),
                delivered_aus: session.delivered_aus(),
                has_produced: u8::from(delay.first_au_produced_at_frames.is_some()),
                has_pulled: u8::from(delay.first_au_pulled_at_frames.is_some()),
                has_live_lookahead: u8::from(delay.last_live_lookahead_frames.is_some()),
                first_au_produced_after_finish: u8::from(
                    delay.first_au_produced_after_finish.unwrap_or_default(),
                ),
            });
            Ok(OK)
        })
    }
}
