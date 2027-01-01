#[path = "canvaslink_install.rs"]
mod install;
use crate::{
    device_protocol::{DENIED, State},
    *,
};
use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};
use serde_json::Value;
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use tiny_http::{Header, Method, Request, Response, Server};

fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_loopback() || v.is_private() || v.is_link_local(),
        IpAddr::V6(v) => v.is_loopback() || v.to_ipv4_mapped().is_some_and(|v| private(v.into())),
    }
}
pub(super) fn header<'a>(r: &'a Request, key: &'static str) -> Option<&'a str> {
    r.headers()
        .iter()
        .find(|h| h.field.equiv(key))
        .map(|h| h.value.as_str())
}
pub(super) fn request_json(
    req: &mut Request,
    route: &str,
    tablet: bool,
) -> crate::pairing::Result<Value> {
    use std::io::Read;
    let body = if req.method() == &Method::Get && route == "/g2/discover" && !tablet {
        Value::Null
    } else if req.method() == &Method::Post
        && header(req, "Content-Type").is_some_and(|s| {
            s.split(';')
                .next()
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"))
        })
    {
        let limit = match route {
            "/g2/link" => 1_901_024,
            "/channel" => 140_000,
            _ => 8192,
        };
        let n = req.body_length().filter(|n| *n <= limit).ok_or(DENIED)?;
        let mut bytes = vec![];
        req.as_reader()
            .take(n as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| DENIED)?;
        if bytes.len() != n {
            return Err(DENIED);
        }
        serde_json::from_slice(&bytes).map_err(|_| DENIED)?
    } else {
        return Err(DENIED);
    };
    Ok(body)
}
fn http(
    mut req: Request,
    state: &Arc<Mutex<State>>,
    addr: SocketAddr,
    tablet: bool,
    ctx: &Context,
) {
    let mut process = || -> crate::pairing::Result<(u16, Value)> {
        let host = header(&req, "Host").ok_or(DENIED)?.to_ascii_lowercase();
        let from = req
            .remote_addr()
            .map(SocketAddr::ip)
            .filter(|ip| private(*ip))
            .ok_or(DENIED)?;
        if host != addr.to_string()
            && host != format!("canvastty.local:{}", addr.port())
            && !(addr.ip().is_loopback() && host == format!("localhost:{}", addr.port()))
        {
            return Err(DENIED);
        }
        if tablet && header(&req, "Origin").is_some() {
            return Err(DENIED);
        }
        if !tablet && req.method() == &Method::Options {
            return Ok((204, Value::Null));
        }
        let route = req.url().to_owned();
        let body = request_json(&mut req, &route, tablet)?;
        let result = State::device_request(state, from, &route, body)?;
        let s = state.lock().map_err(|_| DENIED)?;
        if !s.events.is_empty() || !s.approved && s.name().is_some() {
            ctx.request_repaint();
        }
        Ok((200, result))
    };
    let result = process();
    respond_json(req, result, !tablet);
}
pub(super) fn respond_json(req: Request, result: crate::pairing::Result<(u16, Value)>, cors: bool) {
    let (status, value) = result.unwrap_or_else(|_| (403, json!({"error":"request-rejected"})));
    let mut response = Response::from_data(if status == 204 {
        vec![]
    } else {
        serde_json::to_vec(&value).unwrap_or_default()
    })
    .with_status_code(status);
    for (k, v) in [
        ("Content-Type", "application/json"),
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
        ("Referrer-Policy", "no-referrer"),
    ] {
        response.add_header(Header::from_bytes(k, v).unwrap())
    }
    if cors {
        for (k, v) in [
            ("Access-Control-Allow-Origin", "*"),
            ("Access-Control-Allow-Headers", "Authorization,Content-Type"),
            ("Access-Control-Allow-Methods", "GET,POST,OPTIONS"),
        ] {
            response.add_header(Header::from_bytes(k, v).unwrap())
        }
    }
    let _ = req.respond(response);
}
struct Host {
    addr: SocketAddr,
    shared: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    dns: Option<ServiceDaemon>,
    tablet: bool,
}
impl Host {
    fn start(ctx: &Context, bind: SocketAddr, tablet: bool) -> Result<Self, String> {
        if !private(bind.ip()) || (!bind.ip().is_loopback() && bind.port() == 0) {
            return Err("Нужен локальный адрес".into());
        }
        let server = Server::http(bind).map_err(|e| e.to_string())?;
        let addr = server.server_addr().to_ip().ok_or("Нет адреса")?;
        let shared = Arc::new(Mutex::new(State::new(format!("http://{addr}"), tablet)?));
        let stop = Arc::new(AtomicBool::new(false));
        let dns = if addr.ip().is_loopback() {
            None
        } else {
            let mdns = ServiceDaemon::new().map_err(|e| e.to_string())?;
            let register = || -> mdns_sd::Result<()> {
                mdns.disable_interface(IfKind::All)?;
                mdns.enable_interface(IfKind::Addr(addr.ip()))?;
                let ip = addr.ip().to_string();
                let service = ServiceInfo::new(
                    if tablet {
                        "_canvaslink._tcp.local."
                    } else {
                        "_canvastty._tcp.local."
                    },
                    if tablet {
                        "CanvasLink CanvasTTY"
                    } else {
                        "CanvasTTY"
                    },
                    "canvastty.local.",
                    ip.as_str(),
                    addr.port(),
                    &[("v", "2"), ("ipv4", ip.as_str()), ("host", "canvastty")][..],
                )?;
                mdns.register(service)
            };
            if let Err(e) = register() {
                let _ = mdns.shutdown();
                return Err(e.to_string());
            }
            Some(mdns)
        };
        let server = Arc::new(server);
        for _ in 0..if tablet { 1 } else { 2 } {
            let server = server.clone();
            let state = shared.clone();
            let flag = stop.clone();
            let context = ctx.clone();
            thread::Builder::new()
                .name("canvastty-device".into())
                .spawn(move || {
                    while !flag.load(Ordering::Acquire) {
                        match server.recv_timeout(Duration::from_millis(240)) {
                            Ok(Some(req)) => http(req, &state, addr, tablet, &context),
                            Ok(None) => (),
                            Err(_) => break,
                        }
                    }
                })
                .map_err(|e| {
                    stop.store(true, Ordering::Release);
                    e.to_string()
                })?;
        }
        Ok(Self {
            addr,
            shared,
            stop,
            dns,
            tablet,
        })
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(m) = self.dns.take() {
            let _ = m.shutdown();
        }
        if let Ok(mut s) = self.shared.lock() {
            s.revoke();
        }
    }
}

#[derive(Default)]
pub struct Devices {
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    cast: Option<crate::tablet::Cast>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    input: crate::openani::RemoteInput,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    release: bool,
    host: Option<Host>,
    addresses: Vec<(String, Ipv4Addr)>,
    selected: usize,
    notice: String,
    granted: HashMap<u64, Weak<session::Events>>,
    pub popup: bool,
    pub request: Option<Value>,
    last: Option<Instant>,
}
impl Devices {
    pub fn tablet_active(&self) -> bool {
        self.host.as_ref().is_some_and(|h| h.tablet)
    }
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub fn input(&mut self, ctx: &Context, raw: &mut RawInput, blocked: bool) {
        if self.release {
            self.input.release(raw);
            self.release = false;
        }
        if let Some(view) = self.cast.as_mut() {
            if raw.events.iter().any(|e|matches!(e,Event::Key{key:Key::Escape,pressed:true,modifiers,..} if modifiers.ctrl&&modifiers.alt)){
                self.stop();return;
            }
            let allowed = self.host.as_ref().is_some_and(|h| {
                h.shared
                    .try_lock()
                    .is_ok_and(|s| s.approved && !s.expired())
            });
            view.input(
                &mut self.input,
                raw,
                raw.screen_rect.unwrap_or_else(|| ctx.screen_rect()),
                blocked || !allowed,
            );
        }
    }
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub fn cast(&mut self, ctx: &Context, frame: &eframe::Frame, blocked: bool) {
        let Some(host) = &self.host else { return };
        if !host.tablet {
            return;
        }
        let Ok(mut state) = host.shared.try_lock() else {
            return;
        };
        if !state.approved || state.expired() {
            if self.cast.take().is_some() {
                self.release = true
            }
            return;
        }
        if self.cast.is_none() {
            match crate::tablet::Cast::new(frame, ctx) {
                Ok(view) => self.cast = Some(view),
                Err(e) => {
                    self.notice = e;
                    state.revoke();
                    return;
                }
            }
        }
        if let Some(cast) = &mut self.cast
            && let Err(e) = cast.update(ctx, &mut state, blocked)
        {
            self.notice = e;
            state.revoke();
            self.cast = None;
            self.release = true;
        }
    }
    pub fn busy(&self) -> bool {
        self.popup || self.request.is_some()
    }
    fn stop(&mut self) {
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if self.cast.take().is_some() {
            self.release = true;
        }
        self.host = None;
        self.granted.clear();
        self.request = None;
        self.notice.clear();
        self.last = None;
    }
    fn list(&mut self) {
        let previous = self.addresses.get(self.selected).map(|v| v.1);
        self.addresses = vec![("USB · 127.0.0.1".into(), Ipv4Addr::LOCALHOST)];
        if let Ok(interfaces) = if_addrs::get_if_addrs() {
            for item in interfaces {
                if let IpAddr::V4(ip) = item.ip()
                    && (ip.is_private() || ip.is_link_local())
                {
                    self.addresses.push((format!("{} · {ip}", item.name), ip));
                }
            }
        }
        self.selected = self
            .addresses
            .iter()
            .position(|(_, ip)| Some(*ip) == previous)
            .unwrap_or_default();
    }
    pub fn controls(
        &mut self,
        ui: &mut Ui,
        cards: &[Card],
        prefs: &Value,
        tablet: bool,
        l: usize,
        route: &mut Option<crate::companion::Route>,
    ) {
        #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
        if tablet {
            ui.weak(
                [
                    "Для трансляции необходима сборка с WebKitGTK.",
                    "Streaming requires a WebKitGTK build.",
                ][l],
            );
            return;
        }
        let port = if tablet { 3499 } else { 3481 };
        if self.addresses.is_empty() {
            self.list()
        }
        if self.host.is_some() && self.host.as_ref().unwrap().tablet != tablet {
            ui.weak(
                [
                    "Отключите другое устройство перед сменой режима.",
                    "Disconnect the other device before switching.",
                ][l],
            );
            if ui.button(["Отключить", "Disconnect"][l]).clicked() {
                self.stop()
            }
            return;
        }
        let c = controls::palette(prefs);
        ui.spacing_mut().item_spacing = vec2(9., 10.);
        ui.add_space(10.);
        controls::card(ui, c, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() * 0.42).max(110.));
                    ui.label(
                        RichText::new(if tablet {
                            ["Доступ с Android", "Android access"][l]
                        } else {
                            ["Очки Even G2", "Even G2 glasses"][l]
                        })
                        .font(fonts::strong(12.)),
                    );
                    ui.small(if tablet {
                        [
                            "Управление окном CanvasTTY с планшета",
                            "Control CanvasTTY from your tablet",
                        ][l]
                    } else {
                        ["Доступ к выбранным сеансам", "Share selected sessions"][l]
                    });
                });
                ui.vertical(|ui| {
                    if let Some(i) = controls::segments(
                        ui,
                        c,
                        &[["Вкл", "On"][l], ["Выкл", "Off"][l]],
                        Some(usize::from(self.host.is_none())),
                        2,
                    ) {
                        if i == 1 {
                            self.stop()
                        } else if self.host.is_none() {
                            self.notice.clear();
                            let bind =
                                SocketAddr::new(self.addresses[self.selected].1.into(), port);
                            match Host::start(ui.ctx(), bind, tablet) {
                                Ok(h) => self.host = Some(h),
                                Err(e) => self.notice = e,
                            }
                        }
                    }
                });
            });
            if self.host.is_none() {
                ui.horizontal_wrapped(|ui| {
                    let width = (ui.available_width() - 126.).max(115.);
                    ComboBox::from_id_salt("interface")
                        .width(width)
                        .selected_text(&self.addresses[self.selected].0)
                        .show_ui(ui, |ui| {
                            for (i, (name, _)) in self.addresses.iter().enumerate() {
                                ui.selectable_value(&mut self.selected, i, name);
                            }
                        });
                    if ui
                        .add(crate::skin::glyph_button(
                            "rotate-cw",
                            ["Обновить", "Refresh"][l],
                            32.,
                        ))
                        .clicked()
                    {
                        self.list()
                    }
                    ui.label(
                        RichText::new(format!("TCP {port}"))
                            .font(fonts::code(11.5))
                            .color(c.muted),
                    );
                });
            }
        });
        let mut disconnect = false;
        if let Some(host) = &self.host
            && let Ok(mut s) = host.shared.try_lock()
        {
            controls::card(ui, c, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(if s.approved {
                        ["Подключено", "Connected"][l]
                    } else {
                        ["Сопряжение", "Pairing"][l]
                    });
                    ui.monospace(format!("http://{}", host.addr));
                });
                let remain = s
                    .pairing
                    .until
                    .saturating_duration_since(Instant::now())
                    .as_secs();
                if s.pairing.available() {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(s.pairing.pin.as_str())
                                .font(fonts::code(23.))
                                .color(c.accent),
                        );
                        ui.small(format!("{remain} s"));
                    });
                }
                if let Some(name) = s.name() {
                    ui.strong(name);
                    if !s.approved {
                        ui.label(if tablet{["Устройство увидит окно CanvasTTY и сможет управлять им. Подтвердите только своё устройство.","The tablet will see and control CanvasTTY. Confirm only your own device."][l]}else{["Выберите разрешённые терминалы и подтвердите устройство.","Select shared sessions and confirm the device."][l]});
                        ui.horizontal(|ui| {
                            if ui.button(["Отказать", "Deny"][l]).clicked() {
                                disconnect = true
                            }
                            if ui
                                .add(controls::action(["Подтвердить", "Approve"][l], c.accent))
                                .clicked()
                            {
                                s.approve();
                            }
                        });
                    } else {
                        ui.strong(["Подключено", "Connected"][l]);
                    }
                }
                if !tablet {
                    for card in cards {
                        if let Some(session) = card.session.as_ref().filter(|s| !s.closed()) {
                            let mut chosen = self.granted.contains_key(&card.id);
                            if controls::check(ui, &mut chosen, &card.name, c.accent) {
                                if chosen {
                                    self.granted
                                        .insert(card.id, Arc::downgrade(&session.events));
                                } else {
                                    self.granted.remove(&card.id);
                                    s.sessions.clear();
                                    s.screens.clear();
                                    s.menus.clear();
                                    s.speech.stop();
                                    let id = card.id.to_string();
                                    s.events.retain(|v| v["id"] != id);
                                    self.request = None;
                                }
                                self.last = None;
                            }
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        controls::check(ui, &mut s.allow_input, ["Ввод", "Input"][l], c.accent);
                        controls::check(
                            ui,
                            &mut s.allow_create,
                            ["Создание", "Create"][l],
                            c.accent,
                        );
                        controls::check(ui, &mut s.allow_close, ["Закрытие", "Close"][l], c.accent);
                        controls::check(
                            ui,
                            &mut s.allow_browser,
                            ["Показать браузер", "Show browser"][l],
                            c.accent,
                        );
                    });
                    if s.allow_input {
                        s.speech.show(ui, l);
                    } else {
                        s.speech.stop();
                        s.events.retain(|v| {
                            !matches!(
                                v["type"].as_str(),
                                Some("voice" | "text" | "rename" | "choose")
                            )
                        });
                        if self.request.as_ref().is_some_and(|v| {
                            matches!(
                                v["type"].as_str(),
                                Some("voice" | "text" | "rename" | "choose")
                            )
                        }) {
                            self.request = None;
                        }
                    }
                    if let Some(info) = s.telemetry.as_object() {
                        ui.small(format!(
                            "{} · {} {} · {} {}",
                            info["clientVersion"].as_str().unwrap_or_default(),
                            crate::settings::text("evenG2Display", l),
                            info["display"].as_str().unwrap_or_default(),
                            ["Микрофон", "Mic"][l],
                            info["microphone"].as_str().unwrap_or_default()
                        ));
                    }
                    ui.small(
                        [
                            "Действия подтверждаются на компьютере.",
                            "Actions require confirmation on this computer.",
                        ][l],
                    );
                }
                if ui
                    .button(["Новый код и отзыв доступа", "Rotate code and revoke access"][l])
                    .clicked()
                {
                    s.revoke();
                    self.granted.clear();
                    self.request = None;
                    match State::new(format!("http://{}", host.addr), tablet) {
                        Ok(next) => *s = next,
                        Err(e) => self.notice = e.into(),
                    }
                }
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            });
        }
        if disconnect {
            self.stop();
        }
        if !self.notice.is_empty() {
            ui.colored_label(Color32::LIGHT_RED, &self.notice);
        }
        ui.separator();
        if tablet {
            ui.strong(["Установить на Android", "Install on Android"][l]);
            ui.small(["Исходники клиента Android находятся в репозитории CanvasTTY. Для USB пробросьте порт через Android Debug Bridge.","The CanvasTTY repository includes Android client sources. USB uses Android Debug Bridge."][l]);
            ui.horizontal_wrapped(|ui|{
                if ui.add(controls::action(["Скачать APK","Download APK"][l],c.accent)).clicked(){ui.ctx().open_url(OpenUrl::new_tab(install::APK))}
                if ui.add(controls::action(["Инструкция","Guide"][l],c.accent)).clicked(){ui.ctx().open_url(OpenUrl::new_tab(install::guide(l==1)))}
                if ui.add(controls::action(["Скопировать задание агенту","Copy agent prompt"][l],c.accent)).clicked(){ui.ctx().copy_text(install::prompt(l==1));}
                if ui.add(controls::action(["Исходники Android","Android sources"][l],c.accent)).clicked(){ui.ctx().open_url(OpenUrl::new_tab("https://github.com/howdeploy/CanvasTTY/tree/v2.2.2/integrations/canvaslink/android"))}
                if ui.add(controls::action(["Скопировать команду USB","Copy USB command"][l],c.accent)).clicked(){ui.ctx().copy_text("adb reverse tcp:3499 tcp:3499".into());}
            });
            ui.separator();
            ui.strong(["Управление с планшета", "Tablet controls"][l]);
            ui.label(["Откройте CanvasLink и введите код. После подтверждения планшет видит окно. Чтобы прервать трансляцию, нажмите Ctrl+Alt+Esc.","Open CanvasLink and enter the pairing code. After approval the tablet sees the window. Press Ctrl+Alt+Esc to disconnect."][l]);
            ui.separator();
            ui.weak(["КАБЕЛЬ USB (ANDROID)", "USB CABLE (ANDROID)"][l]);
            controls::card(ui, c, |ui| {
                ui.strong(["Android USB (без VPN)", "Android USB (no VPN)"][l]);
                ui.label(["Откройте выбранные сессии в браузере телефона через USB. Подтвердите доступ на компьютере.","View shared sessions in a phone browser over USB after desktop approval."][l]);
                if ui
                    .add(controls::action(
                        ["Подключить устройство", "Connect device"][l],
                        c.accent,
                    ))
                    .clicked()
                {
                    *route = Some(crate::companion::Route::Usb)
                }
            });
        } else {
            controls::card(ui, c, |ui| {
                ui.strong(["Локальная сеть", "Local network"][l]);
                ui.label(["Выберите интерфейс Wi-Fi или подключите USB. Для автоматического поиска используйте canvastty.local:3481.","Select Wi-Fi or USB. Local discovery uses canvastty.local:3481."][l]);
            });
            ui.separator();
            ui.strong(["Внешние интеграции", "External integrations"][l]);
            ui.small(["Включайте доступ только в доверенной сети. Содержимое выбранных терминалов видно устройству.","Use a trusted network. The device can see the selected terminals."][l]);
        }
    }
}

impl Canvas {
    pub fn devices(&mut self, ctx: &Context) {
        let l = usize::from(self.w.prefs["locale"] == "en");
        let d = &mut self.panel.devices;
        let Some(host) = &d.host else { return };
        let mut action = None;
        let mut stop = false;
        if let Ok(mut s) = host.shared.try_lock() {
            if s.expired() {
                s.revoke();
                d.request = None;
                d.granted.clear();
            }
            if !s.approved {
                d.request = None
            }
            if !s.tablet && s.approved {
                let prior = d.granted.len();
                d.granted.retain(|id, bound| {
                    self.w.cards.iter().any(|c| {
                        c.id == *id
                            && c.session.as_ref().is_some_and(|session| {
                                !session.closed()
                                    && Weak::ptr_eq(bound, &Arc::downgrade(&session.events))
                            })
                    })
                });
                if d.granted.len() != prior {
                    s.menus.clear();
                    s.speech.stop();
                    s.events.clear();
                    d.request = None;
                    d.last = None;
                }
                if d.last
                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(700))
                    || s.sessions.len() != d.granted.len()
                {
                    s.sessions.clear();
                    s.screens.clear();
                    for card in self
                        .w
                        .cards
                        .iter()
                        .filter(|c| d.granted.contains_key(&c.id))
                        .take(64)
                    {
                        let Some(session) = &card.session else {
                            continue;
                        };
                        let info = json!({"id":card.id.to_string(),"title":card.name,"provider":APPS[card.kind].to_ascii_lowercase(),"status":card_summary::state(card)});
                        let text = session.visible_text(12_000);
                        let screen = s.menus.view(&info, &text);
                        s.screens.push(screen);
                        s.sessions.push(info);
                    }
                    let state = &mut *s;
                    state.menus.retain(&state.sessions);
                    state.limits = self.limits.default_snapshot();
                    d.last = Some(Instant::now());
                }
                if d.request.is_none() {
                    d.request = s.events.pop_front();
                }
            }
            if !self.panel.open {
                let title = if host.tablet { "CanvasLink" } else { "Even G2" };
                Area::new("device-status".into())
                    .order(Order::Foreground)
                    .anchor(Align2::CENTER_TOP, vec2(0., 41.))
                    .show(ctx, |ui| {
                        Frame::popup(ui.style()).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let phase = if s.approved {
                                    ["Подключено", "Connected"][l]
                                } else if s.name().is_some() {
                                    ["Подтвердить", "Approve"][l]
                                } else {
                                    ["Ожидание", "Waiting"][l]
                                };
                                if ui.button(format!("{title} · {phase}")).clicked() {
                                    d.popup = true
                                }
                                if ui.button(["Отключить", "Disconnect"][l]).clicked() {
                                    stop = true;
                                }
                            });
                        });
                    });
            }
            if d.request.as_ref().is_some_and(|v| {
                v["type"] == "voice"
                    && (!s.allow_input
                        || v["requestId"]
                            .as_str()
                            .is_none_or(|id| s.speech.cancelled(id)))
            }) {
                d.request = None;
            }
            if let Some(v) = d.request.as_ref() {
                let mut accept = None;
                let modal = Modal::new("device-command".into()).show(ctx, |ui| {
                    ui.heading(["Запрос устройства", "Device request"][l]);
                    ui.label(s.name().unwrap_or(""));
                    ui.monospace(serde_json::to_string_pretty(&v).unwrap_or_default());
                    ui.horizontal(|ui| {
                        if ui.button(["Отклонить", "Reject"][l]).clicked() {
                            accept = Some(false)
                        }
                        if ui.button(["Разрешить один раз", "Allow once"][l]).clicked()
                        {
                            accept = Some(true)
                        }
                    });
                });
                if modal.should_close() {
                    accept = Some(false)
                }
                if let Some(yes) = accept
                    && let Some(event) = d.request.take()
                    && yes
                    && s.approved
                {
                    let key = event["id"].as_str().and_then(|id| id.parse::<u64>().ok());
                    let allowed = match event["type"].as_str() {
                        Some("create") => s.allow_create,
                        Some("close") => {
                            s.allow_close && key.is_some_and(|id| d.granted.contains_key(&id))
                        }
                        Some("browser") => {
                            s.allow_browser && key.is_some_and(|id| d.granted.contains_key(&id))
                        }
                        Some("choose") if s.allow_input => {
                            if let Some(id) = key.filter(|id| d.granted.contains_key(id))
                                && let Some(session) = self
                                    .w
                                    .cards
                                    .iter()
                                    .find(|c| c.id == id && c.kind == 1)
                                    .and_then(|c| c.session.as_ref())
                                && let Some(keys) =
                                    s.menus.commit(&event, &session.visible_text(12000))
                            {
                                session.write(keys);
                                d.last = None;
                            } else {
                                self.error = [
                                    "Меню изменилось. Выберите пункт заново.",
                                    "Menu changed. Select an option again.",
                                ][l]
                                    .into();
                            }
                            false
                        }
                        Some("text" | "voice" | "rename") => {
                            s.allow_input && key.is_some_and(|id| d.granted.contains_key(&id))
                        }
                        _ => false,
                    };
                    if allowed {
                        action = Some((key, event));
                    }
                }
            }
        }
        ctx.request_repaint_after(Duration::from_millis(750));
        let tablet = host.tablet;
        if stop {
            d.stop();
            return;
        }
        if d.popup {
            d.popup = false;
            self.panel.destination(if tablet {
                "canvasLink"
            } else {
                "devicesTabEvenG2"
            });
        }
        if let Some((id, event)) = action {
            match event["type"].as_str() {
                Some("close") => self.close = id,
                Some("browser") => {
                    if let Some(id) = self.w.add(BROWSER, ctx) {
                        self.jump = Some(id);
                        self.changed(ctx);
                    }
                }
                Some("create") => {
                    if let Some(i) = APPS.iter().position(|n| {
                        n.eq_ignore_ascii_case(event["provider"].as_str().unwrap_or("terminal"))
                    }) && !matches!(i, NOTE | FILES | BROWSER)
                    {
                        if i == 0 {
                            let mut options = agents::Launch::for_kind(0, &self.w.prefs);
                            options.controlled = true;
                            if let Some(id) = self.w.add_target(0, ctx, None, options) {
                                self.focus = Some(id);
                                self.jump = Some(id);
                                self.changed(ctx);
                            }
                        } else {
                            self.choose(i);
                        }
                    }
                }
                Some(op @ ("text" | "voice" | "rename")) => {
                    if let Some(card) = self.w.cards.iter_mut().find(|c| Some(c.id) == id) {
                        let value = event["text"].as_str().unwrap_or("");
                        if op == "rename" {
                            card.title_customized = true;
                            card.name = value
                                .trim()
                                .chars()
                                .filter(|c| !c.is_control())
                                .take(120)
                                .collect();
                            self.changed(ctx)
                        } else if card.kind == 1
                            && card.session.as_ref().is_some_and(|s| {
                                crate::device_protocol::menu_open(&s.visible_text(12000))
                            })
                        {
                            self.error = [
                                "Закройте меню Codex перед вводом.",
                                "Close the Codex menu before entering text.",
                            ][l]
                                .into();
                        } else if let Err(e) = control::send_text(card, value, true) {
                            self.error = e
                        }
                    }
                }
                _ => (),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_selected_private_interface() {
        for ip in ["0.0.0.0", "8.8.8.8", "224.0.0.1", "::"] {
            assert!(!private(ip.parse().unwrap()));
        }
        assert!(private("127.0.0.1".parse().unwrap()));
        assert!(private("192.168.1.4".parse().unwrap()));
        assert!(Host::start(&Context::default(), "0.0.0.0:0".parse().unwrap(), false).is_err());
    }
    #[test]
    #[ignore = "requires original Even G2 JavaScript client, loopback only"]
    fn original_device_http_client() {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let data = std::path::PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").unwrap());
        let host = Host::start(&Context::default(), "127.0.0.1:0".parse().unwrap(), false).unwrap();
        let mut child=Command::new("node").current_dir(data.parent().unwrap())
            .args(["--input-type=module","-e",r#"
import{connectionFromCode,localFetcher}from'./integrations/even-g2/src/local-fetch.mjs';
import{pairComputer}from'./integrations/even-g2/src/connect.mjs';
import{readFileSync}from'node:fs';
const {code,base}=JSON.parse(readFileSync(0,'utf8'));
const pair=await connectionFromCode(code,{origins:[base],allowLoopback:true,signal:AbortSignal.timeout(15000)});
const transport=localFetcher(pair.connection,{allowLoopback:true});
const p=await pairComputer(base,pair.code,{name:'Loopback glasses',fetcher:transport,signal:AbortSignal.timeout(12000)});
if(p.home.sessions.length!==1||p.home.sessions[0].id!=='fixture')throw Error('Wrong grant');
const read=await transport(base+'/g2/api/terminal?id=fixture',{headers:{Authorization:'Bearer '+p.token}});
if(!read.ok||(await read.json()).body!=='Synthetic terminal')throw Error('Wrong screen');
const denied=await transport(base+'/g2/api/terminal?id=secret',{headers:{Authorization:'Bearer '+p.token}});
if(denied.ok)throw Error('Unexpected access');
"#]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin,"{}",json!({"code":host.shared.lock().unwrap().pairing.pin.as_str(),"base":format!("http://{}",host.addr)})).unwrap();
        drop(stdin);
        let start = Instant::now();
        loop {
            if let Some(code) = child.try_wait().unwrap() {
                assert!(code.success());
                break;
            }
            // A cold Node import plus first fetch can take over 40s on emulated x86 Linux.
            if start.elapsed() > Duration::from_secs(100) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("client timeout")
            }
            {
                let mut state = host.shared.lock().unwrap();
                if state.name() == Some("Loopback glasses") && !state.approved {
                    let entry = json!({"id":"fixture","title":"Test","status":"idle","provider":"terminal"});
                    state.sessions.push(entry.clone());
                    state.screens.push(json!({"session":entry,"revision":1,"body":"Synthetic terminal","interaction":null}));
                    state.approve();
                }
            }
            thread::sleep(Duration::from_millis(40));
        }
        assert!(host.shared.lock().unwrap().approved);
    }
}
