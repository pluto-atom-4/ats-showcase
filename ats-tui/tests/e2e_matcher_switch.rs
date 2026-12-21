#![cfg(feature = "e2e")]

#[cfg(any(feature = "matcher-dummy", feature = "matcher-nucleo"))]
use std::path::PathBuf;
#[cfg(any(feature = "matcher-dummy", feature = "matcher-nucleo"))]
use std::time::Duration;

#[cfg(any(feature = "matcher-dummy", feature = "matcher-nucleo"))]
use termwright::prelude::*;

#[cfg(any(feature = "matcher-dummy", feature = "matcher-nucleo"))]
const STEP_TIMEOUT: Duration = Duration::from_secs(15);

#[cfg(any(feature = "matcher-dummy", feature = "matcher-nucleo"))]
fn listed(screen: &str, name: &str) -> bool {
    screen
        .lines()
        .any(|line| line.split_whitespace().any(|word| word == name))
}

#[cfg(any(feature = "matcher-dummy", feature = "matcher-nucleo"))]
async fn spawn_and_type(matcher: &str, query: &str) -> Terminal {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let config = dir.join(format!("e2e-matcher-{matcher}-{query}.toml"));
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
    let typed = format!("/{query}");
    term.type_str(&typed).await.expect("type query");
    term.expect(typed.as_str())
        .timeout(STEP_TIMEOUT)
        .await
        .expect("query echoed in prompt");
    term
}

/// Needs `--features e2e,matcher-dummy` and `--ignored`; drives ats-tui in a PTY under each matcher.
#[cfg(feature = "matcher-dummy")]
#[tokio::test]
#[ignore = "PTY end-to-end test; needs --features e2e and a real TTY-capable env"]
async fn e2e_matcher_switch() {
    const COMMANDS: [&str; 7] = [
        "stats",
        "query",
        "crawl_list",
        "crawl_details",
        "batch_processor",
        "crawl_list_status",
        "crawl_list_cancel",
    ];
    // "zz" fuzzy-matches no command, so nucleo lists none while dummy lists all.
    for (matcher, shows_all) in [("dummy", true), ("nucleo", false)] {
        let term = spawn_and_type(matcher, "zz").await;
        let screen = term.screen().await.text();
        let shown = COMMANDS.iter().filter(|name| listed(&screen, name)).count();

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

#[cfg(feature = "matcher-nucleo")]
#[tokio::test]
#[ignore = "PTY end-to-end test; needs --features e2e and a real TTY-capable env"]
async fn e2e_nucleo_fuzzy_filters_candidates() {
    // "qy" is a subsequence of "query" only; nucleo must drop the other commands.
    let term = spawn_and_type("nucleo", "qy").await;
    let screen = term.screen().await.text();

    term.send_key(Key::Alt('q')).await.expect("press Alt+q");
    let code = term.wait_exit().await.expect("ats-tui exits after Alt+q");
    assert_eq!(code, 0, "nucleo: ats-tui exited with status {code}");
    assert!(listed(&screen, "query"), "nucleo: query listed for qy");
    assert!(
        !listed(&screen, "stats"),
        "nucleo: stats filtered out for qy"
    );
}

#[cfg(feature = "matcher-nucleo")]
#[tokio::test]
#[ignore = "PTY end-to-end test; needs --features e2e and a real TTY-capable env"]
async fn e2e_unknown_matcher_falls_back_to_default() {
    let term = spawn_and_type("bogus", "qy").await;
    let screen = term.screen().await.text();

    term.send_key(Key::Alt('q')).await.expect("press Alt+q");
    let code = term.wait_exit().await.expect("ats-tui exits after Alt+q");
    assert_eq!(code, 0, "bogus: ats-tui exited with status {code}");
    assert!(
        screen.contains("unknown matcher `bogus`, using nucleo"),
        "bogus: fallback warning shown in response pane"
    );
    assert!(listed(&screen, "query"), "bogus: query listed for qy");
    assert!(
        !listed(&screen, "stats"),
        "bogus: stats filtered out for qy"
    );
}
