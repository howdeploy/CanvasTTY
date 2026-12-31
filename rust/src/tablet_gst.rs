//! Linux CanvasLink. Use the system GStreamer WebRTC stack even if the distribution's WebKit lacks WebRTC.
use gst::{Element, Pipeline, Promise, State, prelude::*};
use gst_webrtc::{
    WebRTCDataChannel as Data, WebRTCICEGatheringState as Gathering, WebRTCSDPType as Sdp,
    WebRTCSessionDescription as Description,
};
use std::sync::Arc;
pub type Emit = Arc<dyn Fn(String) + Send + Sync>;

fn describe(pc: &Element, offer: bool, emit: Emit) {
    let field = if offer { "offer" } else { "answer" };
    let weak = pc.downgrade();
    let ready = Promise::with_change_func(move |r| {
        let Some(pc) = weak.upgrade() else { return };
        let Some(sdp) = r
            .ok()
            .flatten()
            .and_then(|s| s.get::<Description>(field).ok())
        else {
            emit(format!("error:no {field}"));
            return;
        };
        pc.emit_by_name::<()>("set-local-description", &[&sdp, &None::<Promise>]);
    });
    pc.emit_by_name::<()>(
        &format!("create-{field}"),
        &[&None::<gst::Structure>, &ready],
    );
}
fn remote(pc: &Element, sdp: &str, offer: bool, emit: Emit) -> Result<(), String> {
    if !sdp.starts_with("v=0") || sdp.len() > 80_000 {
        return Err("Invalid SDP".into());
    }
    let msg = gst_sdp::SDPMessage::parse_buffer(sdp.as_bytes()).map_err(|e| e.to_string())?;
    let sdp = Description::new(if offer { Sdp::Offer } else { Sdp::Answer }, msg);
    let weak = pc.downgrade();
    let applied = Promise::with_change_func(move |r| {
        if r.is_err() {
            emit("error:remote description".into());
            return;
        }
        if offer && let Some(p) = weak.upgrade() {
            describe(&p, false, emit);
        }
    });
    pc.emit_by_name::<()>("set-remote-description", &[&sdp, &applied]);
    Ok(())
}
struct Peer {
    pipeline: Pipeline,
    pc: Element,
}
impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(State::Null);
    }
}
impl Peer {
    fn new(spec: &str, tag: &'static str, emit: Emit) -> Result<Self, String> {
        gst::init().map_err(|e| e.to_string())?;
        let pipeline = gst::parse_launch(spec)
            .map_err(|e| e.to_string())?
            .downcast::<Pipeline>()
            .map_err(|_| "WebRTC pipeline")?;
        let pc = pipeline.by_name("rtc").ok_or("Missing webrtcbin")?;
        let messages = emit.clone();
        pipeline
            .bus()
            .ok_or("GStreamer bus")?
            .set_sync_handler(move |_, message| {
                if let gst::MessageView::Error(e) = message.view() {
                    messages(format!("error:{}", e.error()));
                }
                gst::BusSyncReply::Drop
            });
        pc.connect_notify(Some("ice-gathering-state"), move |pc, _| {
            if pc.property::<Gathering>("ice-gathering-state") == Gathering::Complete
                && let Some(d) = pc.property::<Option<Description>>("local-description")
                && let Ok(sdp) = d.sdp().as_text()
            {
                emit(format!("{tag}:{sdp}"));
            }
        });
        Ok(Self { pipeline, pc })
    }
    fn start(&self) -> Result<(), String> {
        self.pipeline
            .set_state(State::Playing)
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}
fn raw(w: i32, h: i32) -> gst::Caps {
    gst::Caps::builder("video/x-raw")
        .field("format", "RGBA")
        .field("width", w)
        .field("height", h)
        .field("framerate", gst::Fraction::new(15, 1))
        .build()
}
const VA: &str = "vapostproc ! video/x-raw(memory:VAMemory),format=NV12,width=[2,1600],height=[2,1000] ! vah264enc bitrate=2500 key-int-max=30";
const CUDA: &str = "cudaupload ! cudaconvertscale ! video/x-raw(memory:CUDAMemory),format=NV12,width=[2,1600],height=[2,1000] ! nvh264enc bitrate=2500 gop-size=30 zerolatency=true";
const H264: &str = "h264parse ! video/x-h264,profile=constrained-baseline ! rtph264pay pt=96 config-interval=-1 aggregate-mode=zero-latency ! application/x-rtp,media=video,encoding-name=H264,payload=96,clock-rate=90000";
const VP8: &str = "videoconvert ! videoscale add-borders=false ! video/x-raw,format=I420,width=[2,1600],height=[2,1000] ! vp8enc deadline=1 lag-in-frames=0 threads=2 cpu-used=8 keyframe-max-dist=30 target-bitrate=2500000 ! rtpvp8pay pt=96 picture-id-mode=15-bit ! application/x-rtp,media=video,encoding-name=VP8,payload=96,clock-rate=90000";

fn video_path() -> (&'static str, String) {
    for (name, codec) in [("nvh264enc", CUDA), ("vah264enc", VA)] {
        if gst::ElementFactory::find(name).is_none() {
            continue;
        }
        // The factory can be installed without a compatible driver or device.
        let spec = format!("{codec} ! {H264}");
        let Ok(test) = gst::parse_launch(&format!(
            "videotestsrc num-buffers=1 pattern=black ! video/x-raw,format=RGBA,width=320,height=200,framerate=15/1 ! {spec} ! fakesink sync=false"
        )) else {
            continue;
        };
        let ok = test.set_state(State::Playing).is_ok()
            && test
                .bus()
                .and_then(|bus| {
                    bus.timed_pop_filtered(
                        gst::ClockTime::from_mseconds(750),
                        &[gst::MessageType::Eos, gst::MessageType::Error],
                    )
                })
                .is_some_and(|m| m.type_() == gst::MessageType::Eos);
        let _ = test.set_state(State::Null);
        if ok {
            return (name, spec);
        }
    }
    ("vp8enc", VP8.into())
}

pub struct Sender {
    peer: Peer,
    channel: Data,
    source: gst_app::AppSrc,
    emit: Emit,
}
impl Sender {
    pub fn new(emit: Emit) -> Result<Self, String> {
        gst::init().map_err(|e| e.to_string())?;
        let (encoder, spec) = video_path();
        let pipeline = format!(
            "webrtcbin name=rtc bundle-policy=max-bundle appsrc name=desktop is-live=true do-timestamp=true format=time max-buffers=2 leaky-type=downstream ! {spec} ! rtc."
        );
        let peer = Peer::new(&pipeline, "offer", emit.clone())?;
        emit(format!("encoder:{encoder}"));
        let source = peer
            .pipeline
            .by_name("desktop")
            .ok_or("Missing appsrc")?
            .downcast::<gst_app::AppSrc>()
            .map_err(|_| "Invalid video source")?;
        source.set_caps(Some(&raw(320, 200)));
        peer.pipeline
            .set_state(State::Ready)
            .map_err(|e| e.to_string())?;
        let channel = peer
            .pc
            .emit_by_name::<Option<Data>>(
                "create-data-channel",
                &[&"input", &None::<gst::Structure>],
            )
            .ok_or("Missing data channel")?;
        let tx = emit.clone();
        channel.connect_on_open(move |_| tx("connected".into()));
        let tx = emit.clone();
        channel.connect_on_close(move |_| tx("disconnect".into()));
        let tx = emit.clone();
        channel.connect_on_message_string(move |_, body| {
            if let Some(text) = body.filter(|s| s.len() <= 65_536) {
                tx(format!("input:{text}"))
            }
        });
        peer.start()?;
        let sender = Self {
            peer,
            channel,
            source,
            emit,
        };
        sender.draw(vec![0; 320 * 200 * 4], 320, 200)?;

        describe(&sender.peer.pc, true, sender.emit.clone());
        Ok(sender)
    }
    #[cfg(feature = "visual-tests")]
    pub fn receiver(&self, sdp: &str) -> Result<Receiver, String> {
        Receiver::new(sdp, self.emit.clone())
    }
    pub fn answer(&self, sdp: &str) -> Result<(), String> {
        remote(&self.peer.pc, sdp, false, self.emit.clone())
    }
    pub fn respond(&self, text: &str) {
        self.channel.send_string(Some(text));
    }
    pub fn draw(&self, rgba: Vec<u8>, w: u32, h: u32) -> Result<(), String> {
        if w == 0
            || h == 0
            || w.max(h) > 8192
            || w * h > 12_000_000
            || rgba.len() != (w * h * 4) as usize
        {
            return Err("Invalid frame".into());
        }
        let caps = raw(w as i32, h as i32);
        if self.source.caps().as_ref() != Some(&caps) {
            self.source.set_caps(Some(&caps));
        }
        let mut buf = gst::Buffer::from_mut_slice(rgba);
        buf.get_mut()
            .unwrap()
            .set_duration(gst::ClockTime::from_mseconds(66));
        self.source.push_buffer(buf).map_err(|e| e.to_string())?;
        (self.emit)("ready".into());
        Ok(())
    }
}

#[cfg(feature = "visual-tests")]
pub struct Receiver {
    _peer: Peer,
}
#[cfg(feature = "visual-tests")]
impl Receiver {
    fn new(offer: &str, emit: Emit) -> Result<Self, String> {
        let decoder = if offer.contains("H264/90000") {
            "rtph264depay ! h264parse ! decodebin"
        } else {
            "rtpvp8depay ! vp8dec"
        };
        let peer = Peer::new(
            &format!(
                "webrtcbin name=rtc bundle-policy=max-bundle rtc. ! application/x-rtp,media=video ! {decoder} ! videoconvert ! video/x-raw,format=RGBA ! appsink name=monitor sync=false max-buffers=1 drop=true"
            ),
            "qa-answer",
            emit.clone(),
        )?;
        let tx = emit.clone();
        peer.pc.connect("on-data-channel", false, move |values| {
            if let Ok(dc) = values[1].get::<Data>() {
                let events = tx.clone();
                dc.connect_on_message_string(move |_, value| {
                    if let Some(reply) = value {
                        events(format!("qa-ack:{reply}"))
                    }
                });
                dc.connect_on_open(|dc| {
                    dc.send_string(Some(
                        r#"{"type":"text","text":"test message","seq":1,"id":"test-msg"}"#,
                    ))
                });
            }
            None
        });
        let tx = emit.clone();
        let sink = peer
            .pipeline
            .by_name("monitor")
            .unwrap()
            .downcast::<gst_app::AppSink>()
            .map_err(|_| "Missing appsink")?;
        let done = std::sync::atomic::AtomicBool::new(false);
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    if !done.load(std::sync::atomic::Ordering::Acquire) {
                        let caps = sample
                            .caps()
                            .and_then(|c| c.structure(0))
                            .ok_or(gst::FlowError::NotNegotiated)?;
                        let w = caps.get::<i32>("width").unwrap_or(0) as usize;
                        let h = caps.get::<i32>("height").unwrap_or(0) as usize;
                        let data = sample
                            .buffer()
                            .ok_or(gst::FlowError::Error)?
                            .map_readable()
                            .map_err(|_| gst::FlowError::Error)?;
                        let center = (h / 2 * w + w / 2) * 4;
                        if let Some(px) = data.as_slice().get(center..center + 4)
                            && px[0] > 180
                            && px[1] < 82
                            && px[2] < 98
                        {
                            tx(format!("qa-video:{w}x{h} center={px:?}"));
                            done.store(true, std::sync::atomic::Ordering::Release);
                        }
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        peer.start()?;
        remote(&peer.pc, offer, true, emit)?;
        Ok(Self { _peer: peer })
    }
}
