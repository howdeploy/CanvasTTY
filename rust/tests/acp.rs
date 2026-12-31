#[path = "support/provider.rs"]
mod provider;
mod support;
use serde_json::json;
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};
#[test]
fn two_profiles_complete_prompt_in_real_subprocesses() {
    let temp = tempfile::tempdir().unwrap();
    let exe = provider::fixture(temp.path());
    for (kind, queued) in [(4, false), (6, false), (4, true), (6, true)] {
        let config = json!({"kind":kind,"path":exe,"profile":"normal","resume":null,"model":"","effort":"","initial":queued.then_some("local-probe")});
        let mut child = Command::new(support::app())
            .args(["--canvastty-acp", &config.to_string()])
            .current_dir(temp.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut data = String::new();
            for b in std::io::BufReader::new(stdout).bytes().flatten() {
                data.push(b as char);
                if data.ends_with(" > ") {
                    tx.send(std::mem::take(&mut data)).unwrap();
                }
            }
        });
        assert!(
            rx.recv_timeout(Duration::from_secs(10))
                .unwrap()
                .contains("Session:")
        );
        if !queued {
            writeln!(input, "local-probe").unwrap();
        }
        assert!(
            rx.recv_timeout(Duration::from_secs(10))
                .unwrap()
                .contains("local-response")
        );
        writeln!(input, "/exit").unwrap();
        assert!(child.wait().unwrap().success());
        reader.join().unwrap();
    }
}
