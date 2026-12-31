//! Native page dialogs stay on the WebView thread until answered.
use crate::control::redact::masked_tail;
use eframe::egui::*;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};
type Answer = Box<dyn FnOnce(bool, &str)>;

struct Prompt {
    kind: &'static str,
    message: String,
    default_prompt: String,
    opened_at: i64,
    value: String,
    answer: Option<Answer>,
}
impl Drop for Prompt {
    fn drop(&mut self) {
        if let Some(reply) = self.answer.take() {
            reply(false, "")
        }
    }
}
#[derive(Default)]
pub struct Dialogs {
    current: Rc<RefCell<Option<Prompt>>>,
    stayed: std::cell::Cell<bool>,
    #[cfg(target_os = "macos")]
    delegate: Option<objc2::rc::Retained<mac::Delegate>>,
}
type Target = Weak<RefCell<Option<Prompt>>>;
fn enqueue(
    target: &Target,
    ctx: &Context,
    kind: &'static str,
    message: &str,
    initial: &str,
    answer: Answer,
) {
    let default_prompt: String = initial.chars().take(8192).collect();
    let mut item = Prompt {
        kind,
        message: message.chars().take(4096).collect(),
        value: default_prompt.clone(),
        default_prompt,
        opened_at: chrono::Utc::now().timestamp_millis(),
        answer: Some(answer),
    };
    if let Some(active) = target.upgrade()
        && let Ok(mut slot) = active.try_borrow_mut()
        && slot.is_none()
    {
        *slot = Some(item);
        ctx.request_repaint();
        return;
    }
    if let Some(answer) = item.answer.take() {
        answer(false, "")
    }
}
impl Dialogs {
    pub fn active(&self) -> bool {
        self.current.borrow().is_some()
    }
    pub fn summary(&self) -> Option<Value> {
        self.current.borrow().as_ref().map(|p| {
            json!({"type":p.kind,"message":masked_tail(&p.message,4096),
                "defaultPrompt":masked_tail(&p.default_prompt,8192),"openedAt":p.opened_at})
        })
    }
    pub fn take_stayed(&self) -> bool {
        self.stayed.take()
    }
    pub fn respond(&self, accept: bool, text: Option<&str>) -> Result<(), String> {
        if text.is_some_and(|s| s.encode_utf16().count() > 8192 || s.contains('\0')) {
            return Err("Invalid dialog text".into());
        }
        let Some(mut prompt) = self.current.take() else {
            return Err("No pending dialog".into());
        };
        self.stayed.set(prompt.kind == "beforeunload" && !accept);
        if let Some(done) = prompt.answer.take() {
            done(accept, text.unwrap_or(&prompt.value))
        }
        Ok(())
    }
    pub fn show(&self, ctx: &Context, id: u64, url: &str, l: usize) -> Option<bool> {
        let mut reply = None;
        let modal = {
            let mut pending = self.current.borrow_mut();
            let p = pending.as_mut()?;
            Modal::new(Id::new(("browser-dialog", id))).show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 55.).clamp(230., 436.));
                ui.heading(url);
                let leaving = p.kind == "beforeunload";
                ui.weak(if leaving {
                    [
                        "Покинуть страницу? Несохранённые данные могут пропасть.",
                        "Leave this page? Unsaved changes may be lost.",
                    ][l]
                } else {
                    ["Сообщение веб-страницы", "Message from this page"][l]
                });
                ScrollArea::vertical().max_height(140.).show(ui, |ui| {
                    ui.label(&p.message);
                });
                if p.kind == "prompt" {
                    ui.add(
                        TextEdit::singleline(&mut p.value)
                            .char_limit(8192)
                            .desired_width(f32::INFINITY),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .button(if leaving {
                            ["Покинуть", "Leave"][l]
                        } else {
                            "OK"
                        })
                        .clicked()
                    {
                        reply = Some(true)
                    }
                    if p.kind != "alert"
                        && ui
                            .button(if leaving {
                                ["Остаться", "Stay"][l]
                            } else {
                                ["Отмена", "Cancel"][l]
                            })
                            .clicked()
                    {
                        reply = Some(false)
                    }
                });
            })
        };
        let value = reply.or_else(|| modal.should_close().then_some(false))?;
        let ok = self.respond(value, None).is_ok();
        ctx.request_repaint();
        Some(ok)
    }
    pub fn bind(&mut self, web: &wry::WebView, ctx: &Context) -> Result<(), String> {
        let target = Rc::downgrade(&self.current);
        let ctx = ctx.clone();
        #[cfg(target_os = "macos")]
        {
            self.delegate = Some(mac::bind(web, ctx, target)?);
        }
        #[cfg(target_os = "linux")]
        {
            use webkit2gtk::{ScriptDialogType as Type, WebViewExt};
            use wry::WebViewExtUnix;
            web.webview().connect_script_dialog(move |_, dialog| {
                let kind = match dialog.dialog_type() {
                    Type::Alert => "alert",
                    Type::Prompt => "prompt",
                    Type::Confirm => "confirm",
                    Type::BeforeUnloadConfirm => "beforeunload",
                    _ => return false,
                };
                let message = dialog.message().unwrap_or_default();
                let initial = if kind == "prompt" {
                    dialog.prompt_get_default_text().unwrap_or_default()
                } else {
                    Default::default()
                };
                let held = dialog.clone();
                enqueue(
                    &target,
                    &ctx,
                    kind,
                    &message,
                    &initial,
                    Box::new(move |yes, value| {
                        if kind == "confirm" {
                            held.confirm_set_confirmed(yes)
                        } else if kind == "beforeunload" {
                            // WebKitGTK defines a confirmed before-unload dialog as "Stay".
                            held.confirm_set_confirmed(!yes)
                        }
                        if kind == "prompt" && yes {
                            held.prompt_set_text(value)
                        }
                        held.close();
                    }),
                );
                true
            });
        }
        #[cfg(windows)]
        {
            use webview2_com::{
                Microsoft::Web::WebView2::Win32::*, ScriptDialogOpeningEventHandler, take_pwstr,
            };
            use windows::core::{PCWSTR, PWSTR};
            use wry::WebViewExtWindows;
            let view = web.webview();
            restrict_frame_permissions(&view).map_err(|e| e.to_string())?;
            // WebView2 retains the handler and the deferral until Complete is called.
            unsafe {
                let mut token = 0i64;
                view.add_ScriptDialogOpening(
                    &ScriptDialogOpeningEventHandler::create(Box::new(move |_, args| {
                        let Some(args) = args else { return Ok(()) };
                        let mut k = COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT;
                        args.Kind(&mut k)?;
                        let kind = match k {
                            COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT => "alert",
                            COREWEBVIEW2_SCRIPT_DIALOG_KIND_PROMPT => "prompt",
                            COREWEBVIEW2_SCRIPT_DIALOG_KIND_CONFIRM => "confirm",
                            COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD => "beforeunload",
                            _ => return Ok(()),
                        };
                        let mut buf = PWSTR::null();
                        args.Message(&mut buf)?;
                        let message = take_pwstr(buf);
                        let mut initial = String::new();
                        if kind == "prompt" {
                            buf = PWSTR::null();
                            args.DefaultText(&mut buf)?;
                            initial = take_pwstr(buf);
                        }
                        let defer = args.GetDeferral()?;
                        enqueue(
                            &target,
                            &ctx,
                            kind,
                            &message,
                            &initial,
                            Box::new(move |yes, value| {
                                if yes {
                                    if kind == "prompt" {
                                        let text: Vec<u16> =
                                            value.encode_utf16().chain([0]).collect();
                                        if args.SetResultText(PCWSTR(text.as_ptr())).is_err() {
                                            let _ = defer.Complete();
                                            return;
                                        }
                                    }
                                    let _ = args.Accept();
                                }
                                let _ = defer.Complete();
                            }),
                        );
                        Ok(())
                    })),
                    &mut token,
                )
                .map_err(|e| e.to_string())?;
                view.Settings()
                    .and_then(|s| s.SetAreDefaultScriptDialogsEnabled(false))
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
fn restrict_frame_permissions(
    view: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2,
) -> windows::core::Result<()> {
    use webview2_com::{
        FrameCreatedEventHandler, FramePermissionRequestedEventHandler,
        Microsoft::Web::WebView2::Win32::*, PermissionRequestedEventHandler, take_pwstr,
    };
    use windows::core::{Interface, PWSTR};
    let frames = Rc::new(std::cell::Cell::new(false));
    let status = frames.clone();
    // Frame3 receives requests from descendants before they bubble to the page handler.
    unsafe {
        if let Ok(host) = view.cast::<ICoreWebView2_4>() {
            host.add_FrameCreated(
                &FrameCreatedEventHandler::create(Box::new(move |_, args| {
                    let Some(frame) = args
                        .and_then(|a| a.Frame().ok())
                        .and_then(|f| f.cast::<ICoreWebView2Frame3>().ok())
                    else {
                        status.set(false);
                        return Ok(());
                    };
                    let denied =
                        FramePermissionRequestedEventHandler::create(Box::new(|_, args| {
                            if let Some(args) = args {
                                if let Ok(scope) =
                                    args.cast::<ICoreWebView2PermissionRequestedEventArgs3>()
                                {
                                    scope.SetSavesInProfile(false)?;
                                }
                                args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                                args.SetHandled(true)?;
                            }
                            Ok(())
                        }));
                    if frame.add_PermissionRequested(&denied, &mut 0).is_err() {
                        status.set(false);
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
            frames.set(true);
        }
        view.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(move |sender, args| {
                let Some(args) = args else { return Ok(()) };
                let mut decision = COREWEBVIEW2_PERMISSION_STATE_DENY;
                args.State(&mut decision)?;
                args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                let Ok(scope) = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() else {
                    return Ok(());
                };
                scope.SetSavesInProfile(false)?;
                if !frames.get() || decision == COREWEBVIEW2_PERMISSION_STATE_DENY {
                    return Ok(());
                }
                let Some(sender) = sender else { return Ok(()) };
                let mut raw = PWSTR::null();
                sender.Source(&mut raw)?;
                let page = take_pwstr(raw);
                let mut raw = PWSTR::null();
                args.Uri(&mut raw)?;
                let requester = take_pwstr(raw);
                if crate::browser::same_permission_origin(&page, &requester) {
                    args.SetState(decision)?;
                }
                Ok(())
            })),
            &mut 0,
        )
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use block2::DynBlock;
    use objc2::{
        DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
        rc::Retained,
        runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject, Sel},
    };
    use objc2_foundation::NSString;
    use objc2_web_kit::{
        WKFrameInfo, WKMediaCaptureType, WKPermissionDecision, WKSecurityOrigin, WKUIDelegate,
        WKWebView,
    };
    use wry::WebViewExtMacOS;

    pub struct State {
        ctx: Context,
        target: Target,
        prior: Option<Retained<ProtocolObject<dyn WKUIDelegate>>>,
    }
    define_class!(
        #[unsafe(super(NSObject))]
        #[name="CanvasTTYBrowserDialogs"]
        #[thread_kind=MainThreadOnly]
        #[ivars=State]
        pub struct Delegate;
        unsafe impl NSObjectProtocol for Delegate{
            #[unsafe(method(respondsToSelector:))]
            fn responds(&self,s:Sel)->bool{
                let here:bool=unsafe{msg_send![super(self),respondsToSelector:s]};
                here||self.ivars().prior.as_ref().is_some_and(|d|d.respondsToSelector(s))
            }
        }
        impl Delegate{
            // Preserve Wry's file picker, permission and popup handlers.
            #[unsafe(method(forwardingTargetForSelector:))]
            fn forward(&self,_selector:Sel)->*mut AnyObject{
                self.ivars().prior.as_ref().map_or(std::ptr::null_mut(),|v|Retained::as_ptr(v).cast_mut().cast())
            }
        }
        unsafe impl WKUIDelegate for Delegate{
            #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
            fn media(&self,view:&WKWebView,origin:&WKSecurityOrigin,frame:&WKFrameInfo,kind:WKMediaCaptureType,done:&DynBlock<dyn Fn(WKPermissionDecision)>){
                // WKUIDelegate supplies the frame and origin omitted by Wry's permission callback.
                unsafe {
                    let page = view.URL().and_then(|url|url.absoluteString()).map(|s|s.to_string());
                    let port = origin.port();
                    let port = if port>0 {format!(":{port}")} else {String::new()};
                    let requester = format!("{}://{}{}",origin.protocol(),origin.host(),port);
                    if frame.isMainFrame()
                        && page.is_some_and(|s|crate::browser::same_permission_origin(&s,&requester))
                        && let Some(prior) = &self.ivars().prior
                        && prior.respondsToSelector(objc2::sel!(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))
                    {
                        prior.webView_requestMediaCapturePermissionForOrigin_initiatedByFrame_type_decisionHandler(view,origin,frame,kind,done);
                    } else {
                        done.call((WKPermissionDecision::Deny,));
                    }
                }
            }
            #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
            fn alert(&self,_view:&WKWebView,message:&NSString,_frame:&WKFrameInfo,done:&DynBlock<dyn Fn()>){
                let done=done.copy();let state=self.ivars();
                enqueue(&state.target,&state.ctx,"alert",&message.to_string(),"",Box::new(move|_,_|done.call(())));
            }
            #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
            fn confirm(&self,_view:&WKWebView,message:&NSString,_frame:&WKFrameInfo,done:&DynBlock<dyn Fn(Bool)>){
                let done=done.copy();let state=self.ivars();
                enqueue(&state.target,&state.ctx,"confirm",&message.to_string(),"",Box::new(move|yes,_|done.call((Bool::new(yes),))));
            }
            #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
            fn prompt(&self,_view:&WKWebView,message:&NSString,initial:Option<&NSString>,_frame:&WKFrameInfo,done:&DynBlock<dyn Fn(*mut NSString)>){
                let done=done.copy();let state=self.ivars();
                enqueue(&state.target,&state.ctx,"prompt",&message.to_string(),&initial.map(ToString::to_string).unwrap_or_default(),Box::new(move|yes,value|{
                    let value=yes.then(||NSString::from_str(value));
                    done.call((value.as_ref().map_or(std::ptr::null_mut(),|v|Retained::as_ptr(v).cast_mut()),))
                }));
            }
        }
    );
    pub fn bind(
        web: &wry::WebView,
        ctx: Context,
        target: Target,
    ) -> Result<Retained<Delegate>, String> {
        let mtm = MainThreadMarker::new().ok_or("WebKit requires the main thread")?;
        let wk = web.webview();
        // WKWebView's delegate is weak. The tab owns this proxy and keeps Wry's delegate alive.
        unsafe {
            let prior = wk.UIDelegate();
            let instance = mtm
                .alloc::<Delegate>()
                .set_ivars(State { target, ctx, prior });
            let delegate: Retained<Delegate> = msg_send![super(instance), init];
            wk.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            Ok(delegate)
        }
    }
}

#[cfg(test)]
#[test]
fn cancel_before_unload_restores_the_page_and_never_exports_live_input() {
    let dialogs = Dialogs::default();
    let target = Rc::downgrade(&dialogs.current);
    enqueue(
        &target,
        &Context::default(),
        "beforeunload",
        "Leave?",
        "",
        Box::new(|yes, _| assert!(!yes)),
    );
    assert_eq!(dialogs.summary().unwrap()["type"], "beforeunload");
    dialogs.respond(false, None).unwrap();
    assert!(dialogs.take_stayed());
    assert!(!dialogs.take_stayed());
    enqueue(
        &target,
        &Context::default(),
        "prompt",
        "Name",
        "Original",
        Box::new(|_, _| {}),
    );
    dialogs.current.borrow_mut().as_mut().unwrap().value = "private user input".to_owned();
    let snapshot = dialogs.summary().unwrap();
    assert_eq!(snapshot["defaultPrompt"], "Original");
    assert!(snapshot["openedAt"].is_i64());
    assert!(!snapshot.to_string().contains("private"));
    assert!(dialogs.respond(true, Some(&"😀".repeat(4097))).is_err());
}

#[cfg(test)]
#[test]
fn pending_native_callbacks_are_completed_once() {
    let dialogs = Dialogs::default();
    let target = Rc::downgrade(&dialogs.current);
    let replies = Rc::new(RefCell::new(Vec::new()));
    for n in 0..3 {
        let captured = replies.clone();
        enqueue(
            &target,
            &Context::default(),
            "prompt",
            "page",
            "default",
            Box::new(move |yes, v| captured.borrow_mut().push((n, yes, v.to_owned()))),
        );
        if n == 1 {
            assert!(dialogs.respond(true, Some("bad\0value")).is_err());
            dialogs.respond(true, Some("answer")).unwrap();
            assert!(dialogs.respond(true, None).is_err());
        }
    }
    drop(dialogs);
    assert_eq!(
        *replies.borrow(),
        vec![
            (1, false, String::new()),
            (0, true, "answer".into()),
            (2, false, String::new())
        ]
    );
}
