use crate::{
    controls, fonts,
    settings::{self, text},
};
use eframe::egui::*;
use serde_json::{Value, json};
mod reference;
pub(crate) use reference::{hint_size, hints, reference};
const ACTIONS: &[(&str, &str)] = &[
    ("home", "homeShortcut"),
    ("renameWindow", "renameWindow"),
    ("closeWindow", "closeWindow"),
    ("toggleFullscreen", "toggleFullscreen"),
    ("commandPalette", "keyboardPalette"),
    ("openSettings", "settings"),
    ("focusUp", "keyboardFocusUp"),
    ("focusDown", "keyboardFocusDown"),
    ("focusLeft", "keyboardFocusLeft"),
    ("focusRight", "keyboardFocusRight"),
    ("toggleDetail", "keyboardDetail"),
    ("momEntered", "keyboardHideBackgrounds"),
    ("disableDesign", "keyboardDisableDesign"),
    ("terminalCopy", "shortcutCopySelection"),
    ("terminalPaste", "shortcutPaste"),
    ("terminalSearch", "terminalSearch"),
    ("terminalRestart", "shortcutRestartExited"),
    ("terminalPageUp", "keyboardPageUp"),
    ("terminalPageDown", "keyboardPageDown"),
    ("codexSubmit", "keyboardSubmit"),
    ("codexSubmitAlternate", "keyboardSubmitAlternate"),
    ("codexSubmitSuper", "keyboardSubmitSuper"),
    ("codexNewline", "shortcutLineBreak"),
    ("codexSelectAll", "keyboardSelectAll"),
];

pub fn display(combo: &str, mac: bool) -> String {
    combo
        .split('+')
        .map(|s| match s {
            "Meta" if mac => "Command",
            "Alt" if mac => "Option",
            "Meta" if cfg!(target_os = "linux") => "Super",
            "Meta" => "Win",
            "Comma" => ",",
            "ArrowUp" => "↑",
            "ArrowDown" => "↓",
            "ArrowLeft" => "←",
            "ArrowRight" => "→",
            k => k,
        })
        .collect::<Vec<_>>()
        .join("+")
}
// egui-winit reports Super as mac_cmd only on macOS. Keep Ctrl as the native command key.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-webkit")))]
pub(crate) fn native_meta(raw: &mut RawInput) {
    if !raw.focused || raw.modifiers.mac_cmd || raw.events.is_empty() {
        return;
    }
    #[cfg(windows)]
    let down = {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_LWIN, VK_RWIN};
        // SAFETY: read only the two modifier flags from this window thread's input queue.
        unsafe { GetKeyState(VK_LWIN.into()) < 0 || GetKeyState(VK_RWIN.into()) < 0 }
    };
    #[cfg(target_os = "linux")]
    let down = {
        use gtk::gdk::{Display, ModifierType, Window, prelude::*};
        gtk::is_initialized_main_thread()
            && Display::default()
                .and_then(|d| d.default_seat())
                .and_then(|s| s.pointer())
                .is_some_and(|device| {
                    Window::default_root_window()
                        .device_position(&device)
                        .3
                        .intersects(ModifierType::MOD4_MASK | ModifierType::SUPER_MASK)
                })
    };
    if down {
        apply_meta(raw);
    }
}

#[cfg(any(test, windows, all(target_os = "linux", feature = "linux-webkit")))]
fn apply_meta(raw: &mut RawInput) {
    raw.modifiers.mac_cmd = true;
    let mut text = false;
    raw.events.retain_mut(|event| {
        let paired = std::mem::take(&mut text);
        match event {
            Event::Key {
                modifiers, pressed, ..
            } => {
                modifiers.mac_cmd = true;
                text = *pressed;
            }
            Event::PointerButton { modifiers, .. } | Event::MouseWheel { modifiers, .. } => {
                modifiers.mac_cmd = true
            }
            Event::Text(s) if paired && s.chars().count() == 1 => return false,
            _ => {}
        }
        true
    });
}

pub fn binding(e: &Event) -> Option<String> {
    let (m, button) = match e {
        Event::Key {
            key,
            physical_key,
            pressed: true,
            modifiers,
            ..
        } => {
            let key = physical_key.unwrap_or(*key);
            let name = match key {
                Key::Num0
                | Key::Num1
                | Key::Num2
                | Key::Num3
                | Key::Num4
                | Key::Num5
                | Key::Num6
                | Key::Num7
                | Key::Num8
                | Key::Num9 => key.name().into(),
                _ => format!("{key:?}"),
            };
            (modifiers, name)
        }
        Event::PointerButton {
            button,
            pressed: true,
            modifiers,
            ..
        } => {
            let name = match button {
                PointerButton::Middle => "Mouse3",
                PointerButton::Extra1 => "Mouse4",
                PointerButton::Extra2 => "Mouse5",
                _ => return None,
            };
            (modifiers, name.into())
        }
        _ => return None,
    };
    let mut combo = String::new();
    for (active, label) in [
        (m.ctrl, "Ctrl+"),
        (m.alt, "Alt+"),
        (m.shift, "Shift+"),
        (m.mac_cmd, "Meta+"),
    ] {
        if active {
            combo.push_str(label)
        }
    }
    combo.push_str(&button);
    Some(combo)
}
fn terminal(k: &str) -> bool {
    k.starts_with("terminal") || k.starts_with("codex")
}
fn global(k: &str) -> bool {
    matches!(
        k,
        "closeWindow" | "toggleDetail" | "momEntered" | "disableDesign"
    )
}
fn conflict(p: &Value, k: &str, combo: &str) -> bool {
    if combo.is_empty() {
        return false;
    }
    let clashes = |v: &Value| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(combo));
    let shared = |other: &str| global(k) || global(other) || terminal(k) == terminal(other);
    p["shortcuts"].as_object().is_some_and(|m| {
        m.iter()
            .any(|(other, v)| other != k && shared(other) && clashes(v))
    }) || clashes(&p["canvasNavigationOverride"])
        || p["canvasWheelCaptureMode"] == "key" && clashes(&p["canvasWheelOverride"])
}
fn assign(p: &mut Value, k: &str, combo: &str) -> Result<(), &'static str> {
    if combo.contains("Mouse")
        && !matches!(
            k,
            "home" | "renameWindow" | "closeWindow" | "toggleFullscreen"
        )
    {
        return Err("shortcutKeyboardOnly");
    }
    // egui turns native clipboard chords into edit events before shortcut dispatch.
    let native = if cfg!(target_os = "macos") {
        "Meta+"
    } else {
        "Ctrl+"
    };
    let reserved = match combo.strip_prefix(native) {
        Some("C") => k != "terminalCopy",
        Some("V") => k != "terminalPaste",
        Some("X") => true,
        _ => false,
    };
    if reserved || conflict(p, k, combo) {
        return Err("shortcutConflict");
    }
    if combo.is_empty() && matches!(k, "codexSubmit" | "codexNewline" | "codexSelectAll") {
        return Err("shortcutConflict");
    }
    p["keyboardPreset"] = json!("custom");
    p["shortcuts"][k] = json!(combo);
    Ok(())
}
pub fn preset(p: &mut Value, key: &str) {
    p["keyboardPreset"] = json!(key);
    if key == "custom" {
        return;
    }
    let platform = match key {
        "macos" => "darwin",
        "windows" => "win32",
        _ => "linux",
    };
    p["shortcuts"] = settings::platform(platform)["shortcuts"].take();
    p["canvasWheelOverride"] = json!(if key == "macos" { "Meta" } else { "Ctrl" });
    p["canvasNavigationOverride"] = json!("Alt");
}
pub fn shortcut(
    keys: &serde_json::Map<String, Value>,
    e: &Event,
    kind: Option<usize>,
) -> Option<&'static str> {
    let combo = binding(e)?;
    let available =
        |k: &str| !terminal(k) || kind.is_some() && (!k.starts_with("codex") || kind == Some(1));
    ACTIONS
        .iter()
        .filter(|(a, _)| {
            available(a)
                && keys
                    .get(*a)
                    .and_then(|v| v.as_str())
                    .is_some_and(|v| v.eq_ignore_ascii_case(&combo))
        })
        .max_by_key(|(k, _)| terminal(k))
        .map(|(k, _)| *k)
}
pub fn codex(action: &str, e: &Event) -> Option<String> {
    let Event::Key {
        key,
        physical_key,
        modifiers: m,
        ..
    } = e
    else {
        return None;
    };
    if action == "codexNewline" {
        return Some("\x1b[13;2u".into());
    }
    if action.starts_with("codexSubmit") {
        return Some("\r".into());
    }
    if action != "codexSelectAll" {
        return None;
    }
    let key = physical_key.unwrap_or(*key);
    let n = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8 + 8 * m.mac_cmd as u8;
    let name = key.name();
    let code = match key {
        Key::Enter => 13,
        Key::Tab => 9,
        Key::Space => 32,
        Key::Backspace => 127,
        Key::Escape => 27,
        Key::Comma => 44,
        _ if name.len() == 1 => u32::from(name.as_bytes()[0].to_ascii_lowercase()),
        _ => {
            let end = match key {
                Key::ArrowUp => "A",
                Key::ArrowDown => "B",
                Key::ArrowRight => "C",
                Key::ArrowLeft => "D",
                Key::Home => "H",
                Key::End => "F",
                Key::F1 => "P",
                Key::F2 => "Q",
                Key::F3 => "R",
                Key::F4 => "S",
                _ => {
                    let number = match key {
                        Key::Insert => 2,
                        Key::Delete => 3,
                        Key::PageUp => 5,
                        Key::PageDown => 6,
                        Key::F5 => 15,
                        Key::F6 => 17,
                        Key::F7 => 18,
                        Key::F8 => 19,
                        Key::F9 => 20,
                        Key::F10 => 21,
                        Key::F11 => 23,
                        Key::F12 => 24,
                        _ => {
                            let f = name.strip_prefix('F')?.parse::<u32>().ok()?;
                            return Some(format!("\x1b[{};{n}u", 57363 + f));
                        }
                    };
                    return Some(format!("\x1b[{number};{n}~"));
                }
            };
            return Some(format!("\x1b[1;{n}{end}"));
        }
    };
    Some(format!("\x1b[{code};{n}u"))
}
#[derive(Default)]
pub struct Editor {
    pub capture: Option<&'static str>,
    error: Option<&'static str>,
}
impl Editor {
    fn set(&mut self, p: &mut Value, key: &str, combo: &str) -> bool {
        self.error = assign(p, key, combo).err();
        if self.error.is_none() {
            self.capture = None;
            true
        } else {
            false
        }
    }
    pub fn record(&mut self, ctx: &Context, p: &mut Value) -> bool {
        let Some(k) = self.capture else { return false };
        let picked = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::Copy | Event::Cut | Event::Paste(_) => {
                    let key = match e {
                        Event::Copy => "C",
                        Event::Cut => "X",
                        _ => "V",
                    };
                    let prefix = if cfg!(target_os = "macos") {
                        "Meta"
                    } else {
                        "Ctrl"
                    };
                    Some(format!("{prefix}+{key}"))
                }
                _ => binding(e),
            })
        });
        let Some(combo) = picked else { return false };
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                !matches!(
                    e,
                    Event::Key { .. } | Event::Text(_) | Event::Copy | Event::Paste(_) | Event::Cut
                )
            })
        });
        if combo == "Escape" {
            self.capture = None;
            self.error = None;
            return false;
        }
        self.set(p, k, &combo)
    }
    pub fn show(&mut self, ui: &mut Ui, p: &mut Value, l: usize) -> bool {
        let colors = controls::palette(p);
        let mut changed = false;
        let default = settings::defaults();
        ui.add_space(17.);
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 174.).max(80.);
            ui.allocate_ui_with_layout(
                vec2(width, 28.),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_width(width);
                    ui.add(
                        Label::new(
                            RichText::new(text("keyboardCaptureHint", l))
                                .color(colors.muted)
                                .size(11.),
                        )
                        .wrap(),
                    );
                },
            );
            let reset = ui.add_sized(
                [165., 28.],
                Button::new("").fill(colors.accent).corner_radius(7.),
            );
            let title = ["Сбросить по умолчанию", "Reset to defaults"][l];
            reset.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, title));
            crate::glyph(
                ui.painter(),
                reset.rect.left_center() + vec2(12., 0.),
                "rotate-ccw",
                14.,
                crate::BASE,
            );
            ui.painter().text(
                reset.rect.center() + vec2(9., 0.),
                Align2::CENTER_CENTER,
                title,
                fonts::fit(ui.ctx(), title, 11.5, 139.),
                crate::BASE,
            );
            if reset.clicked() {
                preset(p, default["keyboardPreset"].as_str().unwrap_or("linux"));
                *self = Self::default();
                changed = true;
            }
        });
        for (i, &(key, label)) in ACTIONS.iter().enumerate() {
            if let Some(section) = match i {
                0 => Some("keyboardCanvas"),
                13 => Some("keyboardTerminal"),
                19 => Some("keyboardCodex"),
                _ => None,
            } {
                ui.add_space(13.);
                ui.label(
                    RichText::new(text(section, l))
                        .font(fonts::strong(13.))
                        .color(colors.fg),
                );
                ui.add_space(4.);
            }
            let recording = self.capture == Some(key);
            let title = text(label, l);
            Frame::new()
                .fill(colors.soft)
                .corner_radius(11.)
                .inner_margin(Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).font(fonts::strong(12.)));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let current = p["shortcuts"][key].as_str().unwrap_or("").to_owned();
                            let border = Stroke::new(1_f32, Color32::from_white_alpha(37));
                            let command = |label: &str| {
                                Button::new(label)
                                    .min_size(Vec2::splat(35.))
                                    .stroke(border)
                                    .fill(colors.soft)
                                    .corner_radius(8.)
                            };
                            if !matches!(key, "codexSubmit" | "codexSelectAll" | "codexNewline")
                                && ui
                                    .add_enabled(!current.is_empty(), command("×"))
                                    .on_hover_text(["Отключить", "Disable"][l])
                                    .clicked()
                            {
                                changed |= self.set(p, key, "")
                            }
                            let reset = default["shortcuts"][key].as_str().unwrap_or("");
                            if reset != current
                                && ui
                                    .add(command("↺"))
                                    .on_hover_text(["Сбросить", "Reset"][l])
                                    .clicked()
                            {
                                changed |= self.set(p, key, reset)
                            }
                            let caption = if recording {
                                ["Нажмите сочетание", "Press shortcut"][l].into()
                            } else if current.is_empty() {
                                ["Отключено", "Disabled"][l].into()
                            } else {
                                display(&current, cfg!(target_os = "macos"))
                            };
                            let button = Button::new(
                                RichText::new(&caption)
                                    .font(fonts::code(11.))
                                    .color(if recording { crate::BASE } else { colors.fg }),
                            )
                            .fill(if recording {
                                colors.accent
                            } else {
                                colors.soft
                            })
                            .stroke(border)
                            .corner_radius(8.);
                            let width =
                                (caption.chars().count() as f32 * 7. + 25.).clamp(84., 202.);
                            if ui.add_sized([width, 35.], button).clicked() {
                                self.capture = (!recording).then_some(key);
                                self.error = None;
                            }
                        });
                    });
                });
            if recording && let Some(error) = self.error {
                ui.colored_label(Color32::LIGHT_RED, text(error, l));
            }
            ui.add_space(3.);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn keyboard(key: Key, m: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: m,
        }
    }
    #[test]
    fn super_combinations_prevent_stray_text_without_swallowing_ime_and_paste() {
        let mut input = RawInput {
            events: vec![
                keyboard(Key::K, Modifiers::NONE),
                Event::Text("k".into()),
                Event::Paste("typed".into()),
                Event::Ime(ImeEvent::Commit("你好".into())),
                Event::Text("А".into()),
            ],
            ..Default::default()
        };
        apply_meta(&mut input);
        assert!(input.modifiers.mac_cmd && !input.modifiers.command && !input.modifiers.ctrl);
        let prefs = settings::platform("darwin");
        assert_eq!(
            shortcut(
                prefs["shortcuts"].as_object().unwrap(),
                &input.events[0],
                None
            ),
            Some("commandPalette")
        );
        assert!(
            matches!(&input.events[1..],[Event::Paste(_),Event::Ime(_),Event::Text(value)] if value=="А")
        );
    }
    #[test]
    fn contexts_presets_modifier_order_and_reset() {
        let mut p = settings::defaults();
        preset(&mut p, "macos");
        assert_eq!(p["canvasWheelOverride"], "Meta");
        assert!(assign(&mut p, "terminalCopy", "Meta+V").is_err());
        assert!(assign(&mut p, "terminalCopy", "Mouse3").is_err());
        assert!(assign(&mut p, "home", "Mouse3").is_ok());
        assert!(assign(&mut p, "renameWindow", "Mouse3").is_err());
        assert!(assign(&mut p, "home", "Enter").is_ok());
        let keys = p["shortcuts"].as_object().unwrap();
        let enter = keyboard(Key::Enter, Modifiers::NONE);
        assert_eq!(shortcut(keys, &enter, Some(1)), Some("codexSubmit"));
        assert_eq!(shortcut(keys, &enter, None), Some("home"));
        assert!(assign(&mut p, "codexSubmit", "").is_err());
        preset(&mut p, "windows");
        assert_eq!(p["canvasWheelOverride"], "Ctrl");
        assert_eq!(p["shortcuts"], settings::platform("win32")["shortcuts"]);
    }
    #[test]
    fn physical_binding_and_codex_keymap() {
        let mut event = keyboard(
            Key::J,
            Modifiers {
                mac_cmd: true,
                ..Default::default()
            },
        );
        if let Event::Key { physical_key, .. } = &mut event {
            *physical_key = Some(Key::A)
        }
        assert_eq!(binding(&event).unwrap(), "Meta+A");
        assert_eq!(codex("codexSelectAll", &event).unwrap(), "\x1b[97;9u");
        assert_eq!(codex("codexNewline", &event).unwrap(), "\x1b[13;2u");
        assert_eq!(codex("codexSubmitAlternate", &event).unwrap(), "\r");
    }

    #[test]
    fn native_clipboard_commands_cannot_be_recorded_as_unreachable_shortcuts() {
        let mut prefs = settings::defaults();
        let before = prefs.clone();
        for event in [Event::Cut, Event::Copy, Event::Paste("text".into())] {
            let mut editor = Editor {
                capture: Some("openSettings"),
                ..Default::default()
            };
            let raw = RawInput {
                events: vec![event],
                ..Default::default()
            };
            let _ = Context::default().run(raw, |ctx| {
                assert!(!editor.record(ctx, &mut prefs));
                assert_eq!(editor.error, Some("shortcutConflict"));
                assert_eq!(editor.capture, Some("openSettings"));
                assert_eq!(prefs, before);
            });
        }
    }
}
