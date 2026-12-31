//! The Rust workspace owns application state. AppKit supplies the menus, the
//! responder chain for native text fields and the window-modal quit sheet.
use crate::*;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{NSObject, NSObjectProtocol, Sel},
    sel,
};
use objc2_app_kit::{
    NSAlert, NSAlertSecondButtonReturn, NSApplication, NSEventModifierFlags as Flags, NSMenu,
    NSMenuItem,
};
use objc2_foundation::NSString;
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

#[derive(Clone, Copy)]
enum Action {
    Update,
    Quit,
    Cancel,
    Confirmed,
    Close,
    Tab(Key, bool),
    Inspect,
    Reload(bool),
    Scale(i8),
    Edit(Sel, Edit),
}
#[derive(Clone, Copy)]
enum Edit {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    All,
}
#[derive(Clone)]
struct Queue {
    ctx: Context,
    messages: Rc<RefCell<VecDeque<Action>>>,
}
impl Queue {
    fn send(&self, action: Action) {
        self.messages.borrow_mut().push_back(action);
        self.ctx.request_repaint();
    }
}

struct State {
    queue: Queue,
    actions: RefCell<Vec<Action>>,
}
define_class!(
    #[unsafe(super(NSObject))]
    #[name="CanvasTTYRustMenuTarget"]
    #[thread_kind=MainThreadOnly]
    #[ivars=State]
    struct Target;
    unsafe impl NSObjectProtocol for Target {}
    impl Target{
        #[unsafe(method(canvasCommand:))]
        fn command(&self,sender:&NSMenuItem){
            if let Some(action)=self.ivars().actions.borrow().get(sender.tag() as usize).copied(){
                if let Action::Edit(selector,_)=action{
                    let ctx=&self.ivars().queue.ctx;
                    // AppKit can accept undo: on the window even when the active
                    // Rust editor owns a different undo stack.
                    if ctx.memory(|m|m.focused()).is_some_and(|id|TextEdit::load_state(ctx,id).is_some()){
                        self.ivars().queue.send(action);
                        return;
                    }
                    let app=NSApplication::sharedApplication(self.mtm());
                    // Standard editing selectors are one-argument NSResponder actions.
                    if unsafe{app.sendAction_to_from(selector,None,Some(sender))}{return}
                }
                self.ivars().queue.send(action);
            }
        }
    }
);

fn branch(parent: &NSMenu, title: &str) -> Retained<NSMenu> {
    let mtm = parent.mtm();
    let name = NSString::from_str(title);
    let item = NSMenuItem::new(mtm);
    item.setTitle(&name);
    let menu = NSMenu::initWithTitle(mtm.alloc(), &name);
    parent.addItem(&item);
    item.setSubmenu(Some(&menu));
    menu
}
fn item(
    parent: &NSMenu,
    title: &str,
    action: Sel,
    key: &str,
    extra: Flags,
) -> Retained<NSMenuItem> {
    // Every selector used below accepts a menu item sender.
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            parent.mtm().alloc(),
            &NSString::from_str(title),
            Some(action),
            &NSString::from_str(key),
        )
    };
    if !key.is_empty() {
        let primary = if key == "\t" {
            Flags::Control
        } else {
            Flags::Command
        };
        item.setKeyEquivalentModifierMask(primary | extra)
    }
    parent.addItem(&item);
    item
}
fn separator(parent: &NSMenu) {
    parent.addItem(&NSMenuItem::separatorItem(parent.mtm()));
}
impl Target {
    fn add(&self, parent: &NSMenu, title: &str, command: Action, key: &str, extra: Flags) {
        let mut list = self.ivars().actions.borrow_mut();
        let tag = list.len();
        list.push(command);
        let it = item(parent, title, sel!(canvasCommand:), key, extra);
        it.setTag(tag as isize);
        // The action above is defined on Target. NSMenuItem's target is weak.
        unsafe { it.setTarget(Some(self)) };
    }
    fn install(&self, english: bool, browser: bool) {
        let mtm = self.mtm();
        let app = NSApplication::sharedApplication(mtm);
        let root = NSMenu::new(mtm);
        let menu = branch(&root, "CanvasTTY");
        let none = Flags::empty();
        let l = usize::from(english);
        item(
            &menu,
            "About CanvasTTY",
            sel!(orderFrontStandardAboutPanel:),
            "",
            none,
        );
        self.add(
            &menu,
            ["Проверить обновления…", "Check for Updates…"][l],
            Action::Update,
            "",
            none,
        );
        separator(&menu);
        app.setServicesMenu(Some(&branch(&menu, "Services")));
        separator(&menu);
        item(&menu, "Hide CanvasTTY", sel!(hide:), "h", none);
        item(
            &menu,
            "Hide Others",
            sel!(hideOtherApplications:),
            "h",
            Flags::Option,
        );
        item(&menu, "Show All", sel!(unhideAllApplications:), "", none);
        separator(&menu);
        self.add(
            &menu,
            ["Выйти из CanvasTTY…", "Quit CanvasTTY…"][l],
            Action::Quit,
            "q",
            none,
        );
        // Cmd+W is reserved for card actions in CanvasTTY.
        let file = branch(&root, "File");
        self.add(&file, "Close Window", Action::Close, "", none);
        if browser {
            separator(&file);
            for (title, key, code, shift) in [
                (["Новая вкладка", "New Tab"], "t", Key::T, false),
                (["Закрыть вкладку", "Close Tab"], "w", Key::W, false),
                (["Вернуть вкладку", "Reopen Closed Tab"], "t", Key::T, true),
                (["Следующая вкладка", "Next Tab"], "\t", Key::Tab, false),
                (["Предыдущая вкладка", "Previous Tab"], "\t", Key::Tab, true),
                (["Адресная строка", "Location"], "l", Key::L, false),
            ] {
                self.add(
                    &file,
                    title[l],
                    Action::Tab(code, shift),
                    key,
                    if shift { Flags::Shift } else { none },
                );
            }
        }
        let edit = branch(&root, "Edit");
        let add = |title: &str, s: Sel, event, key: &str, flags| {
            self.add(&edit, title, Action::Edit(s, event), key, flags)
        };
        add("Undo", sel!(undo:), Edit::Undo, "z", none);
        add("Redo", sel!(redo:), Edit::Redo, "z", Flags::Shift);
        separator(&edit);
        add("Cut", sel!(cut:), Edit::Cut, "x", none);
        add("Copy", sel!(copy:), Edit::Copy, "c", none);
        add("Paste", sel!(paste:), Edit::Paste, "v", none);
        add(
            "Paste and Match Style",
            sel!(pasteAsPlainText:),
            Edit::Paste,
            "v",
            Flags::Option | Flags::Shift,
        );
        add("Delete", sel!(delete:), Edit::Delete, "", none);
        add("Select All", sel!(selectAll:), Edit::All, "a", none);
        separator(&edit);
        let subs = branch(&edit, "Substitutions");
        item(
            &subs,
            "Show Substitutions",
            sel!(orderFrontSubstitutionsPanel:),
            "",
            none,
        );
        separator(&subs);
        item(
            &subs,
            "Smart Quotes",
            sel!(toggleAutomaticQuoteSubstitution:),
            "",
            none,
        );
        item(
            &subs,
            "Smart Dashes",
            sel!(toggleAutomaticDashSubstitution:),
            "",
            none,
        );
        item(
            &subs,
            "Text Replacement",
            sel!(toggleAutomaticTextReplacement:),
            "",
            none,
        );
        let speech = branch(&edit, "Speech");
        item(&speech, "Start Speaking", sel!(startSpeaking:), "", none);
        item(&speech, "Stop Speaking", sel!(stopSpeaking:), "", none);
        let view = branch(&root, "View");
        self.add(&view, "Reload", Action::Reload(false), "r", none);
        self.add(
            &view,
            "Force Reload",
            Action::Reload(true),
            "r",
            Flags::Shift,
        );
        self.add(
            &view,
            "Toggle Developer Tools",
            Action::Inspect,
            "i",
            Flags::Option,
        );
        separator(&view);
        self.add(&view, "Actual Size", Action::Scale(0), "0", none);
        self.add(&view, "Zoom In", Action::Scale(1), "+", none);
        self.add(&view, "Zoom Out", Action::Scale(-1), "-", none);
        separator(&view);
        item(
            &view,
            "Toggle Full Screen",
            sel!(toggleFullScreen:),
            "f",
            Flags::Control,
        );
        let window = branch(&root, "Window");
        item(&window, "Minimize", sel!(performMiniaturize:), "m", none);
        item(&window, "Zoom", sel!(performZoom:), "", none);
        separator(&window);
        item(
            &window,
            "Bring All to Front",
            sel!(arrangeInFront:),
            "",
            none,
        );
        app.setWindowsMenu(Some(&window));
        app.setHelpMenu(Some(&branch(&root, "Help")));
        app.setMainMenu(Some(&root));
    }
}

#[derive(Default)]
pub struct Menu {
    target: Option<Retained<Target>>,
    english: bool,
    browser: bool,
    zoom: i8,
    inspect: bool,
    alert: Option<Retained<NSAlert>>,
}
impl Menu {
    pub fn factor(&self) -> f32 {
        1.2f32.powf(self.zoom as f32 * 0.5)
    }
    pub fn inspect(&mut self, ctx: &Context) {
        if self.inspect {
            Window::new("CanvasTTY · Inspector")
                .open(&mut self.inspect)
                .vscroll(true)
                .show(ctx, |ui| ctx.inspection_ui(ui));
        }
    }
    fn prepare(&mut self, ctx: &Context, english: bool, browser: bool, mtm: MainThreadMarker) {
        if self.target.is_some() && self.english == english && self.browser == browser {
            return;
        }
        let queue = self
            .target
            .as_ref()
            .map(|v| v.ivars().queue.clone())
            .unwrap_or_else(|| Queue {
                ctx: ctx.clone(),
                messages: Default::default(),
            });
        let object = Target::alloc(mtm).set_ivars(State {
            queue,
            actions: Default::default(),
        });
        let target: Retained<Target> = unsafe { msg_send![super(object), init] };
        target.install(english, browser);
        self.target = Some(target);
        self.english = english;
        self.browser = browser;
    }
    fn confirm(&mut self, mtm: MainThreadMarker) -> bool {
        if self.alert.is_some() {
            return true;
        }
        let app = NSApplication::sharedApplication(mtm);
        let Some(window) = app.mainWindow().or_else(|| app.keyWindow()).or_else(|| {
            // AppKit may not have assigned a key window during activation.
            let windows = app.windows();
            (0..windows.count())
                .map(|i| windows.objectAtIndex(i))
                .find(|w| w.isVisible() && w.canBecomeMainWindow())
        }) else {
            return false;
        };
        let l = usize::from(self.english);
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(
            ["Выйти из CanvasTTY?", "Quit CanvasTTY?"][l],
        ));
        alert.setInformativeText(&NSString::from_str(
            [
                "Активные сеансы терминала будут завершены.",
                "Active terminal sessions will end.",
            ][l],
        ));
        let cancel = alert.addButtonWithTitle(&NSString::from_str(["Отмена", "Cancel"][l]));
        cancel.setKeyEquivalent(&NSString::from_str("\r"));
        let _ = alert.addButtonWithTitle(&NSString::from_str(["Выйти", "Quit"][l]));
        let queue = self.target.as_ref().unwrap().ivars().queue.clone();
        let done = block2::RcBlock::new(move |answer: isize| {
            queue.send(if answer == NSAlertSecondButtonReturn {
                Action::Confirmed
            } else {
                Action::Cancel
            })
        });
        alert.beginSheetModalForWindow_completionHandler(&window, Some(&done));
        self.alert = Some(alert);
        true
    }
}
fn edit(raw: &mut RawInput, how: Edit) {
    let command = Modifiers {
        mac_cmd: true,
        command: true,
        ..Modifiers::NONE
    };
    match how {
        Edit::Copy => raw.events.push(Event::Copy),
        Edit::Cut => raw.events.push(Event::Cut),
        Edit::Paste => {
            if let Ok(text) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                raw.events.push(Event::Paste(text.replace("\r\n", "\n")));
            }
        }
        Edit::All | Edit::Delete | Edit::Undo | Edit::Redo => {
            let (key, modifiers) = match how {
                Edit::All => (Key::A, command),
                Edit::Delete => (Key::Delete, Modifiers::NONE),
                Edit::Undo => (Key::Z, command),
                _ => (Key::Z, command | Modifiers::SHIFT),
            };
            for pressed in [true, false] {
                raw.events.push(Event::Key {
                    key,
                    modifiers,
                    pressed,
                    physical_key: Some(key),
                    repeat: false,
                })
            }
        }
    }
}
impl Canvas {
    pub(crate) fn native_commands(&mut self, ctx: &Context, raw: &mut RawInput) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let browser = self.w.cards.iter().any(|c| {
            c.kind == BROWSER && Some(c.id) == self.focus && c.browser.visible_web().is_some()
        });
        self.mac_menu
            .prepare(ctx, self.w.prefs["locale"] == "en", browser, mtm);
        let queue = self.mac_menu.target.as_ref().unwrap().ivars().queue.clone();
        let pending = queue.messages.take();
        for action in pending {
            match action {
                Action::Update => {
                    self.panel.destination("updates");
                    self.panel.about.check_online(ctx);
                }
                Action::Quit => {
                    if !self.approved && !self.quitting && !self.mac_menu.confirm(mtm) {
                        self.quitting = true;
                    }
                }
                Action::Cancel => self.mac_menu.alert = None,
                Action::Confirmed => {
                    self.mac_menu.alert = None;
                    if self.dirty_materials() {
                        self.quitting = true
                    } else if self.save_now() {
                        self.approved = true;
                        ctx.send_viewport_cmd(ViewportCommand::Close)
                    }
                }
                Action::Close => self.request_exit(ctx, false),
                Action::Tab(key, shift) => {
                    if browser
                        && let Some(c) = self
                            .w
                            .cards
                            .iter_mut()
                            .find(|c| c.kind == BROWSER && Some(c.id) == self.focus)
                        && c.browser.shortcut(key, shift)
                    {
                        self.changed(ctx);
                    }
                }
                Action::Inspect => self.mac_menu.inspect = !self.mac_menu.inspect,
                Action::Reload(force) => {
                    if let Some(web) = self
                        .w
                        .cards
                        .iter()
                        .find(|c| Some(c.id) == self.focus && c.kind == BROWSER)
                        .and_then(|c| c.browser.visible_web())
                    {
                        if force {
                            use wry::WebViewExtMacOS;
                            let _ = unsafe { web.webview().reloadFromOrigin() };
                        } else {
                            let _ = web.reload();
                        }
                    } else {
                        if force {
                            fonts::apply(ctx, &self.w.prefs)
                        }
                        appearance::theme(ctx, &self.w.prefs);
                        ctx.request_repaint();
                    }
                }
                Action::Scale(step) => {
                    self.mac_menu.zoom = if step == 0 {
                        0
                    } else {
                        (self.mac_menu.zoom + step).clamp(-7, 10)
                    };
                    ctx.request_repaint();
                }
                Action::Edit(_, how) => {
                    #[cfg(feature = "visual-tests")]
                    if std::env::args().nth(1).as_deref() == Some("--menu-checks") {
                        eprintln!("Native edit routed to Rust");
                    }
                    if matches!(how, Edit::Paste)
                        && !self.modal()
                        && !ctx.wants_keyboard_input()
                        && self.w.cards.iter().any(|card| {
                            Some(card.id) == self.focus
                                && card.session.as_ref().is_some_and(|s| !s.closed())
                        })
                    {
                        raw.events.push(screen::clipboard_paste())
                    } else {
                        edit(raw, how)
                    }
                }
            }
        }
    }
}

#[cfg(feature = "visual-tests")]
#[derive(Default)]
pub(crate) struct Check {
    step: u8,
    frames: u8,
    typed: bool,
    last_edit: Option<Instant>,
}
#[cfg(feature = "visual-tests")]
impl Check {
    pub(crate) fn input(&mut self, ctx: &Context, input: &mut RawInput) {
        input.focused = true;
        if matches!(self.step, 6 | 7)
            && !self.typed
            && self.frames >= 2
            && ctx.memory(|m| m.has_focus(Id::new("search-preferences")))
        {
            input.events.push(Event::Text(
                if self.step == 6 { "Alpha" } else { "Beta" }.into(),
            ));
            self.typed = true;
            self.last_edit = Some(Instant::now());
        }
    }
    pub(crate) fn frame(&mut self, app: &mut Canvas, ctx: &Context, output: &std::path::Path) {
        assert!(
            app.started.elapsed() < Duration::from_secs(90),
            "AppKit check timed out at {}",
            self.step
        );
        ctx.request_repaint_after(Duration::from_millis(35));
        // egui's undoer groups edits less than one second apart.
        if matches!(self.step, 6 | 7)
            && self.frames >= 5
            && (!self.typed
                || self
                    .last_edit
                    .is_none_or(|t| t.elapsed() < Duration::from_millis(1100)))
        {
            return;
        }
        if self.frames < 5 && !app.approved {
            self.frames += 1;
            return;
        }
        let mtm = MainThreadMarker::new().unwrap();
        let native = NSApplication::sharedApplication(mtm);
        let root = native.mainMenu().unwrap();
        let sub = |i| root.itemAtIndex(i).unwrap().submenu().unwrap();
        let title = |m, i| sub(m).itemAtIndex(i).unwrap().title().to_string();
        let press = |m, i| sub(m).performActionForItemAtIndex(i);
        match self.step {
            0 => {
                app.w.prefs["locale"] = json!("ru");
            }
            1 => {
                assert!(root.numberOfItems() >= 6);
                let mut data = vec![];
                for i in 0..6 {
                    let menu = sub(i);
                    let rows=(0..menu.numberOfItems()).map(|n|{
                        let item=menu.itemAtIndex(n).unwrap();
                        json!({"title":item.title().to_string(),"key":item.keyEquivalent().to_string(),"flags":item.keyEquivalentModifierMask().bits()})
                    }).collect::<Vec<_>>();
                    data.push(json!({"title":menu.title().to_string(),"items":rows}));
                }
                std::fs::write(output.join("menu.json"), json!(data).to_string()).unwrap();
                assert_eq!(title(0, 1), "Проверить обновления…");
                assert_eq!(title(0, 9), "Выйти из CanvasTTY…");
                assert_eq!(title(1, 0), "Close Window");
                assert!(sub(1).itemAtIndex(0).unwrap().keyEquivalent().is_empty());
                assert_eq!(
                    sub(0).itemAtIndex(9).unwrap().keyEquivalent().to_string(),
                    "q"
                );
                press(3, 5);
            }
            2 => {
                assert!((app.mac_menu.factor() - 1.0954452).abs() < 0.0001);
                press(3, 5);
            }
            3 => {
                assert!((app.mac_menu.factor() - 1.2).abs() < 0.0001);
                press(3, 6);
                press(3, 4);
            }
            4 => {
                assert_eq!(app.mac_menu.factor(), 1.);
                press(1, 0);
            }
            5 => {
                assert!(app.quitting && !app.approved);
                app.quitting = false;
                app.w.prefs["locale"] = json!("en");
                app.w.prefs["confirmCloseWindow"] = json!(false);
                app.panel.test_section(0);
            }
            6 => {
                if !ctx.memory(|m| m.has_focus(Id::new("search-preferences"))) {
                    return;
                }
                assert!(app.panel.has_query("Alpha"));
                press(2, 8)
            }
            7 => {
                assert!(
                    app.panel.has_query("Beta"),
                    "Native select all did not replace Alpha"
                );
                press(2, 0)
            }
            8 => {
                assert!(
                    app.panel.has_query("Alpha"),
                    "Native undo failed, empty={}, unchanged={}",
                    app.panel.has_query(""),
                    app.panel.has_query("Beta")
                );
                press(2, 1)
            }
            9 => {
                assert!(app.panel.has_query("Beta"), "Native redo failed");
                app.panel.open = false;
            }
            10 => {
                assert_eq!(title(0, 1), "Check for Updates…");
                assert_eq!(title(0, 9), "Quit CanvasTTY…");
                press(0, 9);
            }
            11 => {
                let alert = app.mac_menu.alert.as_ref().expect("Missing quit sheet");
                assert_eq!(alert.messageText().to_string(), "Quit CanvasTTY?");
                let button = alert.buttons().objectAtIndex(0);
                assert_eq!(button.title().to_string(), "Cancel");
                unsafe { button.performClick(None) };
            }
            12 => {
                if app.mac_menu.alert.is_some() {
                    return;
                }
                assert!(!app.approved && !app.quitting);
                press(3, 2)
            }
            13 => {
                assert!(app.mac_menu.inspect);
                press(3, 2);
            }
            14 => {
                assert!(!app.mac_menu.inspect);
                press(0, 9);
            }
            15 => {
                let alert = app.mac_menu.alert.as_ref().unwrap();
                let button = alert.buttons().objectAtIndex(1);
                assert_eq!(button.title().to_string(), "Quit");
                unsafe { button.performClick(None) };
            }
            _ => {
                if !app.approved {
                    return;
                }
                assert!(app.path.is_file());
                std::fs::write(
                    output.join("passed.txt"),
                    "Menus, language, native close, zoom, inspection, cancel and confirm quit\n",
                )
                .unwrap();
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
        }
        eprintln!("AppKit step {} passed", self.step);
        self.frames = 0;
        self.typed = false;
        self.step += 1;
    }
}
