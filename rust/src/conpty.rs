//! ConPTY has two independent completion signals. The process handle can signal
//! before conhost writes the last frame. Keep reading until the pipe reaches EOF.
use super::*;
use alacritty_terminal::vte::ansi::Processor;
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    io::{Read, Write},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::ExitStatusExt,
    },
    path::PathBuf,
    ptr::{null, null_mut},
    sync::mpsc,
    thread,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_CANCELLED, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{Console::*, Threading::*},
    UI::WindowsAndMessaging::{SPI_GETHUNGAPPTIMEOUT, SystemParametersInfoW},
};

#[derive(Default)]
pub struct Options {
    pub shell: Option<Shell>,
    pub working_directory: Option<PathBuf>,
    pub env: HashMap<String, String>,
    pub clear_env: bool,
    pub(crate) alias_dir: Option<tempfile::TempDir>,
}
pub struct Shell {
    program: String,
    args: Vec<String>,
}
impl Shell {
    pub fn new(program: String, args: Vec<String>) -> Self {
        Self { program, args }
    }
}
struct Console(HPCON);
impl Drop for Console {
    fn drop(&mut self) {
        // Only the supervisor closes this handle. The output reader runs independently.
        unsafe { ClosePseudoConsole(self.0) }
    }
}
fn dimensions(s: WindowSize) -> COORD {
    COORD {
        X: s.num_cols.clamp(1, i16::MAX as u16) as i16,
        Y: s.num_lines.clamp(1, i16::MAX as u16) as i16,
    }
}
fn wide(value: &OsStr) -> io::Result<Vec<u16>> {
    let mut units = value.encode_wide().collect::<Vec<_>>();
    if units.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Unexpected NUL",
        ));
    }
    units.push(0);
    Ok(units)
}
fn quoted(value: &str) -> String {
    let mut out = String::from("\"");
    let mut slash = 0;
    for c in value.chars() {
        if c == '\\' {
            slash += 1;
            continue;
        }
        let count = if c == '"' { 2 * slash + 1 } else { slash };
        out.extend(std::iter::repeat_n('\\', count));
        out.push(c);
        slash = 0;
    }
    out.extend(std::iter::repeat_n('\\', 2 * slash));
    out.push('"');
    out
}

// cmd parses an npm shim's %* twice. Escape the executable once and quoted
// arguments twice, as in the upstream windows-batch launcher.
pub fn batch_line(path: &std::path::Path, args: &[String]) -> io::Result<(PathBuf, String)> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "Invalid Windows CLI arguments");
    let executable = path.to_str().ok_or_else(invalid)?;
    if !path.is_absolute()
        || executable.contains(['"', '%'])
        || executable.chars().any(char::is_control)
    {
        return Err(invalid());
    }
    let escape = |text: &str| {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            if "()[]%!^\"\x60<>&|;, *?\t".contains(c) {
                out.push('^')
            }
            out.push(c);
        }
        out
    };
    let command = crate::cli::command_prompt()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Missing cmd.exe"))?;
    let mut line = format!("/d /v:off /s /c \"{}", escape(executable));
    for arg in args {
        if arg.chars().any(|c| c.is_control() && c != '\t') {
            return Err(invalid());
        }
        line.push(' ');
        line.push_str(&escape(&escape(&quoted(arg))));
    }
    line.push('"');
    if line.encode_utf16().count() + command.as_os_str().encode_wide().count() + 3 > 8191 {
        return Err(invalid());
    }
    Ok((command, line))
}

fn command(shell: &Shell) -> io::Result<Vec<u16>> {
    if shell.program.is_empty() || shell.program.contains('"') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid application name",
        ));
    }
    let path = std::path::Path::new(&shell.program);
    let line = if crate::cli::batch(path) {
        let (cmd, script) = batch_line(path, &shell.args)?;
        format!("\"{}\" {script}", cmd.display())
    } else {
        let mut line = format!("\"{}\"", shell.program);
        for value in &shell.args {
            line.push(' ');
            if !value.is_empty() && !value.contains([' ', '\t', '"']) {
                line.push_str(value)
            } else {
                line.push_str(&quoted(value))
            }
        }
        line
    };
    let text = wide(OsStr::new(&line))?;
    if text.len() > 32767 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Command line too long",
        ));
    }
    Ok(text)
}
fn environment(added: HashMap<String, String>, clear: bool) -> io::Result<Vec<u16>> {
    let mut values = std::collections::BTreeMap::new();
    for (key, value) in std::env::vars_os().filter(|_| !clear) {
        values.insert(key.to_string_lossy().to_uppercase(), (key, value));
    }
    for (key, value) in added {
        if key.is_empty() || key.contains('=') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid environment key",
            ));
        }
        values.insert(
            key.to_uppercase(),
            (OsString::from(key), OsString::from(value)),
        );
    }
    let mut block = Vec::new();
    for (mut key, value) in values.into_values() {
        key.push("=");
        key.push(value);
        block.extend(wide(&key)?);
    }
    block.push(0);
    Ok(block)
}
fn spawn(opts: Options, console: HPCON) -> io::Result<OwnedHandle> {
    let shell = match opts.shell {
        Some(s) => s,
        None => crate::cli::shell()?,
    };
    let mut line = command(&shell)?;
    let cwd = opts
        .working_directory
        .as_deref()
        .map(|p| wide(p.as_os_str()))
        .transpose()?;
    let mut env = environment(opts.env, opts.clear_env)?;
    let mut bytes = 0;
    // Attribute storage, command, directory and environment all outlive CreateProcessW.
    unsafe {
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes);
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let attrs = storage.as_mut_ptr().cast();
        if InitializeProcThreadAttributeList(attrs, 1, 0, &mut bytes) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        // ConPTY supplies all three handles, even if CanvasTTY itself has redirected stdout.
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.lpAttributeList = attrs;
        let mut proc = PROCESS_INFORMATION::default();
        let ok = UpdateProcThreadAttribute(
            attrs,
            0,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
            console as _,
            size_of::<HPCON>(),
            null_mut(),
            null(),
        ) != 0
            && CreateProcessW(
                null(),
                line.as_mut_ptr(),
                null(),
                null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                env.as_mut_ptr().cast(),
                cwd.as_ref().map_or(null(), |v| v.as_ptr()),
                &startup.StartupInfo,
                &mut proc,
            ) != 0;
        let error = io::Error::last_os_error();
        DeleteProcThreadAttributeList(attrs);
        if !ok {
            return Err(error);
        }
        CloseHandle(proc.hThread);
        Ok(OwnedHandle::from_raw_handle(proc.hProcess))
    }
}
#[derive(Clone)]
pub struct EventLoopSender {
    tx: mpsc::Sender<Msg>,
    cancel: Arc<OwnedHandle>,
    #[cfg(test)]
    child: Arc<OnceLock<OwnedHandle>>,
}
impl EventLoopSender {
    pub fn send(&self, msg: Msg) -> Result<(), mpsc::SendError<Msg>> {
        if matches!(msg, Msg::Shutdown) {
            // Wake the supervisor even when a client has stopped reading its input.
            // Let the supervisor close input after the child has had time to attach.
            if unsafe { SetEvent(self.cancel.as_raw_handle()) } != 0 {
                return Ok(());
            }
        }
        self.tx.send(msg)
    }
}

// Closing a single card never blocks the UI. On application exit the background
// supervisors still need a chance to finish, including cards just removed from the board.
static ACTIVE: Mutex<usize> = Mutex::new(0);
static FINISHED: std::sync::Condvar = std::sync::Condvar::new();
struct Supervisor;
impl Drop for Supervisor {
    fn drop(&mut self) {
        let mut count = ACTIVE.lock().unwrap();
        *count -= 1;
        if *count == 0 {
            FINISHED.notify_all()
        }
    }
}
pub fn finish_sessions() {
    let count = ACTIVE.lock().unwrap();
    if *count > 0 {
        let timeout = std::time::Duration::from_millis(u64::from(close_timeout()) + 3000);
        let (left, _) = FINISHED
            .wait_timeout_while(count, timeout, |n| *n > 0)
            .unwrap();
        if *left > 0 {
            eprintln!("A terminal was still closing at shutdown");
        }
    }
}

fn close_timeout() -> u32 {
    let mut timeout = 5000u32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETHUNGAPPTIMEOUT,
            0,
            (&mut timeout as *mut u32).cast(),
            0,
        );
    }
    timeout.max(5000).saturating_add(1000)
}

fn close_alias_dir(dir: tempfile::TempDir) {
    use std::fs;
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_DIR_NOT_EMPTY, ERROR_SHARING_VIOLATION,
    };
    // On Windows the last executable mapping can outlive the signalled process.
    // Retry only on the ConPTY worker, after retiring the session receipt.
    let path = dir.keep();
    let _ = fs::remove_file(path.join("session.json"));
    let mut result = fs::remove_dir_all(&path);
    for ms in [10, 30, 100, 250, 500, 1000] {
        let Err(ref error) = result else { return };
        if !matches!(
            error.raw_os_error().map(|n| n as u32),
            Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_DIR_NOT_EMPTY)
        ) {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(ms));
        result = fs::remove_dir_all(&path);
    }
    if let Err(error) = result
        && error.kind() != io::ErrorKind::NotFound
    {
        eprintln!("Could not remove the terminal launcher directory: {error}");
    }
}

pub fn start(
    mut opts: Options,
    size: WindowSize,
    term: Arc<FairMutex<Term<Listener>>>,
    listener: Listener,
    inherit_cursor: bool,
) -> io::Result<EventLoopSender> {
    let (input, mut writer) = io::pipe()?;
    let (mut reader, output) = io::pipe()?;
    let mut raw = 0;
    // The pseudoconsole duplicates its two endpoints. No inheritable handles are required.
    let cancel = unsafe {
        let h = CreateEventW(null(), 1, 0, null());
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        Arc::new(OwnedHandle::from_raw_handle(h))
    };
    let result = unsafe {
        CreatePseudoConsole(
            dimensions(size),
            input.as_raw_handle(),
            output.as_raw_handle(),
            if inherit_cursor {
                PSEUDOCONSOLE_INHERIT_CURSOR
            } else {
                0
            },
            &mut raw,
        )
    };
    if result < 0 {
        return Err(io::Error::from_raw_os_error(result & 0xffff));
    }
    let console = Arc::new(Mutex::new(Some(Console(raw))));
    drop((input, output));
    let (tx, rx) = mpsc::channel();
    let sender = EventLoopSender {
        tx: tx.clone(),
        cancel: cancel.clone(),
        #[cfg(test)]
        child: Default::default(),
    };
    let _ = listener.0.sender.set(sender.clone());
    let worker = listener.clone();
    let grid = term.clone();
    let (attached, ready) = mpsc::sync_channel(1);
    let drain = thread::Builder::new()
        .name("ConPTY output".into())
        .spawn(move || {
            let mut parser: Processor = Processor::new();
            let mut attached = Some(attached);
            let mut buf = [0u8; 16384];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut terminal = grid.lock();
                        let data = worker.0.output(&buf[..n]);
                        parser.advance(&mut *terminal, &data);
                        // Initial VT setup and DSR exchanges alone do not prove that
                        // the client has finished attaching. Wait for visible output.
                        if attached.is_some()
                            && terminal
                                .renderable_content()
                                .display_iter
                                .any(|c| c.c != ' ')
                            && let Some(first) = attached.take()
                        {
                            let _ = first.send(());
                        }
                        drop(terminal);
                        worker.send_event(Event::Wakeup);
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            parser.stop_sync(&mut *grid.lock());
        })?;
    // ConPTY may request the inherited cursor before CreateProcessW returns.
    // The parser answers DSR 6 through the same input channel as later requests.
    let weak = Arc::downgrade(&console);
    thread::Builder::new()
        .name("ConPTY input".into())
        .spawn(move || {
            while let Ok(msg) = rx.recv() {
                match msg {
                    Msg::Shutdown => break,
                    Msg::Input(data) => {
                        if writer.write_all(&data).is_err() {
                            break;
                        }
                    }
                    Msg::Resize(s) => {
                        if let Some(slot) = weak.upgrade()
                            && let Some(c) = &*slot.lock().unwrap()
                        {
                            // Resizing and closing the console are serialized by this lock.
                            unsafe {
                                ResizePseudoConsole(c.0, dimensions(s));
                            }
                        }
                    }
                }
            }
        })?;
    let alias_dir = opts.alias_dir.take();
    let process = spawn(opts, raw)?;
    let started = std::time::Instant::now();
    #[cfg(test)]
    sender.child.set(process.try_clone()?).unwrap();
    *ACTIVE.lock().unwrap() += 1;
    let supervisor = Supervisor;
    thread::Builder::new()
        .name("ConPTY exit".into())
        .spawn(move || {
            let _supervisor = supervisor;
            let handles = [process.as_raw_handle(), cancel.as_raw_handle()];
            let event = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
            if event == WAIT_OBJECT_0 + 1 {
                // Closing either endpoint while the client is still attaching can cause
                // STATUS_DLL_INIT_FAILED. Bound the grace period for silent clients.
                let remaining = std::time::Duration::from_secs(2).saturating_sub(started.elapsed());
                let _ = ready.recv_timeout(remaining);
            }
            let mut code = 0;
            if event == WAIT_OBJECT_0 && unsafe { GetExitCodeProcess(handles[0], &mut code) } != 0 {
                listener.send_event(Event::ChildExit(std::process::ExitStatus::from_raw(code)));
            }
            // Leave both pipe workers alive during ClosePseudoConsole. Closing input first
            // can race conhost's delivery of CTRL_CLOSE_EVENT to the attached process.
            drop(console.lock().unwrap().take());
            let _ = tx.send(Msg::Shutdown);
            // On Windows 11 24H2 ClosePseudoConsole returns before clients exit. A child
            // racing the close can miss CTRL_CLOSE_EVENT and keep the output pipe forever.
            // Only an explicitly cancelled, still-running direct child may be terminated.
            if event == WAIT_OBJECT_0 + 1
                && unsafe { WaitForSingleObject(handles[0], close_timeout()) } == WAIT_TIMEOUT
            {
                unsafe {
                    TerminateProcess(handles[0], ERROR_CANCELLED);
                }
            }
            let _ = drain.join();
            drop(process);
            if let Some(dir) = alias_dir {
                close_alias_dir(dir);
            }
            term.lock().exit();
        })?;
    Ok(sender)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn immediate_close_does_not_interrupt_console_attachment() {
        for delay in [0, 5, 20] {
            let size = WindowSize {
                num_cols: 80,
                num_lines: 20,
                cell_width: 8,
                cell_height: 16,
            };
            let session = Session::start(
                &Context::default(),
                Options {
                    shell: Some(Shell::new("cmd.exe".into(), vec!["/D".into(), "/Q".into()])),
                    ..Default::default()
                },
                size,
                50,
            )
            .unwrap();
            let handle = session.tx.child.get().unwrap().try_clone().unwrap();
            thread::sleep(std::time::Duration::from_millis(delay));
            drop(session);
            let mut code = 0;
            eprintln!("cmd pid {}", unsafe {
                GetProcessId(handle.as_raw_handle())
            });
            // Wait on this exact child even after the application releases its last session handle.
            unsafe {
                assert_eq!(
                    WaitForSingleObject(handle.as_raw_handle(), 12_000),
                    WAIT_OBJECT_0,
                    "shell still waiting after early close at {delay} ms"
                );
                assert_ne!(GetExitCodeProcess(handle.as_raw_handle(), &mut code), 0);
            }
            eprintln!("close at {delay} ms, cmd exit 0x{code:08x}");
            assert_ne!(code, 0xc0000142, "ConPTY closed before the shell attached");
        }
    }
    #[test]
    fn quoted_argv_and_non_ascii_env() {
        let raw = command(&Shell::new(
            r"C:\some folder\agent.exe".into(),
            vec!["".into(), "one two".into(), "a\"b".into(), r"A\".into()],
        ))
        .unwrap();
        let line = String::from_utf16(&raw[..raw.len() - 1]).unwrap();
        assert_eq!(line, r#""C:\some folder\agent.exe" "" "one two" "a\"b" A\"#);
        assert!(command(&Shell::new("x".into(), vec!["a\0b".into()])).is_err());
        let clean = environment([("RUNTIME".into(), "demo".into())].into(), true).unwrap();
        assert_eq!(String::from_utf16_lossy(&clean), "RUNTIME=demo\0\0");
        let env = environment([("QA_РУС".into(), "я".into())].into(), false).unwrap();
        assert!(String::from_utf16_lossy(&env).contains("QA_РУС=я\0"));
        assert!(env.ends_with(&[0, 0]));
    }
}
