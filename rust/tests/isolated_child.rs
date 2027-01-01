#[cfg(target_os = "macos")]
mod support;
#[cfg(target_os = "macos")]
#[test]
fn launch_helper_filters_environment_and_obeys_project_boundary() {
    use std::{fs, process::Command};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let project = root.join("project");
    fs::create_dir(&project).unwrap();
    let program = support::app();
    let policy = format!(
        "(version 1) (allow default) (deny file-write*) (allow file-write* (subpath \"{}\"))",
        project.display()
    );
    let result = Command::new(program)
        .env("CANVAS_FIXTURE_NOT_FOR_CHILD", "marker")
        .args([
            "--canvastty-isolated-child",
            "-p",
            &policy,
            "/bin/sh",
            "-c",
            r#"test -z "$CANVAS_FIXTURE_NOT_FOR_CHILD" && printf ok > child && ! touch ../sibling"#,
        ])
        .current_dir(&project)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(fs::read(project.join("child")).unwrap(), b"ok");
    assert!(!root.join("sibling").exists());
}
