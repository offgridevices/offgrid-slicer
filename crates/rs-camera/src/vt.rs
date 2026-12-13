//! H.264 decoding with Apple's VideoToolbox (the hardware decoder on Apple
//! Silicon). This is the only module with `unsafe` code: every call into
//! CoreMedia, CoreVideo and VideoToolbox is a C function.
//!
//! Decoding is synchronous: with no decode flags set, VideoToolbox calls
//! the output callback before `VTDecompressionSessionDecodeFrame` returns
//! (documented behaviour), and we additionally wait for asynchronous
//! frames before the per-frame result slot goes out of scope.

use std::ffi::c_void;
use std::ptr::{self, NonNull};

use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_media::{
    CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMTime,
    CMVideoFormatDescriptionCreateFromH264ParameterSets, CMVideoFormatDescriptionGetDimensions,
    kCMBlockBufferAssureMemoryNowFlag,
};
use objc2_core_video::{
    CVImageBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVPixelBufferHeightKey, kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
    kCVPixelFormatType_32BGRA,
};
use objc2_video_toolbox::{
    VTDecodeFrameFlags, VTDecodeInfoFlags, VTDecompressionOutputCallbackRecord,
    VTDecompressionSession, VTSessionCopyProperty,
    kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder,
};

use crate::decode::{DecodedImage, bgra_to_rgba, scaled_size};
use crate::error::{Error, Result};

/// A VideoToolbox decompression session for one SPS/PPS pair.
pub struct Decoder {
    session: CFRetained<VTDecompressionSession>,
    format: CFRetained<CMFormatDescription>,
    coded: (u32, u32),
    hardware: Option<bool>,
}

/// Where the output callback leaves one frame's result.
struct Slot {
    result: Option<std::result::Result<DecodedImage, i32>>,
}

impl Decoder {
    /// Create a decoder for this SPS/PPS. Output frames are scaled (by the
    /// hardware) to at most `max_width` pixels wide, keeping the aspect.
    pub fn new(sps: &[u8], pps: &[u8], max_width: Option<u32>) -> Result<Self> {
        if sps.is_empty() || pps.is_empty() {
            return Err(Error::Protocol("empty SPS or PPS".into()));
        }
        let mut pointers = [NonNull::from(&sps[0]), NonNull::from(&pps[0])];
        let mut sizes = [sps.len(), pps.len()];
        let mut format: *const CMFormatDescription = ptr::null();
        // SAFETY: `pointers` and `sizes` are two-element arrays describing the
        // live `sps`/`pps` slices (CoreMedia copies the bytes); the out
        // pointer is a valid local. 4 = AVCC length-prefix size we produce.
        let status = unsafe {
            CMVideoFormatDescriptionCreateFromH264ParameterSets(
                None,
                2,
                NonNull::new(pointers.as_mut_ptr()).expect("array pointer"),
                NonNull::new(sizes.as_mut_ptr()).expect("array pointer"),
                4,
                NonNull::from(&mut format),
            )
        };
        check(status, "read the SPS/PPS")?;
        let format = NonNull::new(format.cast_mut()).ok_or(Error::Decoder {
            what: "read the SPS/PPS",
            status: 0,
        })?;
        // SAFETY: a CoreMedia "Create" function returned this object with a
        // +1 retain count that we now own.
        let format = unsafe { CFRetained::from_raw(format) };

        // SAFETY: `format` is a valid video format description.
        let dims = unsafe { CMVideoFormatDescriptionGetDimensions(&format) };
        let coded = (
            u32::try_from(dims.width).unwrap_or(0),
            u32::try_from(dims.height).unwrap_or(0),
        );
        let (out_w, out_h) = scaled_size(coded, max_width);

        let pixel_format = CFNumber::new_i32(kCVPixelFormatType_32BGRA as i32);
        let width = CFNumber::new_i32(i32::try_from(out_w).unwrap_or(i32::MAX));
        let height = CFNumber::new_i32(i32::try_from(out_h).unwrap_or(i32::MAX));
        // SAFETY: reading immutable CoreVideo key constants (extern statics
        // initialised by the framework before any code runs).
        let keys: [&CFString; 3] = unsafe {
            [
                kCVPixelBufferPixelFormatTypeKey,
                kCVPixelBufferWidthKey,
                kCVPixelBufferHeightKey,
            ]
        };
        let n = if (out_w, out_h) == coded { 1 } else { 3 };
        let attrs = CFDictionary::<CFString, CFNumber>::from_slices(
            &keys[..n],
            &[&*pixel_format, &*width, &*height][..n],
        );

        let record = VTDecompressionOutputCallbackRecord {
            decompressionOutputCallback: Some(output_callback),
            decompressionOutputRefCon: ptr::null_mut(),
        };
        let mut session: *mut VTDecompressionSession = ptr::null_mut();
        // SAFETY: all references are live CF objects of the documented types
        // (`attrs` maps CFString keys to CFNumber values); `record` is copied
        // by VideoToolbox; the out pointer is a valid local.
        let status = unsafe {
            VTDecompressionSession::create(
                None,
                &format,
                None,
                Some(attrs.as_opaque()),
                &record,
                NonNull::from(&mut session),
            )
        };
        check(status, "start a decoding session")?;
        let session = NonNull::new(session).ok_or(Error::Decoder {
            what: "start a decoding session",
            status: 0,
        })?;
        // SAFETY: "Create" rule again: we own this +1 reference.
        let session = unsafe { CFRetained::from_raw(session) };
        let hardware = using_hardware(&session);
        Ok(Self {
            session,
            format,
            coded,
            hardware,
        })
    }

    /// Size of the stream as encoded.
    pub fn coded_size(&self) -> (u32, u32) {
        self.coded
    }

    /// Whether VideoToolbox reports the hardware decoder in use.
    pub fn hardware(&self) -> Option<bool> {
        self.hardware
    }

    /// Decode one access unit (AVCC, 4-byte lengths). Returns `None` when
    /// the decoder dropped the frame.
    pub fn decode(&mut self, avcc: &[u8]) -> Result<Option<DecodedImage>> {
        if avcc.is_empty() {
            return Ok(None);
        }
        let mut block: *mut CMBlockBuffer = ptr::null_mut();
        // SAFETY: null memory block + default allocators make CoreMedia
        // allocate `avcc.len()` bytes it owns; the out pointer is a valid local.
        let status = unsafe {
            CMBlockBuffer::create_with_memory_block(
                None,
                ptr::null_mut(),
                avcc.len(),
                None,
                ptr::null(),
                0,
                avcc.len(),
                kCMBlockBufferAssureMemoryNowFlag,
                NonNull::from(&mut block),
            )
        };
        check(status, "allocate a sample")?;
        let block = NonNull::new(block).ok_or(Error::Decoder {
            what: "allocate a sample",
            status: 0,
        })?;
        // SAFETY: we own the +1 reference returned by the Create function.
        let block = unsafe { CFRetained::from_raw(block) };
        // SAFETY: copies `avcc.len()` bytes from the live slice into the
        // block, which was allocated with exactly that length.
        let status = unsafe {
            CMBlockBuffer::replace_data_bytes(
                NonNull::from(avcc).cast::<c_void>(),
                &block,
                0,
                avcc.len(),
            )
        };
        check(status, "fill a sample")?;

        let sizes = [avcc.len()];
        let mut sample: *mut CMSampleBuffer = ptr::null_mut();
        // SAFETY: one sample of `sizes[0]` bytes in `block`, described by our
        // format; no timing entries (null array with count 0); out pointer is
        // a valid local.
        let status = unsafe {
            CMSampleBuffer::create_ready(
                None,
                Some(&block),
                Some(&self.format),
                1,
                0,
                ptr::null(),
                1,
                sizes.as_ptr(),
                NonNull::from(&mut sample),
            )
        };
        check(status, "wrap a sample")?;
        let sample = NonNull::new(sample).ok_or(Error::Decoder {
            what: "wrap a sample",
            status: 0,
        })?;
        // SAFETY: we own the +1 reference returned by the Create function.
        let sample = unsafe { CFRetained::from_raw(sample) };

        let mut slot = Slot { result: None };
        let mut info = VTDecodeInfoFlags(0);
        // SAFETY: `slot` outlives the call and every callback for this frame:
        // with flags 0 the callback runs before `decode_frame` returns, and
        // `wait_for_asynchronous_frames` below covers any other case.
        let status = unsafe {
            let s = self.session.decode_frame(
                &sample,
                VTDecodeFrameFlags(0),
                (&raw mut slot).cast::<c_void>(),
                &mut info,
            );
            self.session.wait_for_asynchronous_frames();
            s
        };
        check(status, "decode a frame")?;
        match slot.result {
            Some(Ok(image)) => Ok(Some(image)),
            Some(Err(status)) => Err(Error::Decoder {
                what: "decode a frame",
                status,
            }),
            None => Ok(None), // dropped by the decoder
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: tearing down our own session once; nothing decodes on it
        // afterwards (the CFRetained releases it right after).
        unsafe { self.session.invalidate() };
    }
}

fn check(status: i32, what: &'static str) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(Error::Decoder { what, status })
    }
}

fn using_hardware(session: &VTDecompressionSession) -> Option<bool> {
    let mut value: *const CFType = ptr::null();
    // SAFETY: the key is a framework constant; the property is a CFBoolean
    // returned with +1 retain ("Copy" rule) into a valid local out pointer.
    let status = unsafe {
        VTSessionCopyProperty(
            session,
            kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder,
            None,
            (&raw mut value).cast::<c_void>(),
        )
    };
    let value = NonNull::new(value.cast_mut()).filter(|_| status == 0)?;
    // SAFETY: we own the +1 reference returned by the Copy function.
    let value = unsafe { CFRetained::from_raw(value) };
    value.downcast_ref::<CFBoolean>().map(CFBoolean::as_bool)
}

/// VideoToolbox's output callback; `frame_refcon` is the `Slot` passed to
/// `decode_frame`.
unsafe extern "C-unwind" fn output_callback(
    _session_refcon: *mut c_void,
    frame_refcon: *mut c_void,
    status: i32,
    _flags: VTDecodeInfoFlags,
    image: *mut CVImageBuffer,
    _pts: CMTime,
    _duration: CMTime,
) {
    // SAFETY: `frame_refcon` is the `&mut Slot` from `Decoder::decode`, which
    // is alive and not otherwise accessed until the decode call returns.
    let Some(slot) = (unsafe { frame_refcon.cast::<Slot>().as_mut() }) else {
        return;
    };
    // SAFETY: when non-null, `image` is a valid pixel buffer for the
    // duration of this callback.
    let image = unsafe { image.as_ref() };
    slot.result = match (status, image) {
        (0, Some(image)) => Some(copy_out(image)),
        (0, None) => None, // frame dropped
        (s, _) => Some(Err(s)),
    };
}

/// Copy a BGRA pixel buffer into a new RGBA image.
fn copy_out(pb: &CVImageBuffer) -> std::result::Result<DecodedImage, i32> {
    if CVPixelBufferGetPixelFormatType(pb) != kCVPixelFormatType_32BGRA {
        return Err(-6_680); // kCVReturnInvalidPixelFormat
    }
    // SAFETY: `pb` is a valid pixel buffer; lock/unlock are paired below.
    let status = unsafe { CVPixelBufferLockBaseAddress(pb, CVPixelBufferLockFlags::ReadOnly) };
    if status != 0 {
        return Err(status);
    }
    let (w, h, stride) = (
        CVPixelBufferGetWidth(pb),
        CVPixelBufferGetHeight(pb),
        CVPixelBufferGetBytesPerRow(pb),
    );
    let base = CVPixelBufferGetBaseAddress(pb).cast::<u8>().cast_const();
    let result = if base.is_null() || stride < w * 4 {
        Err(-6_661) // kCVReturnInvalidArgument
    } else {
        // SAFETY: while locked, a non-planar buffer's base address points to
        // `bytes_per_row * height` readable bytes.
        let src = unsafe { std::slice::from_raw_parts(base, stride * h) };
        Ok(bgra_to_rgba(src, w, h, stride))
    };
    // SAFETY: matches the lock above with the same flags.
    unsafe { CVPixelBufferUnlockBaseAddress(pb, CVPixelBufferLockFlags::ReadOnly) };
    result
}
