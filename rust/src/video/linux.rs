use super::*;
use gst::prelude::*;
pub struct Reader {
    pipeline: gst::Pipeline,
    sink: gst_app::AppSink,
    _file: std::fs::File,
}
impl Reader {
    pub fn open(path: &Path) -> Result<Self, String> {
        use std::os::fd::AsRawFd;
        gst::init().map_err(|e| e.to_string())?;
        let file = crate::material_text::regular(path)?;
        // NVDEC advertises CUDAMemory. Requiring system memory at decodebin
        // rejects that pad before negotiation can even reach the converter.
        let cuda = ["cudaupload", "cudaconvertscale", "cudadownload"]
            .iter()
            .all(|name| gst::ElementFactory::find(name).is_some());
        let convert = if cuda {
            "decodebin caps=video/x-raw(ANY) ! cudaupload ! cudaconvertscale ! video/x-raw(memory:CUDAMemory),format=RGBA ! cudadownload"
        } else {
            "decodebin ! videoconvert"
        };
        let pipeline=gst::parse_launch(&format!("fdsrc name=input ! {convert} ! video/x-raw,format=RGBA ! appsink name=picture sync=false max-buffers=1 drop=false"))
            .map_err(|e|e.to_string())?.downcast::<gst::Pipeline>().map_err(|_|"Invalid video pipeline")?;
        pipeline
            .by_name("input")
            .ok_or("No file source")?
            .set_property("fd", file.as_raw_fd());
        let sink = pipeline
            .by_name("picture")
            .and_then(|s| s.downcast::<gst_app::AppSink>().ok())
            .ok_or("No video sink")?;
        let reader = Self {
            pipeline,
            sink,
            _file: file,
        };
        reader
            .pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| e.to_string())?;
        Ok(reader)
    }
    pub fn next(&mut self) -> Option<Frame> {
        let sample = self.sink.try_pull_sample(gst::ClockTime::from_seconds(5))?;
        let format = sample.caps()?.structure(0)?;
        let dimensions = size(
            format.get::<i32>("width").ok()? as usize,
            format.get::<i32>("height").ok()? as usize,
        )
        .ok()?;
        let buffer = sample.buffer()?;
        let delay = buffer
            .duration()
            .map_or(33, |v| v.mseconds().clamp(1, 5000) as u32);
        let map = buffer.map_readable().ok()?;
        if map.len() != dimensions[0] * dimensions[1] * 4 {
            return None;
        }
        Some((
            delay,
            [0, 0],
            ColorImage::from_rgba_unmultiplied(dimensions, map.as_slice()),
        ))
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}
