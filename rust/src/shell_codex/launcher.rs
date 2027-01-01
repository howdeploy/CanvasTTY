//! Keep the interactive shell waiting while the GUI-subsystem host runs Codex.
use std::{env, io, process};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetConsoleCtrlHandler(
        handler: Option<unsafe extern "system" fn(u32) -> i32>,
        add: i32,
    ) -> i32;
}

fn main() -> io::Result<()> {
    let host = env::current_exe()?.with_extension("host.exe");
    let mut child = process::Command::new(host)
        .args(env::args_os().skip(1))
        .spawn()?;
    // The child receives Ctrl+C directly. Change our handler only after inheritance.
    unsafe { SetConsoleCtrlHandler(None, 1) };
    process::exit(child.wait()?.code().unwrap_or(1))
}
