// A loopback-only web companion. No session is shared until a desktop approval.
use crate::device_protocol::DENIED;
use crate::*;
use serde_json::Value;
use std::{net::SocketAddr, sync::Arc};
#[cfg(all(
    feature = "visual-tests",
    any(not(target_os = "linux"), feature = "linux-webkit")
))]
pub mod checks;
mod host;
mod sessions;
use host::Host;
use sessions::Grants;

const LOCAL: &str = "http://127.0.0.1:3481";
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    #[default]
    Usb,
    Tailscale,
}
pub fn settings(ui: &mut Ui, l: usize, c: controls::Palette) -> Option<Route> {
    let mut route = None;
    ui.add_space(11.);
    ui.spacing_mut().item_spacing = vec2(10., 12.);
    for (mode, title, body) in [
        (
            Route::Usb,
            ["Веб-компаньон", "Web companion"][l],
            [
                "Откройте выбранные сессии на телефоне или другом компьютере. Подтвердите устройство и права доступа в CanvasTTY.",
                "Share selected sessions with a phone or computer browser. Approve the device and permissions in CanvasTTY.",
            ][l],
        ),
        (
            Route::Tailscale,
            "Tailscale Serve (VPN)",
            [
                "Приватный HTTPS-адрес в вашей сети Tailscale. Используйте уже настроенный Serve без Funnel и публичного доступа.",
                "Private HTTPS in your tailnet. Use an existing Serve endpoint without Funnel or public access.",
            ][l],
        ),
    ] {
        controls::card(ui, c, |ui| {
            ui.label(RichText::new(title).font(fonts::strong(15.)));
            ui.label(body);
            if ui
                .add(controls::action(
                    ["Подключить устройство", "Connect device"][l],
                    c.accent,
                ))
                .clicked()
            {
                route = Some(mode)
            }
        });
    }
    route
}
#[derive(Default)]
pub struct Companion {
    route: Route,
    shade: overlays::Shade,
    pub open: bool,
    origin: String,
    host: Option<Host>,
    grants: Grants,
    notice: String,
}
fn valid_origin(v: &str) -> bool {
    if v == LOCAL {
        return true;
    }
    let Ok(url) = url::Url::parse(v) else {
        return false;
    };
    url.scheme() == "https"
        && url.port().is_none()
        && url.origin().ascii_serialization() == v
        && url
            .host_str()
            .and_then(|h| h.strip_suffix(".ts.net"))
            .is_some_and(|h| {
                h.split('.').count() == 2
                    && h.split('.').all(|label| {
                        !label.is_empty()
                            && !label.starts_with('-')
                            && !label.ends_with('-')
                            && label
                                .bytes()
                                .all(|b| b == b'-' || b.is_ascii_lowercase() || b.is_ascii_digit())
                    })
            })
}
impl Companion {
    pub fn open_route(&mut self, mode: Route) {
        if !self.live() {
            self.route = mode;
            self.notice.clear()
        }
        self.open = true;
    }
    fn endpoint(&self) -> &str {
        if self.route == Route::Usb {
            LOCAL
        } else {
            self.origin.trim()
        }
    }
    pub fn live(&self) -> bool {
        self.host.is_some()
    }
    fn stop(&mut self) {
        self.host = None;
        self.grants = Default::default();
    }
    pub fn show(&mut self, ctx: &Context, w: &mut Workspace, scan: &[String]) -> bool {
        let l = usize::from(w.prefs["locale"] == "en");
        if self.host.as_ref().is_some_and(Host::ended) {
            self.stop();
            self.notice = ["Соединение закрыто", "Connection closed"][l].into();
        }
        if !self.live() && !self.open {
            self.shade = Default::default();
            return false;
        }
        if let Some(host) = &self.host {
            if !host.state.approved && host.state.name().is_some() {
                self.open = true
            }
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        self.grants
            .sync(w, self.host.as_ref().is_some_and(|h| h.state.approved));
        if self.open {
            self.modal(ctx, w, l)
        } else {
            self.shade = Default::default()
        }
        if let Some(host) = &mut self.host {
            self.grants.sync(w, host.state.approved);
            let changed = host.poll(ctx, w, scan, &mut self.grants);
            if changed || (!host.state.approved && host.state.name().is_some()) {
                ctx.request_repaint()
            }
            changed
        } else {
            false
        }
    }
    fn modal(&mut self, ctx: &Context, w: &Workspace, l: usize) {
        let id = "web-companion";
        if !self.shade.dialog(ctx, id) {
            return;
        }
        let mut stop = false;
        let c = controls::palette(&w.prefs);
        let opacity = self.shade.opacity;
        let popup = Modal::new(id.into())
            .area(Modal::default_area(id.into()).fade_in(false).anchor(
                Align2::CENTER_CENTER,
                vec2(0., crate::titlebar::height(ctx) * 0.5),
            ))
            .backdrop_color(Color32::TRANSPARENT)
            .frame(
                Frame::new()
                    .fill(c.base.gamma_multiply(opacity))
                    .inner_margin(18)
                    .corner_radius(17.)
                    .stroke((1., c.muted.gamma_multiply(0.3 * opacity))),
            )
            .show(ctx, |ui| {
                ui.multiply_opacity(opacity);
                ui.set_width((ctx.screen_rect().width() - 74.).clamp(235., 555.));
                ui.spacing_mut().item_spacing = vec2(10., 10.);
                ui.spacing_mut().button_padding = vec2(12., 8.);
                ui.visuals_mut().override_text_color = Some(c.fg);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(["Веб-компаньон", "Web companion"][l])
                            .font(fonts::strong(19.)),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add_sized([34., 34.], Button::new("×")).clicked() {
                            self.open = false
                        }
                    });
                });
                ScrollArea::vertical()
                    .max_height((ctx.screen_rect().height() - 164.).max(100.))
                    .show(ui, |ui| {
                        if let Some(host) = &mut self.host {
                            let state = &mut host.state;
                            controls::card(ui, c, |ui| {
                                let endpoint = format!("{}/mobile/", host.origin);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(&endpoint);
                                    if ui.button(["Копировать", "Copy"][l]).clicked() {
                                        ui.ctx().copy_text(endpoint)
                                    }
                                });
                                if !state.pairing.pin.is_empty() {
                                    ui.label(
                                        [
                                            "Введите код в браузере на своём устройстве",
                                            "Enter this code in your device browser",
                                        ][l],
                                    );
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(state.pairing.pin.as_str())
                                                .font(fonts::code(23.))
                                                .color(c.accent),
                                        );
                                        ui.weak(format!(
                                            "{} s",
                                            state
                                                .pairing
                                                .until
                                                .saturating_duration_since(Instant::now())
                                                .as_secs()
                                        ));
                                    });
                                } else if let Some(name) = state.name() {
                                    ui.strong(format!(
                                        "{} · {name}",
                                        if state.approved {
                                            ["Подключено", "Connected"][l]
                                        } else {
                                            ["Запрос доступа", "Access request"][l]
                                        }
                                    ));
                                } else {
                                    ui.spinner();
                                }
                                if ui
                                    .button(
                                        [
                                            "Отключить и отозвать доступ",
                                            "Disconnect and revoke access",
                                        ][l],
                                    )
                                    .clicked()
                                {
                                    stop = true
                                }
                            });
                        } else {
                            controls::card(ui, c, |ui| {
                                if let Some(index) = controls::segments(
                                    ui,
                                    c,
                                    &["USB · 127.0.0.1", "Tailscale Serve"],
                                    Some(usize::from(self.route == Route::Tailscale)),
                                    2,
                                ) {
                                    self.route = if index == 0 {
                                        Route::Usb
                                    } else {
                                        Route::Tailscale
                                    };
                                }
                                if self.route == Route::Usb {
                                    ui.monospace("adb reverse tcp:3481 tcp:3481");
                                } else {
                                    ui.label(
                                        ["Адрес Tailscale Serve", "Tailscale Serve address"][l],
                                    );
                                    ui.add(
                                        controls::entry(
                                            &mut self.origin,
                                            "https://device.tailnet.ts.net",
                                        )
                                        .char_limit(255),
                                    );
                                    if !self.origin.is_empty() && !valid_origin(self.endpoint()) {
                                        ui.weak(
                                            [
                                                "Требуется адрес HTTPS в сети Tailscale",
                                                "Enter a Tailscale HTTPS address",
                                            ][l],
                                        );
                                    }
                                }
                            });
                        }
                        self.grants.ui(ui, w, l, c);
                        if let Some(host) = &mut self.host {
                            let s = &mut host.state;
                            if s.name().is_some() && !s.approved {
                                ui.horizontal_wrapped(|ui| {
                                    if ui.button(["Отказать", "Deny"][l]).clicked() {
                                        stop = true
                                    }
                                    if ui
                                        .add_enabled(
                                            self.grants.ready(),
                                            controls::action(
                                                ["Разрешить на час", "Allow for one hour"][l],
                                                c.accent,
                                            ),
                                        )
                                        .clicked()
                                    {
                                        s.approve_for(Duration::from_secs(3600));
                                    }
                                });
                            }
                        } else if ui
                            .add_enabled(
                                self.grants.ready() && valid_origin(self.endpoint()),
                                controls::action(
                                    ["Начать сопряжение", "Start pairing"][l],
                                    c.accent,
                                ),
                            )
                            .clicked()
                        {
                            match Host::start(
                                ctx,
                                self.endpoint(),
                                SocketAddr::from(([127, 0, 0, 1], 3481)),
                            ) {
                                Ok(h) => {
                                    self.host = Some(h);
                                    self.notice.clear();
                                    ctx.request_repaint()
                                }
                                Err(e) => self.notice = e,
                            }
                        }
                        if !self.notice.is_empty() {
                            ui.label(&self.notice);
                        }
                    });
            });
        if popup.should_close() {
            self.open = false
        }
        if stop {
            self.stop()
        }
    }
}

#[cfg(test)]
mod tests;
