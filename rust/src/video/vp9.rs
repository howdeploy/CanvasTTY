//! VP9 profile 0 WebM through VideoToolbox, using the same BGRA upload as MP4.
use super::*;
use matroska_demuxer::{Frame as Packet, MatroskaFile};
use objc2_foundation::NSData;
use std::fs::File;
const CODEC: u32 = u32::from_be_bytes(*b"vp09");
const NIL: Raw = ptr::null();
#[repr(C)]
struct Timing {
    duration: CMTime,
    pts: CMTime,
    dts: CMTime,
}
#[repr(C)]
struct Output {
    callback: unsafe extern "C" fn(Raw, *mut c_void, i32, u32, Raw, CMTime, CMTime),
    context: Raw,
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    static kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms: &'static NSString;
    fn CMVideoFormatDescriptionCreate(
        a: Raw,
        codec: u32,
        w: i32,
        h: i32,
        ext: Raw,
        out: *mut Raw,
    ) -> i32;
    fn CMBlockBufferCreateWithMemoryBlock(
        a: Raw,
        mem: Raw,
        len: usize,
        allocator: Raw,
        custom: Raw,
        offset: usize,
        size: usize,
        flags: u32,
        out: *mut Raw,
    ) -> i32;
    fn CMBlockBufferReplaceDataBytes(src: Raw, block: Raw, offset: usize, len: usize) -> i32;
    fn CMSampleBufferCreateReady(
        a: Raw,
        block: Raw,
        format: Raw,
        samples: isize,
        count: isize,
        timing: *const Timing,
        entries: isize,
        sizes: *const usize,
        out: *mut Raw,
    ) -> i32;
}
#[link(name = "VideoToolbox", kind = "framework")]
unsafe extern "C" {
    fn VTRegisterSupplementalVideoDecoderIfAvailable(codec: u32);
    fn VTDecompressionSessionCreate(
        a: Raw,
        format: Raw,
        options: Raw,
        attributes: Raw,
        record: *const Output,
        out: *mut Raw,
    ) -> i32;
    fn VTDecompressionSessionDecodeFrame(
        session: Raw,
        sample: Raw,
        flags: u32,
        context: *mut c_void,
        info: *mut u32,
    ) -> i32;
    fn VTDecompressionSessionInvalidate(session: Raw);
    #[cfg(any(test, feature = "visual-tests"))]
    fn VTSessionCopyProperty(session: Raw, key: Raw, allocator: Raw, out: *mut Raw) -> i32;
    #[cfg(any(test, feature = "visual-tests"))]
    static kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder: Raw;
}
#[cfg(any(test, feature = "visual-tests"))]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFBooleanGetValue(value: Raw) -> u8;
}

struct Owned(Raw);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            CFRelease(self.0);
        }
    }
}
fn create(f: impl FnOnce(*mut Raw) -> i32) -> Result<Owned, String> {
    let mut raw = NIL;
    let error = f(&mut raw);
    if error != 0 || raw.is_null() {
        return Err(format!("VideoToolbox ({error})"));
    }
    Ok(Owned(raw))
}
unsafe extern "C" fn complete(
    _: Raw,
    target: *mut c_void,
    status: i32,
    flags: u32,
    buf: Raw,
    _: CMTime,
    _: CMTime,
) {
    if status == 0 && flags & 2 == 0 && !target.is_null() {
        // Both asynchronous and temporal decoding are off. The output is valid only during this call.
        unsafe {
            *target.cast::<Option<ColorImage>>() = pixels(buf);
        }
    }
}

pub(super) struct Decoder {
    file: MatroskaFile<File>,
    packet: Packet,
    track: u64,
    scale: u64,
    duration: u64,
    format: Owned,
    session: Owned,
}

fn advance(file: &mut MatroskaFile<File>, packet: &mut Packet, track: u64) -> bool {
    while file.next_frame(packet).unwrap_or(false) {
        if packet.track == track {
            return !packet.data.is_empty() && packet.data.len() <= 20 * 1024 * 1024;
        }
    }
    false
}

fn configuration(data: &[u8]) -> Option<[u8; 12]> {
    // Version 1 vpcC. A profile-0 keyframe carries the color space after its sync word.
    if data.len() < 5 || data[0] & 0xfc != 0x80 || data[1..4] != [0x49, 0x83, 0x42] {
        return None;
    }
    let full = (data[4] >> 4) & 1;
    let (primaries, transfer, matrix) = match data[4] >> 5 {
        1 | 3 => (6, 6, 6),
        2 => (1, 1, 1),
        4 => (7, 7, 7),
        5 => (9, 14, 9),
        _ => (2, 2, 2),
    };
    Some([
        1,
        0,
        0,
        0,
        0,
        10,
        0x82 | full,
        primaries,
        transfer,
        matrix,
        0,
        0,
    ])
}
impl Decoder {
    pub(super) fn open(path: &Path) -> Result<Self, String> {
        let mut file =
            MatroskaFile::open(crate::material_text::regular(path)?).map_err(|e| e.to_string())?;
        let track = file
            .tracks()
            .iter()
            .find(|t| t.video().is_some() && t.codec_id() == "V_VP9")
            .ok_or("No VP9 track")?;
        let video = track.video().ok_or("No WebM video")?;
        let [w, h] = size(
            video.pixel_width().get() as usize,
            video.pixel_height().get() as usize,
        )?;
        let duration = track.default_duration().map_or(33_333_333, |d| d.get());
        let track = track.track_number().get();
        let scale = file.info().timestamp_scale().get();
        let mut packet = Packet::default();
        if !advance(&mut file, &mut packet, track) {
            return Err("No WebM frame".into());
        }
        let config = configuration(&packet.data).ok_or("Unsupported VP9 profile")?;
        // All objects passed as CFDictionaryRef are immutable Foundation dictionaries.
        let (format, session) = autoreleasepool(|_| unsafe {
            if objc2::available!(macos = 11.0) {
                VTRegisterSupplementalVideoDecoderIfAvailable(CODEC);
            }
            let atom = NSString::from_str("vpcC");
            let data = NSData::with_bytes(&config);
            let atoms: Retained<AnyObject> =
                msg_send![class!(NSDictionary),dictionaryWithObject:&*data,forKey:&*atom];
            let ext: Retained<AnyObject> = msg_send![class!(NSDictionary),dictionaryWithObject:&*atoms,forKey:kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms];
            let format = create(|out| {
                CMVideoFormatDescriptionCreate(
                    NIL,
                    CODEC,
                    w as i32,
                    h as i32,
                    Retained::as_ptr(&ext).cast(),
                    out,
                )
            })?;
            let pixel = NSNumber::new_u32(BGRA);
            let attributes: Retained<AnyObject> = msg_send![class!(NSDictionary),dictionaryWithObject:&*pixel,forKey:kCVPixelBufferPixelFormatTypeKey];
            let cb = Output {
                callback: complete,
                context: NIL,
            };
            let session = create(|out| {
                VTDecompressionSessionCreate(
                    NIL,
                    format.0,
                    NIL,
                    Retained::as_ptr(&attributes).cast(),
                    &cb,
                    out,
                )
            })?;
            #[cfg(any(test, feature = "visual-tests"))]
            if let Ok(value) = create(|out| {
                VTSessionCopyProperty(
                    session.0,
                    kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder,
                    NIL,
                    out,
                )
            }) {
                eprintln!(
                    "VideoToolbox VP9 hardware={}",
                    CFBooleanGetValue(value.0) != 0
                );
            }
            Ok::<_, String>((format, session))
        })?;
        Ok(Self {
            file,
            packet,
            track,
            scale,
            duration,
            format,
            session,
        })
    }
    pub(super) fn next(&mut self) -> Option<Frame> {
        loop {
            let n = self.packet.data.len();
            if n == 0 {
                return None;
            }
            let time = |t: u64| CMTime {
                value: t.min(i64::MAX as u64) as i64,
                timescale: 1_000_000_000,
                flags: 1,
                epoch: 0,
            };
            let pts = time(self.packet.timestamp.checked_mul(self.scale)?);
            let duration = self
                .packet
                .duration
                .and_then(|d| d.checked_mul(self.scale))
                .unwrap_or(self.duration);
            let timing = Timing {
                duration: time(duration),
                pts,
                dts: pts,
            };
            let mut result: Option<ColorImage> = None;
            // The block owns a copy. No pointers into the demuxer's reusable packet outlive the call.
            unsafe {
                let block = create(|out| {
                    CMBlockBufferCreateWithMemoryBlock(NIL, NIL, n, NIL, NIL, 0, n, 1, out)
                })
                .ok()?;
                if CMBlockBufferReplaceDataBytes(self.packet.data.as_ptr().cast(), block.0, 0, n)
                    != 0
                {
                    return None;
                }
                let sample = create(|out| {
                    CMSampleBufferCreateReady(
                        NIL,
                        block.0,
                        self.format.0,
                        1,
                        1,
                        &timing,
                        1,
                        &n,
                        out,
                    )
                })
                .ok()?;
                if VTDecompressionSessionDecodeFrame(
                    self.session.0,
                    sample.0,
                    0,
                    (&raw mut result).cast(),
                    ptr::null_mut(),
                ) != 0
                {
                    return None;
                }
            }
            let show = !self.packet.is_invisible;
            let timestamp = self.packet.timestamp;
            let next = advance(&mut self.file, &mut self.packet, self.track);
            if !next {
                self.packet.data.clear();
            }
            if show && let Some(image) = result {
                let delay = self
                    .packet
                    .timestamp
                    .checked_sub(timestamp)
                    .and_then(|d| d.checked_mul(self.scale))
                    .filter(|&n| next && n > 0)
                    .unwrap_or(duration);
                return Some(((delay / 1_000_000).clamp(1, 5000) as u32, [0, 0], image));
            }
            if !next {
                return None;
            }
        }
    }
}
impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            VTDecompressionSessionInvalidate(self.session.0);
        }
    }
}

#[test]
fn vp9_config_needs_a_supported_key_frame() {
    assert!(configuration(&[0x82, 0x49, 0x83, 0x42, 0x40]).is_some());
    assert!(configuration(&[0x86, 0x49, 0x83, 0x42, 0x40]).is_none());
    assert!(configuration(&[0x82, 0, 0, 0, 0]).is_none());
}
