#![cfg(all(feature = "e2e", feature = "matcher-dummy"))]

use std::path::PathBuf;
use std::time::Duration;

use termwright::prelude::*;

const STEP_TIMEOUT: Duration = Duration::from_secs(15);
const COMMANDS: [&str; 7] = [
    "stats",
    "query",
    "crawl_list",
    "crawl_details",
    "batch_processor",
    "crawl_list_status",
    "crawl_list_cancel",
];

/// Needs `--features e2e,matcher-dummy` and `--ignored`; drives ats-tui in a PTY under each matcher.
#[tokio::test]
#[ignore = "PTY end-to-end test; needs --features e2e and a real TTY-capable env"]
async fn e2e_matcher_switch() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    // "zz" fuzzy-matches no command, so nucleo lists none while dummy lists all.
    for (matcher, shows_all) in [("dummy", true), ("nucleo", false)] {
        let config = dir.join(format!("e2e-matcher-{matcher}.toml"));
        std::fs::write(&config, format!("[suggest]\nmatcher = \"{matcher}\"\n"))
            .expect("write matcher config");
        let term = Terminal::builder()
            .size(120, 30)
            .timeout(STEP_TIMEOUT)
            .spawn(
                env!("CARGO_BIN_EXE_ats-tui"),
                &["--config", config.to_str().expect("utf-8 config path")],
            )
            .await
            .expect("spawn ats-tui in PTY");

        term.expect("Prompt")
            .timeout(STEP_TIMEOUT)
            .await
            .expect("prompt pane drawn at startup");
        // Prompt is prefilled from the newest history entry; clear it before typing.
        term.send_raw(&[0x7f; 256])
            .await
            .expect("clear prefilled prompt");
        term.type_str("/zz").await.expect("type /zz");
        term.expect("/zz")
            .timeout(STEP_TIMEOUT)
            .await
            .expect("query echoed in prompt");

        let screen = term.screen().await.text();
        let shown = COMMANDS
            .iter()
            .filter(|name| screen.contains(*name))
            .count();

        term.send_key(Key::Alt('q')).await.expect("press Alt+q");
        let code = term.wait_exit().await.expect("ats-tui exits after Alt+q");
        assert_eq!(code, 0, "{matcher}: ats-tui exited with status {code}");
        if shows_all {
            assert_eq!(
                shown,
                COMMANDS.len(),
                "{matcher}: all commands listed for zz"
            );
        } else {
            assert_eq!(shown, 0, "{matcher}: no commands listed for zz");
        }
    }
}

#[tokio::test]
#[ignore = "PTY end-to-end test; needs --features e2e and a real TTY-capable env"]
async fn e2e_nucleo_fuzzy_filters_candidates() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let config = dir.join("e2e-matcher-nucleo-fuzzy.toml");
    std::fs::write(&config, "[suggest]\nmatcher = \"nucleo\"\n").expect("write matcher config");
    let term = Terminal::builder()
        .size(120, 30)
        .timeout(STEP_TIMEOUT)
        .spawn(
            env!("CARGO_BIN_EXE_ats-tui"),
            &["--config", config.to_str().expect("utf-8 config path")],
        )
        .await
        .expect("spawn ats-tui in PTY");

    term.expect("Prompt")
        .timeout(STEP_TIMEOUT)
        .await
        .expect("prompt pane drawn at startup");
    term.send_raw(&[0x7f; 256])
        .await
        .expect("clear prefilled prompt");
    // "qy" is a subsequence of "query" only; nucleo must drop the other commands.
    term.type_str("/qy").await.expect("type /qy");
    term.expect("/qy")
        .timeout(STEP_TIMEOUT)
        .await
        .expect("query echoed in prompt");

    let screen = term.screen().await.text();

    term.send_key(Key::Alt('q')).await.expect("press Alt+q");
    let code = term.wait_exit().await.expect("ats-tui exits after Alt+q");
    assert_eq!(code, 0, "nucleo: ats-tui exited with status {code}");
    assert!(screen.contains("query"), "nucleo: query listed for qy");
    assert!(
        !screen.contains("stats"),
        "nucleo: stats filtered out for qy"
    );
}
