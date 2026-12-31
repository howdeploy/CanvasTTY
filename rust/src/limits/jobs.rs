//! Disposable CLI readers grouped by the operation that owns and cancels them.
use super::PROTOCOL;
use std::{
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default)]
pub(crate) struct Pool {
    cancelled: AtomicBool,
    running: Mutex<Vec<Arc<Mutex<Child>>>>,
}
pub(crate) struct Reader<'a> {
    pool: &'a Pool,
    process: Arc<Mutex<Child>>,
    #[cfg(windows)]
    _job: std::os::windows::io::OwnedHandle,
}

fn stop_child(child: &mut Child) {
    if matches!(child.try_wait(), Ok(None)) {
        #[cfg(unix)]
        {
            // The child was started in its own group. Its PID cannot be reused until reaped.
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
        }
        let _ = child.kill();
    }
}

impl Pool {
    pub fn stopped(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
    pub fn stop(&self) {
        self.cancelled.store(true, Ordering::Release);
        for p in self.running.lock().unwrap().iter() {
            stop_child(&mut p.lock().unwrap())
        }
    }
    pub fn start(&self, cmd: &mut Command) -> Result<Reader<'_>, &'static str> {
        if self.stopped() {
            return Err(PROTOCOL);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut child = cmd.spawn().map_err(|_| "limitCliNotFound")?;
        #[cfg(windows)]
        let job = match job(&child) {
            Some(job) => job,
            None => {
                stop_child(&mut child);
                let _ = child.wait();
                return Err(PROTOCOL);
            }
        };
        let mut running = self.running.lock().unwrap();
        if self.stopped() {
            stop_child(&mut child);
            let _ = child.wait();
            return Err(PROTOCOL);
        }
        let process = Arc::new(Mutex::new(child));
        running.push(process.clone());
        Ok(Reader {
            pool: self,
            process,
            #[cfg(windows)]
            _job: job,
        })
    }
}
impl Reader<'_> {
    pub(crate) fn stderr(&self) -> Option<std::process::ChildStderr> {
        self.process.lock().unwrap().stderr.take()
    }
    pub(crate) fn finished(&self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.process.lock().unwrap().try_wait()
    }
    pub fn pipes(&mut self) -> (ChildStdin, ChildStdout) {
        let mut p = self.process.lock().unwrap();
        (p.stdin.take().unwrap(), p.stdout.take().unwrap())
    }
}
impl Drop for Reader<'_> {
    fn drop(&mut self) {
        self.pool
            .running
            .lock()
            .unwrap()
            .retain(|p| !Arc::ptr_eq(p, &self.process));
        let mut child = self.process.lock().unwrap();
        stop_child(&mut child);
        let _ = child.wait();
    }
}

#[cfg(windows)]
fn job(child: &Child) -> Option<std::os::windows::io::OwnedHandle> {
    use std::{
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        ptr::null,
    };
    use windows_sys::Win32::System::JobObjects::*;
    let mut options = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    options.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // Keep the new handle until the reader closes, including npm scripts that launch grandchildren.
    unsafe {
        let raw = CreateJobObjectW(null(), null());
        if raw.is_null() {
            return None;
        }
        let handle = OwnedHandle::from_raw_handle(raw);
        if SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            (&raw const options).cast(),
            std::mem::size_of_val(&options) as u32,
        ) == 0
            || AssignProcessToJobObject(raw, child.as_raw_handle()) == 0
        {
            return None;
        }
        Some(handle)
    }
}
