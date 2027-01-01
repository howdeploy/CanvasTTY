//! Encode the keyboard mode negotiated by a local TUI, preserving ordinary text and IME input.
use alacritty_terminal::term::TermMode;
use eframe::egui::{Event, Key, Modifiers};
use std::{collections::HashMap, fmt::Write};

#[derive(Default, Clone)]
pub(crate) struct Keys {
    // A shortcut swallowed before reaching the PTY must not produce a release there.
    held: HashMap<Key, Option<char>>,
    pub(crate) modifiers: Modifiers,
    pub(crate) paste: Paste,
}

#[derive(Default, Clone)]
pub(crate) struct Paste {
    seen: bool,
    armed: bool,
}
impl Paste {
    // On X11 the command modifier can be released before V. egui-winit
    // swallows V-down when the clipboard contains an image without text.
    pub(crate) fn gestures<'a>(
        &'a mut self,
        events: &'a [Event],
        chord: Modifiers,
    ) -> impl Iterator<Item = usize> + 'a {
        self.armed |= chord.command && !chord.alt;
        events.iter().enumerate().filter_map(move |(i, e)| match e {
            Event::Paste(_) => {
                self.seen = true;
                Some(i)
            }
            Event::Key {
                key: Key::V,
                pressed: true,
                ..
            } => {
                self.seen = true;
                None
            }
            Event::Key {
                key: Key::V,
                pressed: false,
                ..
            } => {
                let armed = std::mem::take(&mut self.armed);
                (!std::mem::take(&mut self.seen) && armed && !chord.alt).then_some(i)
            }
            _ => None,
        })
    }
}

fn base(k: Key) -> Option<char> {
    match k {
        Key::Space => Some(' '),
        Key::Enter => Some('\r'),
        Key::Escape => Some('\x1b'),
        Key::Tab => Some('\t'),
        Key::Backspace => Some('\x7f'),
        Key::Minus => Some('-'),
        Key::Quote => Some('\''),
        _ => {
            let name = k.symbol_or_name();
            (name.len() == 1).then(|| char::from(name.as_bytes()[0].to_ascii_lowercase()))
        }
    }
}

fn control(k: Key) -> Option<char> {
    use Key::*;
    Some(match k {
        k if (A..=Z).contains(&k) => char::from(k as u8 - A as u8 + 1),
        Space | Num2 => '\0',
        OpenBracket | Num3 => '\x1b',
        Backslash | Num4 => '\x1c',
        CloseBracket | Num5 => '\x1d',
        Num6 => '\x1e',
        Minus | Num7 | Slash => '\x1f',
        Num8 | Questionmark => '\x7f',
        Backspace => '\x08',
        _ => return None,
    })
}

fn encode(
    k: Key,
    m: Modifiers,
    mode: TermMode,
    action: u8,
    text: Option<char>,
    mac: bool,
) -> String {
    use Key::*;
    let flags = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8 + 8 * m.mac_cmd as u8;
    let kitty = mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL);
    let report_all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    let releases = mode.contains(TermMode::REPORT_EVENT_TYPES);
    let released = action == 3;
    if (released && !releases) || (m.mac_cmd && !kitty) {
        return String::new();
    }
    // CanvasTTY reserves plain Shift+Enter for a literal line break in agent prompts.
    if k == Enter && flags == 2 && !released && !(releases && action == 2) {
        return "\x1b[13;2u".into();
    }
    let mut sequence = String::from("\x1b[");
    if let Some(code) = base(k) {
        let simple = matches!(k, Enter | Tab | Backspace);
        let physical = m.ctrl || m.mac_cmd || (mac && m.alt);
        let ch = if physical { code } else { text.unwrap_or(code) };
        if !kitty {
            if m.ctrl
                && let Some(c) = control(k)
            {
                return if m.alt {
                    format!("\x1b{c}")
                } else {
                    c.to_string()
                };
            }
            if k == Tab && flags == 2 {
                return "\x1b[Z".into();
            }
            if matches!(k, Enter | Escape | Tab) && (m.ctrl || m.shift) {
                return format!("\x1b[27;{flags};{}~", code as u32);
            }
            if m.alt {
                return format!("\x1b{ch}");
            }
            return if simple || k == Escape {
                code.to_string()
            } else {
                String::new()
            };
        }
        if simple && !report_all && flags == 1 {
            return if released {
                String::new()
            } else {
                code.to_string()
            };
        }
        if !released && !report_all && flags <= 2 && !simple && k != Escape {
            return String::new();
        }
        let plain = ch.to_lowercase().next().unwrap_or(ch);
        let _ = write!(sequence, "{}", plain as u32);
        if mode.contains(TermMode::REPORT_ALTERNATE_KEYS) {
            let shifted = m.shift && !released && ch != plain;
            if shifted {
                let _ = write!(sequence, ":{}", ch as u32);
            }
            if plain != code {
                if !shifted {
                    sequence.push(':');
                }
                let _ = write!(sequence, ":{}", code as u32);
            }
        }
        let typed = !released
            && !m.ctrl
            && !m.alt
            && !m.mac_cmd
            && !ch.is_control()
            && mode.contains(TermMode::REPORT_ASSOCIATED_TEXT);
        if flags != 1 || (releases && action != 1) {
            let _ = write!(sequence, ";{flags}");
            if releases && action != 1 {
                let _ = write!(sequence, ":{action}");
            }
        } else if typed {
            sequence.push(';');
        }
        if typed {
            let _ = write!(sequence, ";{}", ch as u32);
        }
        sequence.push('u');
        return sequence;
    }

    let (number, end) = match k {
        ArrowUp => (1, 'A'),
        ArrowDown => (1, 'B'),
        ArrowRight => (1, 'C'),
        ArrowLeft => (1, 'D'),
        Home => (1, 'H'),
        End => (1, 'F'),
        Insert => (2, '~'),
        Delete => (3, '~'),
        PageUp => (5, '~'),
        PageDown => (6, '~'),
        F1 => (1, 'P'),
        F2 => (1, 'Q'),
        F3 if !kitty && flags == 1 => (1, 'R'),
        F3 => (13, '~'),
        F4 => (1, 'S'),
        _ if (F5..=F12).contains(&k) => (
            [15, 17, 18, 19, 20, 21, 23, 24][k as usize - F5 as usize],
            '~',
        ),
        _ if (F13..=F35).contains(&k) && kitty => (57376 + k as usize - F13 as usize, 'u'),
        _ if (F13..=F20).contains(&k) => (
            [25, 26, 28, 29, 31, 32, 33, 34][k as usize - F13 as usize],
            '~',
        ),
        _ => return String::new(),
    };
    if number == 1 && flags == 1 && !releases {
        let app = if (F1..=F4).contains(&k) {
            !kitty
        } else {
            mode.contains(TermMode::APP_CURSOR)
        };
        return format!("\x1b{}{end}", if app { 'O' } else { '[' });
    }
    let _ = write!(sequence, "{number}");
    if flags != 1 || releases && (action != 1 || number == 1) {
        let _ = write!(sequence, ";{flags}");
        if releases && (action != 1 || number == 1) {
            let _ = write!(sequence, ":{action}");
        }
    }
    sequence.push(end);
    sequence
}

impl Keys {
    pub(crate) fn local_paste<'a>(
        &mut self,
        events: &'a [Event],
        chord: Modifiers,
        literal: bool,
        has_image: impl FnOnce() -> bool,
    ) -> std::borrow::Cow<'a, [Event]> {
        let mut keys = std::borrow::Cow::Borrowed(events);
        let image = std::cell::LazyCell::new(has_image);
        for i in self.paste.gestures(events, chord) {
            if literal || *image {
                keys.to_mut()[i] = Event::Text("\x16".into());
            }
        }
        keys
    }

    // egui-winit collapses Ctrl+V and Ctrl+Shift+V to Paste. A fast release can share that frame.
    pub(crate) fn chord(&self, key: Key, events: &[Event], current: Modifiers) -> Modifiers {
        if current.ctrl || current.mac_cmd {
            return current;
        }
        events
            .iter()
            .find_map(|e| match *e {
                Event::Key {
                    key: k,
                    physical_key,
                    modifiers,
                    pressed: false,
                    ..
                } if physical_key.unwrap_or(k) == key => Some(if modifiers.any() {
                    modifiers
                } else {
                    self.modifiers
                }),
                _ => None,
            })
            .unwrap_or(current)
    }

    pub(crate) fn event(
        &mut self,
        event: &Event,
        next: Option<&Event>,
        mode: TermMode,
        input: &mut String,
    ) -> bool {
        let Event::Key {
            key,
            physical_key,
            pressed,
            modifiers,
            repeat,
        } = *event
        else {
            return false;
        };
        let physical = physical_key.unwrap_or(key);
        let letter = next.and_then(|e| match e {
            Event::Text(text) if text.chars().count() == 1 => text.chars().next(),
            _ => None,
        });
        let (action, text) = if pressed {
            if mode.contains(TermMode::REPORT_EVENT_TYPES) {
                self.held.insert(physical, letter);
            }
            (if repeat { 2 } else { 1 }, letter)
        } else {
            let Some(text) = self.held.remove(&physical) else {
                return false;
            };
            (3, text)
        };
        let value = encode(
            physical,
            modifiers,
            mode,
            action,
            text,
            cfg!(target_os = "macos"),
        );
        input.push_str(&value);
        pressed
            && letter.is_some()
            && !value.is_empty()
            && base(physical).is_some_and(|c| !c.is_control())
    }
}

pub(crate) fn key(k: Key, m: Modifiers, mode: TermMode) -> String {
    encode(k, m, mode, 1, None, cfg!(target_os = "macos"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_only_paste_recovers_the_swallowed_press_once() {
        let mut state = Keys::default();
        let chord = Modifiers::COMMAND | Modifiers::SHIFT;
        let up = Event::Key {
            key: Key::V,
            physical_key: Some(Key::V),
            modifiers: chord,
            pressed: false,
            repeat: false,
        };
        let raw = Event::Text("\x16".into());
        let text = Event::Paste("label".into());
        let release = std::slice::from_ref(&up);
        let data = std::slice::from_ref(&text);
        let _ = state.local_paste(&[], chord, false, || panic!());
        assert_eq!(
            &*state.local_paste(release, Modifiers::NONE, false, || true),
            std::slice::from_ref(&raw)
        );
        assert_eq!(
            &*state.local_paste(release, chord, false, || true),
            std::slice::from_ref(&raw)
        );
        assert_eq!(
            &*state.local_paste(data, chord, false, || true),
            std::slice::from_ref(&raw)
        );
        assert_eq!(
            &*state.local_paste(release, chord, false, || panic!()),
            release
        );
        assert_eq!(&*state.local_paste(data, chord, false, || false), data);
        assert_eq!(
            &*state.local_paste(release, chord, false, || panic!()),
            release
        );
        assert_eq!(
            &*state.local_paste(release, Modifiers::NONE, false, || panic!()),
            release
        );
        assert_eq!(
            &*state.local_paste(data, chord, true, || panic!()),
            std::slice::from_ref(&raw)
        );
    }

    #[test]
    fn coalesced_key_up_preserves_the_recent_clipboard_chord_but_not_context_menu_paste() {
        let state = Keys {
            modifiers: Modifiers::CTRL,
            ..Default::default()
        };
        let release = Event::Key {
            key: Key::V,
            physical_key: Some(Key::V),
            modifiers: Modifiers::NONE,
            pressed: false,
            repeat: false,
        };
        assert_eq!(
            state.chord(Key::V, &[release], Modifiers::NONE),
            Modifiers::CTRL
        );
        assert_eq!(state.chord(Key::V, &[], Modifiers::NONE), Modifiers::NONE);
        assert_eq!(
            state.chord(Key::V, &[], Modifiers::CTRL | Modifiers::SHIFT),
            Modifiers::CTRL | Modifiers::SHIFT
        );
    }

    #[test]
    fn ghostty_reference_control_option_and_function_keys() {
        for (k, m, text, expected) in [
            (Key::B, Modifiers::ALT, Some('∫'), "\x1bb"),
            (Key::F, Modifiers::ALT, Some('ƒ'), "\x1bf"),
            (Key::D, Modifiers::ALT, Some('∂'), "\x1bd"),
            (
                Key::Minus,
                Modifiers::CTRL | Modifiers::SHIFT,
                Some('_'),
                "\x1f",
            ),
            (
                Key::Num6,
                Modifiers::CTRL | Modifiers::SHIFT,
                Some('^'),
                "\x1e",
            ),
            (Key::Delete, Modifiers::CTRL, None, "\x1b[3;5~"),
            (Key::F1, Modifiers::ALT, None, "\x1b[1;3P"),
            (Key::F3, Modifiers::CTRL, None, "\x1b[13;5~"),
            (Key::F12, Modifiers::SHIFT, None, "\x1b[24;2~"),
        ] {
            assert_eq!(
                encode(k, m, TermMode::NONE, 1, text, true),
                expected,
                "{k:?}"
            );
        }
    }

    #[test]
    fn negotiated_modes_cover_repeat_release_layout_and_text() {
        let mode = TermMode::DISAMBIGUATE_ESC_CODES | TermMode::REPORT_EVENT_TYPES;
        assert_eq!(
            encode(Key::Enter, Modifiers::SHIFT, mode, 2, None, false),
            "\x1b[13;2:2u"
        );
        assert_eq!(
            encode(Key::B, Modifiers::CTRL, mode, 2, None, false),
            "\x1b[98;5:2u"
        );
        assert_eq!(
            encode(Key::B, Modifiers::NONE, mode, 3, Some('Б'), false),
            "\x1b[1073;1:3u"
        );
        assert_eq!(
            encode(Key::ArrowLeft, Modifiers::NONE, mode, 1, None, false),
            "\x1b[1;1:1D"
        );
        assert_eq!(
            encode(Key::ArrowLeft, Modifiers::CTRL, mode, 3, None, false),
            "\x1b[1;5:3D"
        );
        assert_eq!(
            encode(Key::Enter, Modifiers::NONE, mode, 3, None, false),
            ""
        );
        assert_eq!(
            encode(
                Key::B,
                Modifiers::SHIFT,
                TermMode::KITTY_KEYBOARD_PROTOCOL,
                1,
                Some('Б'),
                false
            ),
            "\x1b[1073:1041:98;2;1041u"
        );
        assert_eq!(
            encode(
                Key::Enter,
                Modifiers::NONE,
                TermMode::REPORT_ALL_KEYS_AS_ESC,
                1,
                None,
                false
            ),
            "\x1b[13u"
        );
    }
}
