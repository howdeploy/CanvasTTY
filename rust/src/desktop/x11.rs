use super::{Bounds, Candidate, UNAVAILABLE};
use std::{fs, os::unix::fs::MetadataExt};
use x11rb::{
    COPY_DEPTH_FROM_PARENT,
    connection::Connection,
    protocol::{
        shape::{ConnectionExt as _, SK, SO},
        xfixes::{ConnectionExt as _, SaveSetMapping, SaveSetMode, SaveSetTarget},
        xproto::{
            self as x, AtomEnum, ConfigureWindowAux, ConnectionExt as _, MapState, StackMode,
            WindowClass,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

x11rb::atom_manager! {
    Atoms: AtomCookies {
        _NET_CLIENT_LIST, _NET_WM_PID, _NET_WM_WINDOW_TYPE, _NET_WM_WINDOW_TYPE_NORMAL,
        _NET_WM_NAME, _NET_WM_STATE, _NET_WM_DESKTOP,
    }
}
struct Server {
    conn: RustConnection,
    root: u32,
    atoms: Atoms,
}

pub(super) fn parent_process() -> Option<u32> {
    // A window host only accepts the pipe of another copy of this executable.
    let pid = unsafe { libc::getppid() };
    let parent = fs::metadata(format!("/proc/{pid}/exe")).ok()?;
    let me = fs::metadata("/proc/self/exe").ok()?;
    (pid > 1 && parent.dev() == me.dev() && parent.ino() == me.ino()).then_some(pid as u32)
}

pub(super) fn owns(parent: usize, owner: u32) -> bool {
    Server::connect(parent)
        .and_then(|s| s.pid(parent.try_into()?))
        .ok()
        == Some(owner)
}

pub(crate) fn picker_focus() -> Option<impl FnOnce()> {
    let (conn, screen) = x11rb::connect(None).ok()?;
    let previous = conn.get_input_focus().ok()?.reply().ok()?.focus;
    let atoms = Atoms::new(&conn).ok()?.reply().ok()?;
    let server = Server {
        root: conn.setup().roots[screen].root,
        atoms,
        conn,
    };
    let owner = std::process::id();
    if previous <= 1 || server.pid(previous).ok()? != owner {
        return None;
    }
    Some(move || {
        // Xwayland without a window manager can leave focus at PointerRoot after GTK closes.
        if server.pid(previous).ok() == Some(owner)
            && let Ok(cookie) = server.conn.get_input_focus()
            && cookie.reply().is_ok_and(|reply| reply.focus == 1)
            && let Ok(set) = server.conn.set_input_focus(
                x::InputFocus::POINTER_ROOT,
                previous,
                x11rb::CURRENT_TIME,
            )
        {
            let _ = set.check();
        }
    })
}

fn identity(pid: u32) -> Result<u64> {
    let dir = format!("/proc/{pid}");
    if pid <= 1
        || pid == std::process::id()
        || fs::metadata(&dir)?.uid() != unsafe { libc::getuid() }
    {
        return Err(UNAVAILABLE.into());
    }
    let row = fs::read_to_string(format!("{dir}/stat"))?;
    Ok(row
        .rsplit_once(')')
        .ok_or(UNAVAILABLE)?
        .1
        .split_whitespace()
        .nth(19)
        .ok_or(UNAVAILABLE)?
        .parse()?)
}
impl Server {
    fn connect(parent: usize) -> Result<Self> {
        let (conn, _) = x11rb::connect(None)?;
        let root = conn.get_geometry(parent.try_into()?)?.reply()?.root;
        let atoms = Atoms::new(&conn)?.reply()?;
        Ok(Self { conn, root, atoms })
    }
    fn property(&self, id: u32, key: u32) -> Result<x::GetPropertyReply> {
        Ok(self
            .conn
            .get_property(false, id, key, AtomEnum::ANY, 0, 2048)?
            .reply()?)
    }
    fn pid(&self, id: u32) -> Result<u32> {
        let data = self.property(id, self.atoms._NET_WM_PID)?;
        if data.type_ != u32::from(AtomEnum::CARDINAL) || data.value_len != 1 {
            return Err(UNAVAILABLE.into());
        }
        data.value32()
            .and_then(|mut a| a.next())
            .ok_or_else(|| UNAVAILABLE.into())
    }
    fn candidate(&self, id: u32) -> Result<Candidate> {
        let attrs = self.conn.get_window_attributes(id)?.reply()?;
        if attrs.map_state != MapState::VIEWABLE
            || attrs.override_redirect
            || attrs.class != WindowClass::INPUT_OUTPUT
        {
            return Err(UNAVAILABLE.into());
        }
        let pid = self.pid(id)?;
        identity(pid)?;
        if self
            .property(id, AtomEnum::WM_TRANSIENT_FOR.into())?
            .value_len
            != 0
        {
            return Err(UNAVAILABLE.into());
        }
        let kind = self.property(id, self.atoms._NET_WM_WINDOW_TYPE)?;
        if kind.value_len != 0
            && !kind
                .value32()
                .is_some_and(|mut v| v.any(|k| k == self.atoms._NET_WM_WINDOW_TYPE_NORMAL))
        {
            return Err(UNAVAILABLE.into());
        }
        let mut name = self.property(id, self.atoms._NET_WM_NAME)?;
        if name.value_len == 0 {
            name = self.property(id, AtomEnum::WM_NAME.into())?;
        }
        if name.format != 8 || name.value.is_empty() {
            return Err(UNAVAILABLE.into());
        }
        Ok(Candidate {
            handle: id as usize,
            pid,
            title: String::from_utf8_lossy(&name.value)
                .chars()
                .take(512)
                .collect(),
            process: fs::read_to_string(format!("/proc/{pid}/comm"))?
                .trim()
                .chars()
                .take(128)
                .collect(),
        })
    }
    fn ids(&self) -> Result<Vec<u32>> {
        let prop = self.property(self.root, self.atoms._NET_CLIENT_LIST)?;
        if let Some(v) = prop.value32() {
            return Ok(v.take(2000).collect());
        }
        Ok(self
            .conn
            .query_tree(self.root)?
            .reply()?
            .children
            .into_iter()
            .take(2000)
            .collect())
    }
}

pub(super) fn list(parent: usize) -> super::Result<Vec<Candidate>> {
    let server = Server::connect(parent).map_err(|_| "X11 display unavailable")?;
    Ok(server
        .ids()
        .map_err(|_| "Cannot list X11 windows")?
        .into_iter()
        .filter(|&w| w as usize != parent)
        .filter_map(|w| server.candidate(w).ok())
        .take(200)
        .collect())
}

pub(super) struct Window {
    server: Server,
    child: u32,
    container: u32,
    pid: u32,
    birth: u64,
    original: ConfigureWindowAux,
    props: [(u32, x::GetPropertyReply); 2],
    last: Option<Bounds>,
    clips: Vec<Bounds>,
    checked: std::time::Instant,
}

impl Window {
    pub(super) fn attach(parent: usize, handle: usize, pid: u32) -> super::Result<Self> {
        Self::open(parent, handle, pid).map_err(|_| UNAVAILABLE)
    }
    fn open(parent: usize, handle: usize, pid: u32) -> Result<Self> {
        let server = Server::connect(parent)?;
        let child = handle.try_into()?;
        if parent == handle
            || !server.ids()?.contains(&child)
            || server.candidate(child)?.pid != pid
        {
            return Err(UNAVAILABLE.into());
        }
        let birth = identity(pid)?;
        let conn = &server.conn;
        let place = conn
            .translate_coordinates(child, server.root, 0, 0)?
            .reply()?;
        let old = conn.get_geometry(child)?.reply()?;
        let original = ConfigureWindowAux::new()
            .x(i32::from(place.dst_x) - i32::from(old.border_width))
            .y(i32::from(place.dst_y) - i32::from(old.border_width))
            .width(u32::from(old.width))
            .height(u32::from(old.height))
            .border_width(u32::from(old.border_width));
        let save = |key| -> Result<_> { Ok((key, server.property(child, key)?)) };
        let props = [
            save(server.atoms._NET_WM_STATE)?,
            save(server.atoms._NET_WM_DESKTOP)?,
        ];
        conn.xfixes_query_version(5, 0)?.reply()?;
        let container = conn.generate_id()?;
        conn.create_window(
            COPY_DEPTH_FROM_PARENT,
            container,
            parent as u32,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &x::CreateWindowAux::new(),
        )?
        .check()?;
        // The separate X connection's save set reparents the client to root if we exit unexpectedly.
        conn.xfixes_change_save_set(
            SaveSetMode::INSERT,
            SaveSetTarget::ROOT,
            SaveSetMapping::MAP,
            child,
        )?
        .check()?;
        let window = Self {
            server,
            child,
            container,
            pid,
            birth,
            original,
            props,
            last: None,
            clips: vec![],
            checked: std::time::Instant::now(),
        };
        let conn = &window.server.conn;
        conn.reparent_window(child, container, 0, 0)?.check()?;
        conn.configure_window(child, &ConfigureWindowAux::new().border_width(0u32))?
            .check()?;
        conn.map_window(child)?.check()?;
        Ok(window)
    }
    fn valid(&self) -> bool {
        self.server.pid(self.child).ok() == Some(self.pid)
            && identity(self.pid).ok() == Some(self.birth)
            && self
                .server
                .conn
                .query_tree(self.child)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|r| r.parent == self.container)
    }
    pub(super) fn place_clipped(
        &mut self,
        bounds: Option<Bounds>,
        clips: &[Bounds],
    ) -> super::Result<()> {
        if self.checked.elapsed() >= std::time::Duration::from_millis(500) || self.last != bounds {
            if !self.valid() {
                return Err(UNAVAILABLE);
            }
            self.checked = std::time::Instant::now();
        }
        if self.last == bounds && clips == self.clips {
            return Ok(());
        }
        self.update(bounds, clips).map_err(|_| UNAVAILABLE)?;
        self.last = bounds;
        self.clips.clear();
        self.clips.extend_from_slice(clips);
        Ok(())
    }
    fn update(&self, bounds: Option<Bounds>, clips: &[Bounds]) -> Result<()> {
        let conn = &self.server.conn;
        if let Some(b) = bounds {
            let size = ConfigureWindowAux::new().width(b.width).height(b.height);
            conn.configure_window(self.child, &size)?.check()?;
            conn.configure_window(
                self.container,
                &size.x(b.x).y(b.y).stack_mode(StackMode::ABOVE),
            )?
            .check()?;
            if self.last != bounds || !clips.is_empty() || !self.clips.is_empty() {
                let all = [x::Rectangle {
                    x: 0,
                    y: 0,
                    width: b.width as u16,
                    height: b.height as u16,
                }];
                let cut = clips
                    .iter()
                    .map(|r| x::Rectangle {
                        x: r.x as i16,
                        y: r.y as i16,
                        width: r.width as u16,
                        height: r.height as u16,
                    })
                    .collect::<Vec<_>>();
                for kind in [SK::BOUNDING, SK::INPUT] {
                    conn.shape_rectangles(
                        SO::SET,
                        kind,
                        x::ClipOrdering::UNSORTED,
                        self.container,
                        0,
                        0,
                        &all,
                    )?
                    .check()?;
                    if !cut.is_empty() {
                        conn.shape_rectangles(
                            SO::SUBTRACT,
                            kind,
                            x::ClipOrdering::UNSORTED,
                            self.container,
                            0,
                            0,
                            &cut,
                        )?
                        .check()?;
                    }
                }
            }
            conn.map_window(self.container)?.check()?;
        } else {
            conn.unmap_window(self.container)?.check()?;
        }
        Ok(())
    }
    fn restore(&self) -> Result<()> {
        if !self.valid() {
            return Ok(());
        }
        let conn = &self.server.conn;
        conn.reparent_window(
            self.child,
            self.server.root,
            self.original.x.unwrap_or_default() as i16,
            self.original.y.unwrap_or_default() as i16,
        )?
        .check()?;
        conn.configure_window(self.child, &self.original)?.check()?;
        for (key, v) in &self.props {
            if v.type_ == 0 {
                conn.delete_property(self.child, *key)?.check()?;
            } else if v.bytes_after == 0
                && let Some(values) = v.value32()
            {
                conn.change_property32(
                    x::PropMode::REPLACE,
                    self.child,
                    *key,
                    v.type_,
                    &values.collect::<Vec<_>>(),
                )?
                .check()?;
            }
        }
        conn.map_window(self.child)?.check()?;
        conn.xfixes_change_save_set(
            SaveSetMode::DELETE,
            SaveSetTarget::ROOT,
            SaveSetMapping::MAP,
            self.child,
        )?
        .check()?;
        Ok(())
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
    };
    fn make_window(c: &RustConnection, root: u32) -> u32 {
        let id = c.generate_id().unwrap();
        c.create_window(
            0,
            id,
            root,
            7,
            11,
            340,
            240,
            1,
            WindowClass::INPUT_OUTPUT,
            0,
            &Default::default(),
        )
        .unwrap()
        .check()
        .unwrap();
        let atoms = Atoms::new(c).unwrap().reply().unwrap();
        c.change_property32(
            x::PropMode::REPLACE,
            id,
            atoms._NET_WM_PID,
            AtomEnum::CARDINAL,
            &[std::process::id()],
        )
        .unwrap();
        c.change_property8(
            x::PropMode::REPLACE,
            id,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            b"CanvasTTY test window",
        )
        .unwrap();
        c.map_window(id).unwrap().check().unwrap();
        id
    }
    #[test]
    #[ignore = "requires isolated Xvfb without a window manager and GTK_USE_PORTAL=0"]
    fn native_chooser_releases_input_without_owning_a_browser_window() {
        use gtk::{ResponseType, prelude::*};
        use std::{cell::Cell, rc::Rc, time::Duration};
        gtk::init().unwrap();
        let (conn, screen) = x11rb::connect(None).unwrap();
        let root = conn.setup().roots[screen].root;
        let main = make_window(&conn, root);
        let other = make_window(&conn, root);
        let conn = Rc::new(conn);
        let visible = {
            let conn = conn.clone();
            Rc::new(move || {
                conn.query_tree(root)
                    .unwrap()
                    .reply()
                    .unwrap()
                    .children
                    .into_iter()
                    .filter(|id| {
                        conn.get_window_attributes(*id)
                            .unwrap()
                            .reply()
                            .is_ok_and(|a| a.map_state == MapState::VIEWABLE)
                    })
                    .count()
            })
        };
        let before = visible();
        let focus = {
            let conn = conn.clone();
            Rc::new(move |id: u32| {
                conn.set_input_focus(x::InputFocus::POINTER_ROOT, id, x11rb::CURRENT_TIME)
                    .unwrap()
                    .check()
                    .unwrap()
            })
        };
        for target in [1, other] {
            focus(main);
            let opened = Rc::new(Cell::new(false));
            let mapped = opened.clone();
            let in_dialog = visible.clone();
            let transfer = focus.clone();
            let start = std::time::Instant::now();
            gtk::glib::timeout_add_local(Duration::from_millis(40), move || {
                for widget in gtk::Window::list_toplevels() {
                    if let Ok(dialog) = widget.downcast::<gtk::FileChooserDialog>()
                        && gtk::prelude::WidgetExt::is_visible(&dialog)
                    {
                        dialog.display().sync();
                        mapped.set(dialog.is_mapped() && in_dialog() > before);
                        if !mapped.get() && start.elapsed() < Duration::from_secs(10) {
                            return gtk::glib::ControlFlow::Continue;
                        }
                        transfer(target);
                        dialog.response(ResponseType::Cancel);
                        return gtk::glib::ControlFlow::Break;
                    }
                }
                gtk::glib::ControlFlow::Continue
            });
            assert!(crate::workshop::folder().is_none());
            assert!(opened.get());
            std::thread::sleep(Duration::from_millis(130));
            assert_eq!(
                visible(),
                before,
                "the dismissed chooser still covers the workspace"
            );
            assert_eq!(
                conn.get_input_focus().unwrap().reply().unwrap().focus,
                if target == 1 { main } else { other }
            );
        }
    }
    #[test]
    #[ignore = "requires isolated Xvfb without a window manager"]
    fn native_window_lifecycle() {
        if std::env::var_os("CANVASTTY_LEASE_TEST").is_some() {
            return super::super::run_host();
        }
        let (conn, screen) = x11rb::connect(None).unwrap();
        let root = conn.setup().roots[screen].root;
        let id = make_window(&conn, root);
        if std::env::var_os("CANVASTTY_X11_CHILD").is_some() {
            println!("CANDIDATE {id}");
            std::io::stdin().read_line(&mut String::new()).unwrap();
            return;
        }
        let mut child = Command::new(std::env::current_exe().unwrap())
            .env("CANVASTTY_X11_CHILD", "1")
            .args(["native_window_lifecycle", "--ignored", "--nocapture"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let target: u32 = BufReader::new(child.stdout.as_mut().unwrap())
            .lines()
            .map_while(|l| l.ok())
            .find_map(|s| s.split_once("CANDIDATE ")?.1.parse().ok())
            .unwrap();
        let candidates = list(id as usize).unwrap();
        assert!(
            candidates
                .iter()
                .any(|w| w.handle == target as usize && w.pid == child.id())
        );
        assert!(!candidates.iter().any(|w| w.handle == id as usize));
        assert!(Window::attach(id as usize, target as usize, child.id() + 1).is_err());
        let mut view = Window::attach(id as usize, target as usize, child.id()).unwrap();
        let area = Bounds {
            x: 4,
            y: 50,
            width: 320,
            height: 150,
        };
        view.place_clipped(Some(area), &[]).unwrap();
        let geo = || conn.get_geometry(target).unwrap().reply().unwrap();
        let map = || {
            conn.get_window_attributes(target)
                .unwrap()
                .reply()
                .unwrap()
                .map_state
        };
        let parent = || conn.query_tree(target).unwrap().reply().unwrap().parent;
        assert_eq!(parent(), view.container);
        assert_eq!(
            (geo().width, geo().height, map()),
            (320, 150, MapState::VIEWABLE)
        );
        let cut = Bounds {
            x: 0,
            y: 0,
            width: 70,
            height: 150,
        };
        view.place_clipped(Some(area), &[cut]).unwrap();
        for k in [SK::BOUNDING, SK::INPUT] {
            let shape = conn
                .shape_get_rectangles(view.container, k)
                .unwrap()
                .reply()
                .unwrap();
            assert_eq!(shape.rectangles.len(), 1);
            assert_eq!(
                (shape.rectangles[0].x, shape.rectangles[0].width),
                (70, 250)
            );
        }
        view.place_clipped(Some(area), &[]).unwrap();
        assert_eq!(
            conn.shape_get_rectangles(view.container, SK::INPUT)
                .unwrap()
                .reply()
                .unwrap()
                .rectangles[0]
                .width,
            area.width as u16
        );
        view.place_clipped(None, &[]).unwrap();
        assert_eq!(map(), MapState::UNVIEWABLE);
        drop(view);
        assert_eq!(parent(), root);
        assert_eq!(
            (
                geo().x,
                geo().y,
                geo().width,
                geo().height,
                geo().border_width,
                map()
            ),
            (7, 11, 340, 240, 1, MapState::VIEWABLE)
        );
        for expire in [false, true] {
            let mut lease =
                super::super::lease::Lease::attach(id as usize, target as usize, child.id())
                    .unwrap();
            assert_ne!(parent(), root);
            assert!(lease.update(Some(area), vec![cut]));
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while geo().width != 320 && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(geo().width, 320);
            if expire {
                // The client must come back even while the host pipe remains open.
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while parent() != root && std::time::Instant::now() < deadline {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                assert_eq!(parent(), root);
            }
            drop(lease);
            assert_eq!(
                (parent(), geo().width, map()),
                (root, 340, MapState::VIEWABLE)
            );
        }
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
    }
}
