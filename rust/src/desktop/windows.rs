use super::{Bounds, Candidate, Result, UNAVAILABLE};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE, LPARAM},
    Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        RemoteDesktop::ProcessIdToSessionId,
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
    UI::{
        HiDpi::{
            AreDpiAwarenessContextsEqual, GetWindowDpiAwarenessContext,
            SetThreadDpiAwarenessContext,
        },
        WindowsAndMessaging::*,
    },
};
fn owner(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    pid
}
fn image_path(pid: u32) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut path = [0u16; 4096];
    let mut len = path.len() as u32;
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 {
            return None;
        }
    }
    Some(std::ffi::OsString::from_wide(&path[..len as usize]).into())
}
pub(super) fn parent_process() -> Option<u32> {
    let me = std::process::id();
    let mut row = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if all == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut ok = Process32FirstW(all, &mut row);
        while ok != 0 && row.th32ProcessID != me {
            ok = Process32NextW(all, &mut row);
        }
        CloseHandle(all);
        if ok == 0 {
            return None;
        }
    }
    let parent = row.th32ParentProcessID;
    (image_path(parent)? == image_path(me)?).then_some(parent)
}
pub(super) fn owns(parent: usize, expected: u32) -> bool {
    let window = parent as HWND;
    owner(window) == expected
        && unsafe { !SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(window)).is_null() }
}
pub(super) fn pump(dispatch: bool) {
    let mut m = MSG::default();
    unsafe {
        if !dispatch {
            // Service synchronous window messages while eframe waits for its child.
            PeekMessageW(&mut m, null_mut(), 0, 0, PM_NOREMOVE);
            return;
        }
        for _ in 0..64 {
            if PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) == 0 {
                break;
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}
fn candidate(hwnd: HWND) -> Option<Candidate> {
    let pid = owner(hwnd);
    if pid <= 1 || pid == std::process::id() {
        return None;
    }
    let mut own = 0;
    let mut other = 0;
    let mut cloaked = 0u32;
    let mut title = [0u16; 1024];
    // EnumWindows supplies top-level HWNDs. Never expose their addresses to the WebView.
    let n = unsafe {
        if IsWindowVisible(hwnd) == 0
            || !GetWindow(hwnd, GW_OWNER).is_null()
            || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0
            || ProcessIdToSessionId(std::process::id(), &mut own) == 0
            || ProcessIdToSessionId(pid, &mut other) == 0
            || own != other
            || (DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                (&mut cloaked as *mut u32).cast(),
                4,
            ) == 0
                && cloaked != 0)
        {
            return None;
        }
        let n = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
        if n <= 0 {
            return None;
        }
        n as usize
    };
    let process = image_path(pid)?.file_stem()?.to_string_lossy().into_owned();
    Some(Candidate {
        handle: hwnd as usize,
        pid,
        title: String::from_utf16_lossy(&title[..n]),
        process,
    })
}
unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> i32 {
    // The list is borrowed synchronously for the duration of EnumWindows.
    let out = unsafe { &mut *(data as *mut Vec<Candidate>) };
    if out.len() < 200
        && let Some(item) = candidate(hwnd)
    {
        out.push(item)
    }
    1
}
pub(super) fn list(_: usize) -> Result<Vec<Candidate>> {
    let mut out = Vec::<Candidate>::new();
    if unsafe { EnumWindows(Some(collect), (&mut out as *mut Vec<Candidate>) as LPARAM) } == 0 {
        return Err(UNAVAILABLE);
    }
    Ok(out)
}
pub(super) struct Window {
    window: HWND,
    host: HWND,
    pid: u32,
    style: i32,
    ext: i32,
    placement: WINDOWPLACEMENT,
    last: Option<Bounds>,
}
impl Window {
    pub(super) fn attach(parent: usize, handle: usize, pid: u32) -> Result<Self> {
        let window = handle as HWND;
        let parent = parent as HWND;
        let current_owner = owner(parent);
        if (current_owner != std::process::id() && Some(current_owner) != parent_process())
            || current_owner == pid
            || !list(0)?.iter().any(|w| w.handle == handle && w.pid == pid)
        {
            return Err(UNAVAILABLE);
        }
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // Parent and client must share DPI awareness. A foreign process must not have its mode reset.
        unsafe {
            if AreDpiAwarenessContextsEqual(
                GetWindowDpiAwarenessContext(parent),
                GetWindowDpiAwarenessContext(window),
            ) == 0
            {
                return Err("Window DPI modes differ");
            }
            if GetWindowPlacement(window, &mut placement) == 0 || owner(window) != pid {
                return Err(UNAVAILABLE);
            }
            let host = CreateWindowExW(
                0,
                windows_sys::core::w!("STATIC"),
                null(),
                WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                0,
                0,
                1,
                1,
                parent,
                null_mut(),
                null_mut(),
                null(),
            );
            if host.is_null() {
                return Err("Could not create desktop viewport");
            }
            let item = Self {
                window,
                host,
                pid,
                placement,
                style: GetWindowLongW(window, GWL_STYLE),
                ext: GetWindowLongW(window, GWL_EXSTYLE),
                last: None,
            };
            ShowWindow(window, SW_RESTORE);
            let style =
                ((item.style as u32 & !(WS_POPUP | WS_CAPTION | WS_THICKFRAME)) | WS_CHILD) as i32;
            SetWindowLongW(window, GWL_STYLE, style);
            if GetWindowLongW(window, GWL_STYLE) != style {
                return Err("Window refused native embedding");
            }
            SetParent(window, host);
            if GetParent(window) != host {
                return Err("Cannot set desktop viewport parent");
            }
            ShowWindow(window, SW_SHOW);
            Ok(item)
        }
    }
    pub(super) fn place(&mut self, bounds: Option<Bounds>) -> Result<()> {
        unsafe {
            if owner(self.window) != self.pid || GetParent(self.window) != self.host {
                return Err(UNAVAILABLE);
            }
            if bounds == self.last {
                return Ok(());
            }
            if let Some(b) = bounds {
                let (w, h) = (b.width as i32, b.height as i32);
                if SetWindowPos(
                    self.window,
                    null_mut(),
                    0,
                    0,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_ASYNCWINDOWPOS,
                ) == 0
                    || SetWindowPos(
                        self.host,
                        HWND_TOP,
                        b.x,
                        b.y,
                        w,
                        h,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    ) == 0
                {
                    return Err(UNAVAILABLE);
                }
            } else {
                ShowWindow(self.host, SW_HIDE);
            }
            self.last = bounds;
        }
        Ok(())
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            if owner(self.window) == self.pid {
                if GetParent(self.window) == self.host {
                    SetParent(self.window, null_mut());
                    if GetParent(self.window) == self.host {
                        return;
                    }
                }
                SetWindowLongW(self.window, GWL_STYLE, self.style);
                SetWindowLongW(self.window, GWL_EXSTYLE, self.ext);
                SetWindowPlacement(self.window, &self.placement);
                ShowWindow(self.window, self.placement.showCmd as i32);
            }
            DestroyWindow(self.host);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
        time::{Duration, Instant},
    };

    #[test]
    #[ignore = "requires an isolated Windows interactive desktop"]
    fn native_window_lifecycle() {
        if std::env::var_os("CANVASTTY_LEASE_TEST").is_some() {
            return super::super::run_host();
        }
        let child = std::env::var_os("CANVASTTY_WIN_CHILD").is_some();
        // Both processes only act on the test window returned by the pipe.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                windows_sys::core::w!("STATIC"),
                windows_sys::core::w!("CanvasTTY test surface"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                80,
                70,
                410,
                380,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            )
        };
        assert!(!hwnd.is_null());
        if child {
            println!("CANDIDATE {}", hwnd as usize);
            let end = Instant::now() + Duration::from_secs(30);
            while Instant::now() < end && unsafe { IsWindow(hwnd) } != 0 {
                let mut msg = MSG::default();
                unsafe {
                    while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            return;
        }
        let mut client = Command::new(std::env::current_exe().unwrap())
            .args(["native_window_lifecycle", "--ignored", "--nocapture"])
            .env("CANVASTTY_WIN_CHILD", "1")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let handle: usize = BufReader::new(client.stdout.as_mut().unwrap())
            .lines()
            .map_while(|v| v.ok())
            .find_map(|s| s.split_once("CANDIDATE ")?.1.parse().ok())
            .unwrap();
        let target = handle as HWND;
        let style = unsafe { GetWindowLongW(target, GWL_STYLE) };
        assert_eq!(owner(target), client.id());
        assert!(
            list(hwnd as usize)
                .unwrap()
                .iter()
                .any(|c| c.handle == handle && c.pid == client.id())
        );
        assert!(Window::attach(hwnd as usize, handle, client.id() + 1).is_err());
        let mut view = Window::attach(hwnd as usize, handle, client.id()).unwrap();
        view.place(Some(Bounds {
            x: 10,
            y: 40,
            width: 280,
            height: 170,
        }))
        .unwrap();
        assert_eq!(unsafe { GetParent(target) }, view.host);
        assert_ne!(unsafe { IsWindowVisible(target) }, 0);
        view.place(None).unwrap();
        assert_eq!(unsafe { IsWindowVisible(target) }, 0);
        drop(view);
        for expire in [false, true] {
            let mut lease =
                super::super::lease::Lease::attach(hwnd as usize, handle, client.id()).unwrap();
            assert!(!unsafe { GetParent(target) }.is_null());
            assert!(lease.update(
                Some(Bounds {
                    x: 10,
                    y: 40,
                    width: 290,
                    height: 150
                }),
                vec![]
            ));
            let limit = Instant::now() + Duration::from_secs(2);
            while unsafe { IsWindowVisible(target) } == 0 && Instant::now() < limit {
                pump(true);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_ne!(unsafe { IsWindowVisible(target) }, 0);
            if expire {
                let limit = Instant::now() + Duration::from_secs(5);
                while !unsafe { GetParent(target) }.is_null() && Instant::now() < limit {
                    pump(true);
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(unsafe { GetParent(target) }.is_null());
            }
            drop(lease);
            assert!(unsafe { GetParent(target) }.is_null());
            assert_eq!(unsafe { GetWindowLongW(target, GWL_STYLE) }, style);
        }
        unsafe {
            assert!(GetParent(target).is_null());
            assert_eq!(GetWindowLongW(target, GWL_STYLE), style);
            assert_ne!(IsWindowVisible(target), 0);
            PostMessageW(target, WM_CLOSE, 0, 0);
            DestroyWindow(hwnd);
        }
        assert!(client.wait().unwrap().success());
    }
}
