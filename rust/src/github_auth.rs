//! Device flow for the plugin showcase. Only the GitHub API receives the bearer.
//! https://docs.github.com/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps#device-flow
use eframe::egui;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};

const DEVICE: &str = "https://github.com/login/device";
const TOKEN: &str = "https://github.com/login/oauth/access_token";
const TIMEOUT: Duration = Duration::from_secs(15);
const SERVICE: &str = "org.canvastty.rust.github";
static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn client_id() -> Option<String> {
    [
        std::env::var("GITHUB_OAUTH_CLIENT_ID").ok(),
        std::env::var("CANVASTTY_GITHUB_CLIENT_ID").ok(),
        option_env!("GITHUB_OAUTH_CLIENT_ID").map(String::from),
        option_env!("CANVASTTY_GITHUB_CLIENT_ID").map(String::from),
    ]
    .into_iter()
    .flatten()
    .map(|s| s.trim().to_owned())
    .find(|s| {
        !s.is_empty()
            && s.len() <= 128
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    })
}
fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
#[derive(Serialize, Deserialize)]
struct Session {
    access: String,
    refresh: Option<String>,
    expires: Option<i64>,
    login: String,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.access.zeroize();
        self.refresh.zeroize();
    }
}
fn parse_token(data: &Value) -> Option<Session> {
    let token =
        |s: &str| s.len() <= 4096 && !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic());
    let access = data["access_token"]
        .as_str()
        .filter(|s| token(s))?
        .to_owned();
    let refresh = data["refresh_token"]
        .as_str()
        .filter(|s| token(s))
        .map(String::from);
    let expires = data["expires_in"]
        .as_i64()
        .filter(|n| *n > 0)
        .map(|n| now().saturating_add(n));
    Some(Session {
        access,
        refresh,
        expires,
        login: String::new(),
    })
}
fn vault(client: &str) -> Option<keyring::Entry> {
    if *crate::profile::TESTING || cfg!(test) {
        return None;
    }
    keyring::Entry::new(SERVICE, client).ok()
}
fn persist(id: &str, session: &Session) -> Option<()> {
    let data = Zeroizing::new(serde_json::to_string(session).ok()?);
    vault(id)?.set_password(&data).ok()
}
fn response(mut body: ureq::Body) -> Option<Value> {
    let raw = Zeroizing::new(body.with_config().limit(64 * 1024).read_to_vec().ok()?);
    serde_json::from_slice(&raw).ok()
}
fn post(endpoint: &str, values: &[(&str, &str)]) -> Option<Value> {
    let r = crate::market::client()
        .post(endpoint)
        .config()
        .timeout_global(Some(TIMEOUT))
        .build()
        .header("Accept", "application/json")
        .send_form(values.iter().copied())
        .ok()?;
    r.status()
        .is_success()
        .then(|| response(r.into_body()))
        .flatten()
}
fn refresh(id: &str, s: &mut Session) -> Option<()> {
    if s.expires.is_none_or(|t| t > now() + 60) {
        return Some(());
    }
    let raw = post(
        TOKEN,
        &[
            ("client_id", id),
            ("grant_type", "refresh_token"),
            ("refresh_token", s.refresh.as_deref()?),
        ],
    )?;
    let mut next = parse_token(&raw)?;
    next.login.clone_from(&s.login);
    *s = next;
    let _ = persist(id, s);
    Some(())
}
fn api_origin(url: &str) -> bool {
    url.starts_with("https://api.github.com/")
        && url::Url::parse(url).is_ok_and(|u| {
            u.host_str() == Some("api.github.com")
                && u.username().is_empty()
                && u.password().is_none()
        })
}
pub(crate) fn bearer(url: &str) -> Option<Zeroizing<String>> {
    if !api_origin(url) {
        return None;
    }
    let id = client_id()?;
    let mut lock = SESSION.lock().ok()?;
    let s = lock.as_mut()?;
    refresh(&id, s)?;
    Some(Zeroizing::new(format!("Bearer {}", s.access)))
}

enum Event {
    Code(String, Instant),
    Signed(String, bool),
    Failed,
    Expired,
    Denied,
    Idle,
}
#[derive(Default)]
pub(crate) struct Auth {
    events: Option<mpsc::Receiver<Event>>,
    cancel: Option<mpsc::Sender<()>>,
    state: Option<Event>,
    loaded: bool,
}
fn valid_code(s: &str) -> bool {
    (4..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}
fn polling(value: &Value, interval: &mut u64) -> Option<Event> {
    match value["error"].as_str() {
        Some("authorization_pending") => None,
        Some("slow_down") => {
            *interval = (*interval + 5)
                .max(value["interval"].as_u64().unwrap_or_default())
                .min(60);
            None
        }
        Some("expired_token") => Some(Event::Expired),
        Some("access_denied") => Some(Event::Denied),
        _ => Some(Event::Failed),
    }
}
fn login(id: &str, send: &impl Fn(Event) -> bool, cancel: &mpsc::Receiver<()>) -> Event {
    let Some(grant) = post("https://github.com/login/device/code", &[("client_id", id)]) else {
        return Event::Failed;
    };
    let (Some(code), Some(device), Some(lifetime)) = (
        grant["user_code"].as_str().filter(|s| valid_code(s)),
        grant["device_code"].as_str().filter(|s| !s.is_empty()),
        grant["expires_in"].as_u64().filter(|n| *n > 0),
    ) else {
        return Event::Failed;
    };
    if grant["verification_uri"] != DEVICE {
        return Event::Failed;
    }
    let end = Instant::now() + Duration::from_secs(lifetime.min(900));
    if !send(Event::Code(code.into(), end)) {
        return Event::Idle;
    }
    let mut interval = grant["interval"].as_u64().unwrap_or(5).clamp(1, 60);
    let mut failures = 0;
    while Instant::now() < end {
        let delay =
            Duration::from_secs(interval).min(end.saturating_duration_since(Instant::now()));
        if !matches!(
            cancel.recv_timeout(delay),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            return Event::Idle;
        }
        if Instant::now() >= end {
            break;
        }
        let Some(data) = post(
            TOKEN,
            &[
                ("client_id", id),
                ("device_code", device),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ],
        ) else {
            failures += 1;
            if failures >= 5 {
                return Event::Failed;
            }
            interval = (interval * 2).min(60);
            continue;
        };
        failures = 0;
        if let Some(mut s) = parse_token(&data) {
            let auth = Zeroizing::new(format!("Bearer {}", s.access));
            let profile = crate::market::client()
                .get("https://api.github.com/user")
                .config()
                .timeout_global(Some(TIMEOUT))
                .build()
                .header("Authorization", auth.as_str())
                .call()
                .ok()
                .and_then(|r| response(r.into_body()));
            s.login = profile
                .as_ref()
                .and_then(|v| v["login"].as_str())
                .unwrap_or("GitHub")
                .to_owned();
            let Ok(mut lock) = SESSION.lock() else {
                return Event::Failed;
            };
            if !matches!(cancel.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                return Event::Idle;
            }
            let stored = persist(id, &s).is_some();
            let event = Event::Signed(s.login.clone(), stored);
            *lock = Some(s);
            return event;
        }
        if let Some(event) = polling(&data, &mut interval) {
            return event;
        }
    }
    Event::Expired
}
enum Action {
    Load,
    SignIn,
    SignOut,
}
impl Auth {
    fn start(&mut self, ctx: &egui::Context, id: String, action: Action) {
        let (tx, rx) = mpsc::channel();
        let (stop, cancel) = mpsc::channel();
        self.events = Some(rx);
        self.cancel = Some(stop);
        self.state = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let send = |event| {
                let sent = tx.send(event).is_ok();
                ctx.request_repaint();
                sent
            };
            let event = match action {
                Action::SignIn => login(&id, &send, &cancel),
                Action::Load => {
                    let load = || -> Option<Event> {
                        let raw = Zeroizing::new(vault(&id)?.get_password().ok()?);
                        let mut s: Session = serde_json::from_str(&raw).ok()?;
                        refresh(&id, &mut s)?;
                        let label = s.login.clone();
                        *SESSION.lock().ok()? = Some(s);
                        Some(Event::Signed(label, true))
                    };
                    load().unwrap_or(Event::Idle)
                }
                Action::SignOut => {
                    if let Ok(mut s) = SESSION.lock() {
                        *s = None;
                    }
                    match vault(&id).map(|v| v.delete_credential()) {
                        Some(Err(e)) if !matches!(e, keyring::Error::NoEntry) => Event::Failed,
                        _ => Event::Idle,
                    }
                }
            };
            send(event);
        });
    }
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, l: usize) {
        let Some(id) = client_id() else {
            ui.weak(["Для входа задайте GITHUB_OAUTH_CLIENT_ID. Публичная витрина работает без входа.","Set GITHUB_OAUTH_CLIENT_ID to enable sign-in. The public showcase works without it."][l]);
            return;
        };
        if !self.loaded {
            self.loaded = true;
            self.start(ui.ctx(), id.clone(), Action::Load)
        }
        if let Some(rx) = &self.events {
            while let Ok(event) = rx.try_recv() {
                self.state = Some(event)
            }
            if self
                .state
                .as_ref()
                .is_some_and(|s| !matches!(s, Event::Code(..)))
            {
                self.events = None;
                self.cancel = None;
            }
        }
        match &self.state {
            Some(Event::Signed(name, stored)) => {
                ui.label(format!("GitHub · {name}"));
                if !stored {
                    ui.weak(["Только на время этого сеанса", "This session only"][l]);
                }
                if ui
                    .button(crate::settings::text("githubAuthSignOut", l))
                    .clicked()
                {
                    self.start(ui.ctx(), id, Action::SignOut)
                }
            }
            Some(Event::Code(code, end)) => {
                ui.horizontal(|ui| {
                    ui.monospace(code);
                    if ui.button(["Копировать", "Copy"][l]).clicked() {
                        ui.ctx().copy_text(code.clone())
                    }
                    ui.hyperlink(DEVICE);
                    ui.label(format!(
                        "{} s",
                        end.saturating_duration_since(Instant::now()).as_secs()
                    ));
                });
                ui.ctx().request_repaint_after(Duration::from_secs(1));
                if ui.button(["Отмена", "Cancel"][l]).clicked() {
                    self.cancel.take();
                    self.events = None;
                    self.state = Some(Event::Idle);
                }
            }
            None => {
                ui.spinner();
            }
            Some(state) => {
                let text = match state {
                    Event::Expired => ["Срок действия кода истёк", "The code expired"],
                    Event::Denied => ["Вход отклонён", "Access denied"],
                    Event::Failed => [
                        "Ошибка GitHub или системного хранилища",
                        "GitHub or keychain error",
                    ],
                    _ => [
                        "Вход уменьшает ограничения API GitHub",
                        "Sign in for higher GitHub API limits",
                    ],
                };
                ui.label(text[l]);
                if ui
                    .button(["Войти через GitHub", "Sign in with GitHub"][l])
                    .clicked()
                {
                    self.start(ui.ctx(), id, Action::SignIn)
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn bearer_is_restricted_to_the_github_api() {
        assert!(api_origin("https://api.github.com/repos/a/b"));
        for url in [
            "https://api.github.com.example.org/",
            "https://api.github.com@host/",
            "https://codeload.github.com/a/b",
            "https://raw.githubusercontent.com/raw",
            "http://api.github.com/",
        ] {
            assert!(!api_origin(url))
        }
        assert!(valid_code("AC34-FE56"));
        assert!(!valid_code("x\nbad"));
        assert!(parse_token(&json!({"access_token":"a\rb"})).is_none());
    }
    #[test]
    fn device_flow_obeys_backoff_and_terminal_errors() {
        let mut interval = 5;
        assert!(polling(&json!({"error":"slow_down","interval":14}), &mut interval).is_none());
        assert_eq!(interval, 14);
        assert!(polling(&json!({"error":"authorization_pending"}), &mut interval).is_none());
        assert!(matches!(
            polling(&json!({"error":"expired_token"}), &mut interval),
            Some(Event::Expired)
        ));
        assert!(matches!(
            polling(&json!({"error":"access_denied"}), &mut interval),
            Some(Event::Denied)
        ));
    }
}
