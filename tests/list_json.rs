//! JSON stdout must remain parseable, including when installation is declined.
use std::process::Command;

fn isolated_bin(name: &str) -> Command {
    let dir = std::env::temp_dir().join(format!("sync-json-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sync-ai-clis"));
    cmd.env("HOME", &dir)
        .env("USERPROFILE", &dir)
        .env("APPDATA", &dir)
        .env("LOCALAPPDATA", &dir)
        .env("XDG_CONFIG_HOME", &dir)
        .env("XDG_DATA_HOME", &dir)
        .env("PATH", &dir);
    cmd
}

#[test]
fn list_and_status_honor_json_and_filters() {
    for subcommand in ["list", "status"] {
        let out = isolated_bin(subcommand)
            .args([subcommand, "--json", "--only", "gemini"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{:?}", out);
        let rows: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(rows.as_array().unwrap().len(), 1);
        assert_eq!(rows[0]["id"], "gemini");
        assert_eq!(rows[0]["installed"], false);
        assert!(rows[0]["version"].is_null());
    }
}

#[test]
fn declining_install_keeps_json_stdout_clean() {
    // output() closes stdin: EOF declines the prompt without any mutation.
    let out = isolated_bin("prompt")
        .args(["--json", "--only", "claude"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out);
    let rows: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows[0]["result"], "skip");
    assert!(String::from_utf8_lossy(&out.stderr).contains("Install it?"));
}
