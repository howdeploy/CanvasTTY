use super::*;
use ::windows::{
    Win32::{
        Media::MediaFoundation::*,
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
    },
    core::{HRESULT, HSTRING, Interface},
};
use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
use std::{ffi::c_void, ptr};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
type Shutdown = unsafe extern "system" fn() -> HRESULT;
struct Session {
    _platform: Library,
    _reader: Library,
    shutdown: Option<Shutdown>,
}
impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            if let Some(done) = self.shutdown {
                let _ = done();
            }
            CoUninitialize();
        }
    }
}

pub struct Reader {
    inner: IMFSourceReader,
    _session: Session,
}

impl Reader {
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::start(path).map_err(|e| e.to_string())
    }
    fn start(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        // Some Windows editions omit Media Foundation. Loading it only on demand
        // lets all other features start normally on those systems.
        unsafe {
            let platform = Library::load_with_flags("mfplat.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)?;
            let read = Library::load_with_flags("mfreadwrite.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)?;
            let init =
                *platform.get::<unsafe extern "system" fn(u32, u32) -> HRESULT>(b"MFStartup\0")?;
            let stop = *platform.get::<Shutdown>(b"MFShutdown\0")?;
            let attributes = *platform
                .get::<unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT>(
                    b"MFCreateAttributes\0",
                )?;
            let media_type = *platform
                .get::<unsafe extern "system" fn(*mut *mut c_void) -> HRESULT>(
                    b"MFCreateMediaType\0",
                )?;
            let create = *read.get::<unsafe extern "system" fn(
                *const u16,
                *mut c_void,
                *mut *mut c_void,
            ) -> HRESULT>(b"MFCreateSourceReaderFromURL\0")?;
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let mut session = Session {
                _platform: platform,
                _reader: read,
                shutdown: None,
            };
            init(MF_VERSION, MFSTARTUP_FULL).ok()?;
            session.shutdown = Some(stop);
            let mut out = ptr::null_mut();
            attributes(&mut out, 2).ok()?;
            let config = IMFAttributes::from_raw(out);
            config.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            config.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            let file = HSTRING::from(path.as_os_str());
            create(file.as_ptr(), config.as_raw(), &mut out).ok()?;
            let source = IMFSourceReader::from_raw(out);
            source.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            source.SetStreamSelection(VIDEO, true)?;
            media_type(&mut out).ok()?;
            let rgb = IMFMediaType::from_raw(out);
            rgb.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            rgb.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            let native = source.GetNativeMediaType(VIDEO, 0)?;
            if let Ok(rate) = native.GetUINT64(&MF_MT_FRAME_RATE)
                && rate >> 32 != 0
                && rate as u32 != 0
            {
                rgb.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
            }
            source.SetCurrentMediaType(VIDEO, None, &rgb)?;
            if let Ok(extended) = source.cast::<IMFSourceReaderEx>() {
                for i in 0..16 {
                    let mut category = ::windows::core::GUID::zeroed();
                    let mut transform = None;
                    if extended
                        .GetTransformForStream(VIDEO, i, Some(&mut category), &mut transform)
                        .is_err()
                    {
                        break;
                    }
                    if category == MFT_CATEGORY_VIDEO_PROCESSOR
                        && let Some(transform) = transform
                        && let Ok(attributes) = transform.GetAttributes()
                    {
                        let result = attributes.SetUINT32(&MF_XVP_DISABLE_FRC, 1);
                        #[cfg(any(test, feature = "visual-tests"))]
                        if std::env::var_os("CANVASTTY_MEDIA_FIXTURE").is_some() {
                            eprintln!("Disable conversion {result:?}");
                        }
                        let _ = result;
                    }
                }
            }
            #[cfg(any(test, feature = "visual-tests"))]
            if std::env::var_os("CANVASTTY_MEDIA_FIXTURE").is_some() {
                let rate =
                    |t: &IMFMediaType| t.GetUINT64(&MF_MT_FRAME_RATE).map(|n| (n >> 32, n as u32));
                eprintln!(
                    "Source rate {:?}, output {:?}",
                    rate(&native),
                    rate(&source.GetCurrentMediaType(VIDEO)?)
                );
            }
            Ok(Self {
                inner: source,
                _session: session,
            })
        }
    }
    pub fn next(&mut self) -> Option<Frame> {
        // The source reader and every sample stay in this worker's COM apartment.
        unsafe {
            for _ in 0..16 {
                let mut sample = None;
                let mut flags = 0;
                let mut timestamp = 0;
                let status = self.inner.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut timestamp),
                    Some(&mut sample),
                );
                #[cfg(any(test, feature = "visual-tests"))]
                if std::env::var_os("CANVASTTY_MEDIA_FIXTURE").is_some() {
                    eprintln!(
                        "Media Foundation t={timestamp} flags={flags} result={status:?} duration={:?}",
                        sample.as_ref().and_then(|s| s.GetSampleDuration().ok())
                    );
                }
                status.ok()?;
                if flags & ((MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32)
                    != 0
                {
                    return None;
                }
                let Some(sample) = sample else { continue };
                let ty = self.inner.GetCurrentMediaType(VIDEO).ok()?;
                if ty.GetGUID(&MF_MT_SUBTYPE).ok()? != MFVideoFormat_RGB32 {
                    return None;
                }
                let wh = ty.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
                let size = size((wh >> 32) as usize, wh as u32 as usize).ok()?;
                let stride = ty
                    .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                    .map(|v| v as i32)
                    .unwrap_or(-((size[0] * 4) as i32));
                let delay = sample
                    .GetSampleDuration()
                    .map(|t| (t / 10000).clamp(1, 5000) as u32)
                    .unwrap_or(33);
                let buffer = sample.ConvertToContiguousBuffer().ok()?;
                let mut start = ptr::null_mut();
                let mut len = 0;
                buffer.Lock(&mut start, None, Some(&mut len)).ok()?;
                let result = if !start.is_null() && len <= 96 * 1024 * 1024 {
                    bgra(
                        std::slice::from_raw_parts(start, len as usize),
                        size,
                        stride.unsigned_abs() as usize,
                        stride < 0,
                    )
                } else {
                    None
                };
                buffer.Unlock().ok()?;
                return result.map(|image| (delay, [0, 0], image));
            }
        }
        None
    }
}
