use super::*;
use crate::{pairing::Result, session::output::History};
use std::{
    collections::BTreeMap,
    sync::{Mutex, Weak},
};

const INVALID: &str = "invalid-request";
const GONE: &str = "unavailable";
const FULL: usize = 64;

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all_fields = "camelCase", deny_unknown_fields)]
enum Action {
    #[serde(rename = "sessions.list")]
    List {},
    #[serde(rename = "sessions.overview")]
    Overview {},
    #[serde(rename = "session.read")]
    Read { session_id: String },
    #[serde(rename = "session.output")]
    Output { session_id: String, cursor: Value },
    #[serde(rename = "session.input")]
    Input { session_id: String, text: String },
    #[serde(rename = "session.key")]
    Key { session_id: String, key: String },
    #[serde(rename = "session.interrupt")]
    Interrupt { session_id: String },
    #[serde(rename = "session.rename")]
    Rename { session_id: String, title: String },
    #[serde(rename = "session.create")]
    Create { provider: String },
    #[serde(rename = "session.close")]
    Close { session_id: String },
}

struct Shared {
    bound: Weak<session::Events>,
    started: i64,
    log: Option<Arc<Mutex<History>>>,
}
impl Shared {
    fn matches(&self, c: &Card) -> bool {
        c.session
            .as_ref()
            .is_some_and(|s| self.bound.ptr_eq(&Arc::downgrade(&s.events)))
    }
    fn info(&self, c: &Card) -> Value {
        let s = c.session.as_ref().unwrap();
        let exit = s
            .events
            .status
            .get()
            .map(|status| status.code().unwrap_or(-1));
        let revision = self.started
            + s.last_output()
                .saturating_duration_since(s.started)
                .as_millis() as i64;
        json!({"id":c.id.to_string(),"provider":APPS[c.kind].to_ascii_lowercase(),"title":c.name,
              "startedAt":self.started,"exitCode":exit,"revision":revision,"status":card_summary::state(c)})
    }
}

#[derive(Default)]
pub(super) struct Grants {
    shared: BTreeMap<u64, Shared>,
    pub(super) input: bool,
    pub(super) close: bool,
    pub(super) create: bool,
    pub(super) folder: PathBuf,
}
impl Grants {
    pub(super) fn select(&mut self, c: &Card, enabled: bool) {
        if !enabled {
            self.shared.remove(&c.id);
        } else if self.shared.len() < FULL
            && let Some(s) = &c.session
        {
            self.shared.insert(
                c.id,
                Shared {
                    bound: Arc::downgrade(&s.events),
                    started: chrono::Utc::now().timestamp_millis()
                        - s.started.elapsed().as_millis() as i64,
                    log: None,
                },
            );
        }
    }
    pub(super) fn sync(&mut self, w: &Workspace, approved: bool) {
        self.shared.retain(|id, grant| {
            let Some(c) = w.cards.iter().find(|c| c.id == *id && grant.matches(c)) else {
                return false;
            };
            if approved {
                grant
                    .log
                    .get_or_insert_with(|| c.session.as_ref().unwrap().share_output());
            } else {
                grant.log = None;
            }
            true
        });
    }
    pub(super) fn ready(&self) -> bool {
        (!self.shared.is_empty() || self.create)
            && (!self.create || (self.folder.is_absolute() && self.folder.is_dir()))
    }
    pub(super) fn ui(&mut self, ui: &mut Ui, w: &Workspace, l: usize, c: controls::Palette) {
        controls::card(ui, c, |ui| {
            ui.strong(["Общие сессии", "Shared sessions"][l]);
            let mut any = false;
            for card in w.cards.iter().filter(|card| card.session.is_some()) {
                any = true;
                let mut on = self.shared.contains_key(&card.id);
                if ui
                    .add_enabled_ui(on || self.shared.len() < FULL, |ui| {
                        controls::check(ui, &mut on, &card.name, c.accent)
                    })
                    .inner
                {
                    self.select(card, on);
                }
            }
            if !any {
                ui.weak(
                    [
                        "Откройте терминал или разрешите создание сессий.",
                        "Open a terminal or allow session creation.",
                    ][l],
                );
            }
            ui.small(["В выводе могут быть пароли и личные данные. Выбирайте только нужные сессии.","Output can contain passwords and private data. Share only the sessions you need."][l]);
        });
        controls::card(ui, c, |ui| {
            ui.strong(["Разрешения", "Permissions"][l]);
            controls::check(
                ui,
                &mut self.input,
                [
                    "Ввод текста и клавиш, переименование",
                    "Send text and keys, rename",
                ][l],
                c.accent,
            );
            if self.input {
                ui.colored_label(
                    c.accent,
                    [
                        "Ввод позволяет выполнять команды от вашего имени.",
                        "Input can run commands as your account.",
                    ][l],
                );
            }
            controls::check(
                ui,
                &mut self.create,
                [
                    "Создавать сессии в выбранной папке",
                    "Create sessions in the selected folder",
                ][l],
                c.accent,
            );
            if self.create {
                if ui.button(["Выбрать папку", "Choose folder"][l]).clicked()
                    && let Some(dir) = workshop::folder().and_then(|d| d.canonicalize().ok())
                {
                    self.folder = dir;
                }
                if self.folder.as_os_str().is_empty() {
                    ui.weak(
                        [
                            "Выберите локальную рабочую папку",
                            "Choose a local workspace",
                        ][l],
                    );
                } else {
                    ui.label(self.folder.to_string_lossy());
                }
            }
            controls::check(
                ui,
                &mut self.close,
                crate::settings::text("evenG2CloseSharedSessions", l),
                c.accent,
            );
        });
    }
    fn create(
        &mut self,
        provider: &str,
        w: &mut Workspace,
        ctx: &Context,
        scan: &[String],
    ) -> Result<Value> {
        if !self.create || !self.ready() {
            return Err(DENIED);
        }
        if self.shared.len() >= FULL {
            return Err("busy");
        }
        let kind = APPS
            .iter()
            .position(|v| v.to_ascii_lowercase() == provider)
            .ok_or(INVALID)?;
        let opts = agents::Launch::for_kind(kind, &w.prefs);
        let card = w
            .add_shared(kind, ctx, scan, &self.folder, opts)
            .ok_or(GONE)?;
        let id = card.id;
        self.select(card, true);
        let info = self.shared[&id].info(card);
        self.sync(w, true);
        Ok(info)
    }
    pub(super) fn dispatch(
        &mut self,
        raw: &Value,
        w: &mut Workspace,
        ctx: &Context,
        scan: &[String],
        changed: &mut bool,
    ) -> Result<Value> {
        use Action::*;
        let command = serde_json::from_value(raw.clone()).map_err(|_| INVALID)?;
        let id = match &command {
            List {} | Overview {} => {
                let list = w
                    .cards
                    .iter()
                    .filter_map(|c| {
                        self.shared
                            .get(&c.id)
                            .filter(|g| g.matches(c))
                            .map(|g| g.info(c))
                    })
                    .collect::<Vec<_>>();
                if matches!(command, List {}) {
                    return Ok(Value::Array(list));
                }
                let mut providers = json!({});
                for i in agents::KINDS.into_iter().chain([0]) {
                    providers[APPS[i].to_ascii_lowercase()] = json!(w.shared_provider(i, scan));
                }
                return Ok(
                    json!({"sessions":list,"providers":providers,"permissions":{"allowInput":self.input,"allowClose":self.close,"allowCreate":self.create}}),
                );
            }
            Create { provider } => {
                let result = self.create(provider, w, ctx, scan)?;
                *changed = true;
                return Ok(result);
            }
            Read { session_id }
            | Output { session_id, .. }
            | Close { session_id }
            | Input { session_id, .. }
            | Interrupt { session_id }
            | Key { session_id, .. }
            | Rename { session_id, .. } => session_id,
        };
        let n = id
            .parse::<u64>()
            .ok()
            .filter(|n| n.to_string() == *id)
            .ok_or(INVALID)?;
        let g = self.shared.get(&n).ok_or("not-shared")?;
        let card = w
            .cards
            .iter_mut()
            .find(|c| c.id == n && g.matches(c))
            .ok_or(GONE)?;
        let session = card.session.as_ref().ok_or(GONE)?;
        match &command {
            Read { .. } => Ok(
                json!({"body":session.visible_text(16_000),"revision":g.info(card)["revision"].to_string()}),
            ),
            Output { cursor, .. } => {
                let cursor = if cursor.is_null() {
                    None
                } else {
                    Some(cursor.as_u64().filter(|&n| n < 1 << 53).ok_or(INVALID)?)
                };
                Ok(session.output_page(g.log.as_ref().ok_or(GONE)?, cursor))
            }
            Close { .. } if self.close => {
                self.shared.remove(&n);
                w.cards.retain(|c| c.id != n);
                *changed = true;
                Ok(json!({"closed":true,"sessionId":id}))
            }
            Rename { title, .. } if self.input => {
                let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
                if title.is_empty()
                    || title.encode_utf16().count() > 80
                    || title.chars().any(char::is_control)
                {
                    return Err(INVALID);
                }
                card.name = title;
                card.title_customized = true;
                *changed = true;
                Ok(g.info(card))
            }
            Input { text, .. } if self.input => {
                if text.trim().is_empty() || text.encode_utf16().count() > 8000 {
                    return Err(INVALID);
                }
                control::send_text(card, text, true).map_err(|_| DENIED)?;
                Ok(json!({"delivered":true,"sessionId":id}))
            }
            Interrupt { .. } | Key { .. } if self.input => {
                let key = match &command {
                    Key { key, .. } => key.as_str(),
                    _ => "ctrl-c",
                };
                let bytes = match key {
                    "ctrl-c" => "\x03",
                    "enter" => "\r",
                    "up" => "\x1b[A",
                    "down" => "\x1b[B",
                    "left" => "\x1b[D",
                    "right" => "\x1b[C",
                    "tab" => "\t",
                    "backspace" => "\x7f",
                    "escape" => "\x1b",
                    _ => return Err(INVALID),
                };
                control::input_session(card, true)
                    .map_err(|_| DENIED)?
                    .write(bytes.into());
                Ok(json!({"delivered":true,"sessionId":id}))
            }
            _ => Err(DENIED),
        }
    }
}
