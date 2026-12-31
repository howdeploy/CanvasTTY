use super::*;
use objc2::{
    class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_foundation::{NSNumber, NSString, NSURL};
use std::{ffi::c_void, ptr};

type Raw = *const c_void;
#[repr(C)]
#[derive(Clone, Copy)]
struct CMTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}
#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    fn CMSampleBufferGetImageBuffer(sample: Raw) -> Raw;
    fn CMSampleBufferGetDuration(sample: Raw) -> CMTime;
}
#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: &'static NSString;
    fn CVPixelBufferLockBaseAddress(buf: Raw, flags: usize) -> i32;
    fn CVPixelBufferUnlockBaseAddress(buf: Raw, flags: usize) -> i32;
    fn CVPixelBufferGetWidth(buf: Raw) -> usize;
    fn CVPixelBufferGetHeight(buf: Raw) -> usize;
    fn CVPixelBufferGetBytesPerRow(buf: Raw) -> usize;
    fn CVPixelBufferGetBaseAddress(buf: Raw) -> *const u8;
    fn CVPixelBufferGetDataSize(buf: Raw) -> usize;
    fn CVPixelBufferGetPixelFormatType(buf: Raw) -> u32;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: Raw);
}
#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVMediaTypeVideo: &'static NSString;
}
const BGRA: u32 = u32::from_be_bytes(*b"BGRA");
struct Asset {
    reader: Retained<AnyObject>,
    output: Retained<AnyObject>,
}
impl Asset {
    pub fn open(path: &Path) -> Result<Self, String> {
        let url = NSURL::from_file_path(path).ok_or("Invalid video path")?;
        // Reader owns the track output. The per-frame sample is released before the next pull.
        autoreleasepool(|_| unsafe {
            let asset: Retained<AnyObject> = msg_send![class!(AVURLAsset),URLAssetWithURL:&*url,options:ptr::null::<AnyObject>()];
            let tracks: Retained<AnyObject> =
                msg_send![&asset, tracksWithMediaType:AVMediaTypeVideo];
            let track: Option<Retained<AnyObject>> = msg_send![&tracks, firstObject];
            let track = track.ok_or("AVFoundation cannot open this video track")?;
            let reader: Option<Retained<AnyObject>> = msg_send![class!(AVAssetReader),assetReaderWithAsset:&*asset,error:ptr::null_mut::<*mut AnyObject>()];
            let reader = reader.ok_or("Cannot create AVAssetReader")?;
            let format = NSNumber::new_u32(BGRA);
            let options: Retained<AnyObject> = msg_send![class!(NSDictionary),dictionaryWithObject:&*format,forKey:kCVPixelBufferPixelFormatTypeKey];
            let output: Retained<AnyObject> = msg_send![class!(AVAssetReaderTrackOutput),assetReaderTrackOutputWithTrack:&*track,outputSettings:&*options];
            let _: () = msg_send![&output,setAlwaysCopiesSampleData:false];
            let compatible: bool = msg_send![&reader,canAddOutput:&*output];
            if !compatible {
                return Err("Unsupported video output".into());
            }
            let _: () = msg_send![&reader,addOutput:&*output];
            let ok: bool = msg_send![&reader, startReading];
            if !ok {
                return Err("Cannot start reading the video".into());
            }
            Ok(Self { reader, output })
        })
    }
    pub fn next(&mut self) -> Option<Frame> {
        autoreleasepool(|_| unsafe {
            let sample: Raw = msg_send![&self.output, copyNextSampleBuffer];
            if sample.is_null() {
                return None;
            }
            let time = CMSampleBufferGetDuration(sample);
            let delay = if time.timescale > 0 && time.value > 0 {
                (time.value as f64 * 1000. / time.timescale as f64)
                    .round()
                    .clamp(1., 5000.) as u32
            } else {
                33
            };
            let buf = CMSampleBufferGetImageBuffer(sample);
            let image = pixels(buf);
            CFRelease(sample);
            image.map(|image| (delay, [0, 0], image))
        })
    }
}
impl Drop for Asset {
    fn drop(&mut self) {
        unsafe {
            let _: () = msg_send![&self.reader, cancelReading];
        }
    }
}

// The caller owns the sample or receives the buffer in a synchronous callback.
unsafe fn pixels(buf: Raw) -> Option<ColorImage> {
    unsafe {
        if !buf.is_null()
            && CVPixelBufferGetPixelFormatType(buf) == BGRA
            && CVPixelBufferLockBaseAddress(buf, 1) == 0
        {
            let ptr = CVPixelBufferGetBaseAddress(buf);
            let len = CVPixelBufferGetDataSize(buf);
            let output = if !ptr.is_null() && len <= 96 * 1024 * 1024 {
                size(CVPixelBufferGetWidth(buf), CVPixelBufferGetHeight(buf))
                    .ok()
                    .and_then(|dimensions| {
                        bgra(
                            std::slice::from_raw_parts(ptr, len),
                            dimensions,
                            CVPixelBufferGetBytesPerRow(buf),
                            false,
                        )
                    })
            } else {
                None
            };
            CVPixelBufferUnlockBaseAddress(buf, 1);
            output
        } else {
            None
        }
    }
}

#[path = "vp9.rs"]
mod vp9;

pub struct Reader(Source);
enum Source {
    Asset(Asset),
    Vp9(Box<vp9::Decoder>),
}
impl Reader {
    pub fn open(path: &Path) -> Result<Self, String> {
        if super::webm::is_webm(path) {
            return vp9::Decoder::open(path).map(|v| Self(Source::Vp9(Box::new(v))));
        }
        Asset::open(path).map(|asset| Self(Source::Asset(asset)))
    }
    pub fn next(&mut self) -> Option<Frame> {
        match &mut self.0 {
            Source::Asset(v) => v.next(),
            Source::Vp9(v) => v.next(),
        }
    }
}
