#![cfg(feature = "e2e")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use termwright::prelude::*;

const MARKER: &str = "POC-STUB-BOEING-OK";
const STEP_TIMEOUT: Duration = Duration::from_secs(15);

// Answers each request with a canned envelope; exits on stdin EOF. No python, uv or network.
const STUB_SCRIPT: &str = r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"id":'*) ;;
    *) continue ;;
  esac
  id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{},"serverInfo":{"name":"poc-stub","version":"0"}}}\n' "$id" ;;
    *)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"{\\"schema_version\\":1,\\"ok\\":true,\\"result\\":{\\"summary\\":\\"POC-STUB-BOEING-OK\\"}}"}],"isError":false}}\n' "$id" ;;
  esac
done
"#;

// Removes the stub on drop so a panic in an earlier step still cleans up.
struct StubFile(PathBuf);

impl Drop for StubFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_stub() -> StubFile {
    // Whitespace would be split by build_command in main.rs, breaking the spawn.
    let dir = option_env!("CARGO_TARGET_TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let path = dir.join(format!(
        "ats-tui-poc-stub-{}-{nanos}.sh",
        std::process::id()
    ));
    assert!(
        !path.to_string_lossy().chars().any(char::is_whitespace),
        "stub path {} has whitespace; ATS_MCP_CMD is split on whitespace",
        path.display()
    );
    std::fs::write(&path, STUB_SCRIPT).expect("write MCP stub");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("chmod MCP stub");
    StubFile(path)
}

/// Needs `--features e2e` and `--ignored`; drives a real ats-tui in a PTY.
#[tokio::test]
#[ignore = "PTY end-to-end test; needs --features e2e and a real TTY-capable env"]
async fn e2e_boeing_inspection() {
    let stub = write_stub();
    let term = Terminal::builder()
        .size(120, 30)
        .env("ATS_MCP_CMD", stub.0.to_str().expect("utf-8 stub path"))
        .timeout(STEP_TIMEOUT)
        .spawn(env!("CARGO_BIN_EXE_ats-tui"), &[])
        .await
        .expect("spawn ats-tui in PTY");

    term.expect("Prompt")
        .timeout(STEP_TIMEOUT)
        .await
        .expect("prompt pane drawn at startup");
    // "/cr" also matches crawl_details, so Tab completion is only proven with a unique prefix.
    term.type_str("/crawl_l").await.expect("type /crawl_l");
    term.send_key(Key::Tab).await.expect("press Tab");
    term.expect("/crawl_list")
        .timeout(STEP_TIMEOUT)
        .await
        .expect("Tab completes /crawl_l to /crawl_list in the prompt");
    term.type_str(" --company Boeing")
        .await
        .expect("type flags");
    term.enter().await.expect("press Enter");
    term.expect("> /crawl_list --company Boeing")
        .timeout(STEP_TIMEOUT)
        .await
        .expect("submitted command echoed");
    term.expect(MARKER)
        .timeout(STEP_TIMEOUT)
        .await
        .expect("stub answer shown in response pane");
    term.expect_gone("[waiting...]")
        .timeout(STEP_TIMEOUT)
        .await
        .expect("waiting marker replaced by answer");

    let out_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/e2e");
    std::fs::create_dir_all(&out_dir).expect("create target/e2e");
    term.screenshot()
        .await
        .save(out_dir.join("boeing_inspection.png"))
        .expect("save screenshot PNG");

    term.send_key(Key::Alt('q')).await.expect("press Alt+q");
    let code = term.wait_exit().await.expect("ats-tui exits after Alt+q");
    assert_eq!(code, 0, "ats-tui exited with status {code}");
}
