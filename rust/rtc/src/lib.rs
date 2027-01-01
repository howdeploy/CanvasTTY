//! System WebRTC and WebGL bindings. Built separately for wasm32-unknown-unknown.
use js_sys::{Array, Reflect, Uint8Array};
use std::cell::RefCell;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    HtmlCanvasElement, MediaStreamTrack, MessageEvent, Response, RtcDataChannel,
    RtcDataChannelState, RtcIceGatheringState, RtcPeerConnection, RtcPeerConnectionState,
    RtcRtpSender, RtcRtpTransceiver, RtcSdpType, RtcSessionDescriptionInit,
    WebGl2RenderingContext as Gl, WebGlFramebuffer, WebGlTexture,
};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace=["window","ipc"],js_name=postMessage)]
    fn report(msg: &str);
}
#[derive(Clone)]
enum Upload {
    Gl(Gl, WebGlTexture, WebGlFramebuffer),
    Image(web_sys::CanvasRenderingContext2d),
}
struct Surface {
    canvas: HtmlCanvasElement,
    upload: Upload,
    peer: RtcPeerConnection,
    channel: RtcDataChannel,
}
thread_local! {static VIEW:RefCell<Option<Surface>>=const{RefCell::new(None)};}
type Outcome = Result<(), JsValue>;
fn error(e: JsValue) {
    report(&format!(
        "error:{}",
        e.as_string().unwrap_or_else(|| "WebRTC unavailable".into())
    ))
}
fn use_surface(work: impl FnOnce(&Surface) -> Outcome) -> Outcome {
    VIEW.with_borrow(|slot| work(slot.as_ref().ok_or("not ready")?))
}
fn codecs(pc: &RtcPeerConnection) {
    let Ok(tx) = pc.get_transceivers().get(0).dyn_into::<RtcRtpTransceiver>() else {
        return;
    };
    if !Reflect::has(&tx, &"setCodecPreferences".into()).unwrap_or(false) {
        return;
    }
    let Some(info) = RtcRtpSender::get_capabilities("video") else {
        return;
    };
    let Ok(codecs) = Reflect::get(&info, &"codecs".into()) else {
        return;
    };
    let preferred = Array::new();
    let fallback = Array::new();
    for c in Array::from(&codecs).iter() {
        let h264 = Reflect::get(&c, &"mimeType".into())
            .ok()
            .and_then(|v| v.as_string())
            .is_some_and(|s| s.eq_ignore_ascii_case("video/h264"));
        if h264 {
            preferred.push(&c);
        } else {
            fallback.push(&c);
        }
    }
    if preferred.length() > 0 {
        tx.set_codec_preferences(&preferred.concat(&fallback));
    }
}
async fn start() -> Outcome {
    let window = web_sys::window().ok_or("window")?;
    let canvas: HtmlCanvasElement = window
        .document()
        .ok_or("document")?
        .get_element_by_id("screen")
        .ok_or("canvas")?
        .dyn_into()?;
    let opts = js_sys::Object::new();
    Reflect::set(&opts, &"antialias".into(), &false.into())?;
    Reflect::set(&opts, &"alpha".into(), &false.into())?;
    Reflect::set(&opts, &"preserveDrawingBuffer".into(), &true.into())?;
    let upload = if let Some(g) = canvas.get_context_with_context_options("webgl2", &opts)? {
        let gl: Gl = g.dyn_into()?;
        let tex = gl.create_texture().ok_or("texture")?;
        let read = gl.create_framebuffer().ok_or("framebuffer")?;
        gl.clear_color(0.035, 0.047, 0.075, 1.);
        gl.clear(Gl::COLOR_BUFFER_BIT);
        report("upload-webgl2");
        Upload::Gl(gl, tex, read)
    } else {
        // Some virtual displays support captureStream but expose no WebGL context.
        let ctx = canvas
            .get_context_with_context_options("2d", &opts)?
            .ok_or("Canvas unavailable")?
            .dyn_into()?;
        report("upload-imagedata");
        Upload::Image(ctx)
    };
    let stream = canvas.capture_stream_with_frame_request_rate(30.)?;
    let track = stream
        .get_video_tracks()
        .get(0)
        .dyn_into::<MediaStreamTrack>()?;
    let peer = RtcPeerConnection::new()?;
    peer.add_track_0(&track, &stream);
    codecs(&peer);
    let channel = peer.create_data_channel("input");
    let msg = Closure::<dyn FnMut(MessageEvent)>::new(|event: MessageEvent| {
        if let Some(text) = event.data().as_string().filter(|v| v.len() <= 40_000) {
            report(&format!("input:{text}"))
        }
    });
    channel.set_onmessage(Some(msg.as_ref().unchecked_ref()));
    msg.forget();
    let connected = Closure::<dyn FnMut()>::new(|| report("connected"));
    channel.set_onopen(Some(connected.as_ref().unchecked_ref()));
    connected.forget();
    let closed = Closure::<dyn FnMut()>::new(|| report("disconnect"));
    channel.set_onclose(Some(closed.as_ref().unchecked_ref()));
    closed.forget();
    let pc = peer.clone();
    let state = Closure::<dyn FnMut()>::new(move || {
        if matches!(
            pc.connection_state(),
            RtcPeerConnectionState::Failed
                | RtcPeerConnectionState::Closed
                | RtcPeerConnectionState::Disconnected
        ) {
            report("disconnect")
        }
    });
    peer.set_onconnectionstatechange(Some(state.as_ref().unchecked_ref()));
    state.forget();
    let pc = peer.clone();
    let gathered = Closure::<dyn FnMut()>::new(move || {
        if pc.ice_gathering_state() == RtcIceGatheringState::Complete
            && let Some(s) = pc.local_description()
        {
            report(&format!("offer:{}", s.sdp()))
        }
    });
    peer.set_onicegatheringstatechange(Some(gathered.as_ref().unchecked_ref()));
    gathered.forget();
    VIEW.with_borrow_mut(|slot| {
        *slot = Some(Surface {
            canvas,
            upload,
            peer: peer.clone(),
            channel,
        })
    });
    let offer = JsFuture::from(peer.create_offer())
        .await?
        .unchecked_into::<RtcSessionDescriptionInit>();
    JsFuture::from(peer.set_local_description(&offer)).await?;
    report("ready");
    Ok(())
}

#[wasm_bindgen(start)]
pub fn init() {
    spawn_local(async {
        if let Err(e) = start().await {
            error(e)
        }
    })
}
#[wasm_bindgen]
pub fn answer(sdp: &str) -> Outcome {
    if sdp.len() > 80_000 {
        return Err("invalid answer".into());
    }
    let description = RtcSessionDescriptionInit::new(RtcSdpType::Answer);
    description.set_sdp(sdp);
    use_surface(|s| {
        let set = s.peer.set_remote_description(&description);
        spawn_local(async move {
            if let Err(e) = JsFuture::from(set).await {
                error(e)
            }
        });
        Ok(())
    })
}
#[wasm_bindgen]
pub fn respond(data: &str) -> Outcome {
    use_surface(|s| {
        if s.channel.ready_state() == RtcDataChannelState::Open {
            s.channel.send_with_str(data)
        } else {
            Ok(())
        }
    })
}
async fn present(bytes: &Uint8Array, w: u32, h: u32) -> Outcome {
    if w == 0 || h == 0 || w.max(h) > 8192 || bytes.length() != w * h * 4 {
        return Err("frame size".into());
    }
    let (canvas, upload) = VIEW
        .with_borrow(|slot| slot.as_ref().map(|s| (s.canvas.clone(), s.upload.clone())))
        .ok_or("not ready")?;
    let scale = (1600. / w as f64).min(1000. / h as f64).min(1.);
    let size = |x: u32| (((x as f64 * scale) as u32) & !1).max(2);
    let (width, height) = (size(w), size(h));
    if canvas.width() != width || canvas.height() != height {
        canvas.set_width(width);
        canvas.set_height(height);
    }
    match upload {
        Upload::Image(ctx) => {
            let rgba = js_sys::Uint8ClampedArray::new_with_byte_offset_and_length(
                &bytes.buffer(),
                bytes.byte_offset(),
                bytes.length(),
            );
            let image = web_sys::ImageData::new_with_js_u8_clamped_array_and_sh(&rgba, w, h)?;
            if w == width && h == height {
                return ctx.put_image_data(&image, 0., 0.);
            }
            let promise = web_sys::window()
                .ok_or("window")?
                .create_image_bitmap_with_image_data(&image)?;
            let bitmap: web_sys::ImageBitmap = JsFuture::from(promise).await?.dyn_into()?;
            let result = ctx.draw_image_with_image_bitmap_and_dw_and_dh(
                &bitmap,
                0.,
                0.,
                f64::from(width),
                f64::from(height),
            );
            bitmap.close();
            result
        }
        Upload::Gl(gl, tex, read) => {
            gl.bind_texture(Gl::TEXTURE_2D, Some(&tex));
            gl.tex_parameteri(Gl::TEXTURE_2D, Gl::TEXTURE_MIN_FILTER, Gl::LINEAR as i32);
            gl.tex_image_2d_with_i32_and_i32_and_i32_and_format_and_type_and_opt_js_u8_array(
                Gl::TEXTURE_2D,
                0,
                Gl::RGBA as i32,
                w as i32,
                h as i32,
                0,
                Gl::RGBA,
                Gl::UNSIGNED_BYTE,
                Some(bytes),
            )?;
            gl.bind_framebuffer(Gl::READ_FRAMEBUFFER, Some(&read));
            gl.framebuffer_texture_2d(
                Gl::READ_FRAMEBUFFER,
                Gl::COLOR_ATTACHMENT0,
                Gl::TEXTURE_2D,
                Some(&tex),
                0,
            );
            gl.blit_framebuffer(
                0,
                h as i32,
                w as i32,
                0,
                0,
                0,
                width as i32,
                height as i32,
                Gl::COLOR_BUFFER_BIT,
                Gl::LINEAR,
            );
            if gl.get_error() != Gl::NO_ERROR {
                return Err("WebGL blit".into());
            }
            gl.flush();
            Ok(())
        }
    }
}
async fn frame() -> Outcome {
    let res: Response = JsFuture::from(web_sys::window().ok_or("window")?.fetch_with_str("/frame"))
        .await?
        .dyn_into()?;
    if !res.ok() {
        return Err("frame unavailable".into());
    }
    let body = JsFuture::from(res.array_buffer()?).await?;
    let bytes = Uint8Array::new(&body);
    if bytes.length() < 8 {
        return Err("short frame".into());
    }
    let mut sizes = [0; 8];
    bytes.subarray(0, 8).copy_to(&mut sizes);
    let w = u32::from_le_bytes(sizes[..4].try_into().unwrap());
    let h = u32::from_le_bytes(sizes[4..].try_into().unwrap());
    present(&bytes.subarray(8, bytes.length()), w, h).await?;
    report("ready");
    Ok(())
}
#[wasm_bindgen]
pub fn draw() {
    spawn_local(async {
        if let Err(e) = frame().await {
            error(e)
        }
    })
}

#[wasm_bindgen]
pub fn telemetry() -> Outcome {
    use_surface(|s| {
        let source = s.peer.get_stats();
        spawn_local(async move {
            let Ok(stats) = JsFuture::from(source).await else {
                return;
            };
            let Ok(Some(iter)) = js_sys::try_iter(&stats) else {
                return;
            };
            for pair in iter.flatten() {
                let entry = Array::from(&pair).get(1);
                let get =
                    |key: &str| Reflect::get(&entry, &key.into()).unwrap_or(JsValue::UNDEFINED);
                if get("type").as_string().as_deref() == Some("outbound-rtp") {
                    let codec = get("encoderImplementation")
                        .as_string()
                        .unwrap_or_else(|| "unreported".into());
                    let efficient = get("powerEfficientEncoder").as_bool();
                    report(&format!(
                        "encoder:{codec}, power efficient={efficient:?}, encoded={}",
                        get("framesEncoded").as_f64().unwrap_or_default()
                    ));
                }
            }
        });
        Ok(())
    })
}
