use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use control_protocol::StatusDto;
use dioxus::prelude::*;
use e2e_scripted::{TourAction, TourStep};

use crate::app_state::AppState;

const STEP_TIMEOUT: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(100);
type TourResult<T = ()> = Result<T, &'static str>;

pub(super) fn use_tour(state: Arc<AppState>) {
    use_future(move || {
        let state = state.clone();
        async move {
            let Some(scenario) = crate::E2E_SCENARIO.get().and_then(Option::as_ref) else {
                return;
            };
            let Some(directory) = std::env::var_os("MEETINGRAM_E2E_TOUR_DIR") else {
                return;
            };
            run(state, &PathBuf::from(directory), &scenario.settings().tour).await;
        }
    });
}

async fn run(state: Arc<AppState>, directory: &Path, steps: &[TourStep]) {
    let mut first = None;
    let mut second = None;
    let mut marks = None;
    for (index, step) in steps.iter().enumerate() {
        let result = async {
            execute(&state, step.action, &mut first, &mut second, &mut marks).await?;
            let number = index + 1;
            let ready = directory.join(format!("step-{number}-{}.ready", step.name));
            let shot = directory.join(format!("step-{number}.shot"));
            tokio::fs::write(ready, b"")
                .await
                .map_err(|_| "ready_write_failed")?;
            wait(STEP_TIMEOUT, || async {
                tokio::fs::try_exists(&shot)
                    .await
                    .ok()
                    .filter(|exists| *exists)
            })
            .await?;
            Ok::<_, &'static str>(())
        }
        .await;
        tracing::info!(
            step = step.name.as_str(),
            result = result.err().unwrap_or("ok"),
            "scripted tour"
        );
        if result.is_err() {
            return;
        }
    }
}

async fn wait<T, F: Future<Output = Option<T>>>(
    timeout: Duration,
    mut poll: impl FnMut() -> F,
) -> TourResult<T> {
    tokio::time::timeout(timeout, async {
        loop {
            if let Some(value) = poll().await {
                return value;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    })
    .await
    .map_err(|_| "timed_out")
}

async fn wait_status(
    state: &AppState,
    timeout: Duration,
    condition: impl Fn(&StatusDto) -> bool,
) -> TourResult<StatusDto> {
    wait(timeout, || async {
        let status = crate::control_server::status_dto(state).await;
        condition(&status).then_some(status)
    })
    .await
}

/// The synthetic issue the scripted model has a conflict cloud for.
const CLOUD_ISSUE: &str = "復旧試験の合成入力で残った区間をどう見分けるか";
const CLOUD_READY: &str = r#"
    const img = document.getElementById("meetingram-conflict-cloud");
    return !!img && img.complete && img.naturalWidth > 0
        && visible('table[aria-label="前提と打ち手"] tr[data-origin]').length > 0;
"#;

/// Finds the candidate button of `CLOUD_ISSUE`; with `click`, presses it.
fn cloud_candidate_script(click: bool) -> String {
    format!(
        r#"
        const button = visible('button[data-conflict-issue]')
            .find(button => button.textContent.includes({issue}));
        if (!button) return false;
        button.scrollIntoView({{block: 'center'}});
        if ({click} && button.dataset.selected !== 'true') button.click();
        return true;
        "#,
        issue = serde_json::json!(CLOUD_ISSUE),
    )
}

/// How many guessed boxes and premises (each has a 「推測」 tag; ADR 0006 §6 r9) the
/// drawn conflict cloud shows. The fixed legend reads 「推測（…」, so the closing
/// `</text>` right after the tag text keeps it out of the count.
async fn cloud_marks() -> Option<usize> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let source = dom::<String>(
        r#"return document.getElementById("meetingram-conflict-cloud")?.getAttribute("src") ?? "";"#,
    )
    .await?;
    let svg = STANDARD
        .decode(source.strip_prefix("data:image/svg+xml;base64,")?)
        .ok()?;
    Some(
        String::from_utf8_lossy(&svg)
            .matches(">推測</text>")
            .count(),
    )
}

async fn scroll_to(selector: &str, block: &str) -> TourResult {
    let body = format!(
        "const element = visible({})[0]; if (!element) return false; element.scrollIntoView({{block: {}}}); return true;",
        serde_json::json!(selector),
        serde_json::json!(block),
    );
    wait(STEP_TIMEOUT, || async {
        dom::<bool>(&body).await.filter(|done| *done)
    })
    .await?;
    Ok(())
}

/// Presses "SVG を保存" and waits for the file to equal what is on screen.
async fn save_figure(image: &str, file: &str) -> TourResult {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let path = std::path::PathBuf::from(
        std::env::var_os("MEETINGRAM_E2E_TOUR_DIR").ok_or("tour_directory_missing")?,
    )
    .join(file);
    let script = format!(
        r#"return document.getElementById({})?.getAttribute("src") ?? "";"#,
        serde_json::json!(image)
    );
    let preview = dom::<String>(&script)
        .await
        .and_then(|url| {
            STANDARD
                .decode(url.strip_prefix("data:image/svg+xml;base64,")?)
                .ok()
        })
        .ok_or("diagram_preview_missing")?;
    click("button", "SVG を保存").await?;
    wait(STEP_TIMEOUT, || async {
        std::fs::read(&path).ok().filter(|saved| *saved == preview)
    })
    .await?;
    Ok(())
}

const HISTORY: &str = r#"button[title="過去のセッション"]"#;
const SETTINGS: &str = r#"button[title="設定"]"#;
const TABS: &str = r#"button[role="tab"]"#;
const OUTLINE: &str = r#"section[aria-label="アウトライン"]"#;
const NODES: &str = r#"section[aria-label="アウトライン"] button[aria-pressed]"#;
const EVIDENCE: &str = r#"section[aria-label="アウトライン"] > section[aria-label="根拠"]"#;
const REVIEW: &str = r#"section[aria-label="確認"]"#;

// DOM events use the same Dioxus callbacks as a click or a selection by hand.
async fn dom<T: serde::de::DeserializeOwned>(body: &str) -> Option<T> {
    let script = format!(
        r#"
        const visible = (selector) => Array.from(document.querySelectorAll(selector))
            .filter(element => element.getClientRects().length > 0);
        {body}
        "#
    );
    document::eval(&script).join().await.ok()
}

async fn click(selector: &str, label: &str) -> TourResult {
    let selector = serde_json::json!(selector);
    let label = serde_json::json!(label);
    let body = format!(
        r#"
        const button = visible({selector}).find(element => !element.disabled
            && (!{label} || element.textContent.trim() === {label}));
        if (!button) return false;
        button.scrollIntoView({{block: 'center'}});
        button.click();
        return true;
        "#
    );
    wait(STEP_TIMEOUT, || async {
        dom::<bool>(&body).await.filter(|done| *done)
    })
    .await?;
    Ok(())
}

async fn reveal(selector: &str) -> TourResult {
    let selector = serde_json::json!(selector);
    let body = format!("const element = visible({selector})[0]; if (!element) return false; element.scrollIntoView({{block: 'nearest'}}); return true;");
    wait(STEP_TIMEOUT, || async {
        dom::<bool>(&body).await.filter(|done| *done)
    })
    .await?;
    Ok(())
}

async fn select_session(selector: &str, id: &str) -> TourResult {
    let selector = serde_json::json!(selector);
    let id = serde_json::json!(id);
    let body = format!(
        r#"
        const select = visible({selector})[0];
        if (!select || !Array.from(select.options).some(option => option.value === {id})) return false;
        select.value = {id};
        select.dispatchEvent(new Event('change', {{bubbles: true}}));
        return true;
        "#
    );
    wait(STEP_TIMEOUT, || async {
        dom::<bool>(&body).await.filter(|done| *done)
    })
    .await?;
    Ok(())
}

const HISTORY_SELECTOR: &str = "#history-outline-session";
const OPERATIONS_SELECTOR: &str = "#history-graph-session";

async fn history_outline(id: &str) -> TourResult {
    click(HISTORY, "").await?;
    click(TABS, "アウトライン").await?;
    select_session(HISTORY_SELECTOR, id).await?;
    reveal(OUTLINE).await
}

async fn review(state: &AppState, label: &str) -> TourResult {
    let buttons = format!("{REVIEW} button");
    let count_expression = format!("return visible({}).length;", serde_json::json!(buttons));
    let count = wait(STEP_TIMEOUT, || async {
        dom::<usize>(&count_expression)
            .await
            .filter(|count| *count > 2)
    })
    .await?;
    let rev = crate::control_server::status_dto(state)
        .await
        .graph
        .ok_or("graph_missing")?
        .rev;
    let approved_node = if label == "承認" {
        let body = format!(
            r#"
            const outline = visible({nodes});
            for (const row of visible({candidates})) {{
                const button = Array.from(row.querySelectorAll('button'))
                    .find(button => !button.disabled && button.textContent.trim() === '承認');
                const id = row.dataset.nodeId;
                const node = outline.find(node => node.dataset.nodeId === id);
                if (!button || !node || Number(getComputedStyle(node).opacity) >= 1) continue;
                button.scrollIntoView({{block: 'center'}});
                button.click();
                return id;
            }}
            return null;
            "#,
            nodes = serde_json::json!(NODES),
            candidates = serde_json::json!(format!("{REVIEW} > div[data-node-id]")),
        );
        Some(wait(STEP_TIMEOUT, || async { dom::<String>(&body).await }).await?)
    } else {
        click(&buttons, label).await?;
        None
    };
    wait_status(state, STEP_TIMEOUT, |status| {
        status.graph.as_ref().is_some_and(|graph| graph.rev > rev)
    })
    .await?;
    wait(STEP_TIMEOUT, || async {
        dom::<usize>(&count_expression)
            .await
            .filter(|new_count| *new_count > 0 && *new_count < count)
    })
    .await?;
    if let Some(id) = approved_node {
        let body = format!(
            r#"
            const node = visible({}).find(node => node.dataset.nodeId === {});
            if (!node || Number(getComputedStyle(node).opacity) !== 1) return false;
            node.scrollIntoView({{block: 'center'}});
            return true;
            "#,
            serde_json::json!(NODES),
            serde_json::json!(id),
        );
        wait(STEP_TIMEOUT, || async {
            dom::<bool>(&body).await.filter(|ready| *ready)
        })
        .await
        .map_err(|_| "approved_node_still_dimmed")?;
        Ok(())
    } else {
        reveal(&format!("{REVIEW} > h3")).await
    }
}

async fn execute(
    state: &AppState,
    action: TourAction,
    first: &mut Option<String>,
    second: &mut Option<String>,
    marks: &mut Option<usize>,
) -> TourResult {
    match action {
        TourAction::LiveOutline => {
            let status = wait_status(state, STEP_TIMEOUT, |status| {
                status.recording
                    && status.elapsed_ms >= 13_000
                    && status.graph.as_ref().is_some_and(|graph| graph.rev > 0)
            })
            .await?;
            *first = status.last_session_id;
            click(TABS, "アウトライン").await?;
            reveal(NODES).await?;
        }
        TourAction::DiscussionMap => {
            // Confirm the image, even if the click's IPC acknowledgement
            // races with a rerender that replaces the button's contents.
            const READY: &str = r#"
                const img = document.getElementById("meetingram-discussion-map");
                if (img?.complete && img.naturalWidth > 0) return 2;
                const button = document.getElementById("meetingram-draw-discussion-map");
                if (!button) return 0;
                if (!button.disabled && !button.dataset.e2eRequested) {
                    button.dataset.e2eRequested = "true";
                    button.scrollIntoView({block: "center"});
                    button.click();
                }
                return 1;
            "#;
            let mut last = 0;
            let wait_result = tokio::time::timeout(STEP_TIMEOUT, async {
                loop {
                    last = dom::<u8>(READY).await.unwrap_or(3);
                    if last == 2 {
                        break;
                    }
                    tokio::time::sleep(POLL_INTERVAL).await;
                }
            })
            .await;
            if wait_result.is_err() {
                return Err(match last {
                    0 => "diagram_draw_button_unavailable",
                    1 => "diagram_image_not_loaded",
                    _ => "diagram_dom_query_failed",
                });
            }
            // The zoom select must show the initial 100% (M1): a select whose
            // option is not marked selected would still read "全体表示".
            let zoom = dom::<String>(
                r##"
                const select = visible("#meetingram-discussion-map-zoom")[0];
                const option = select?.selectedOptions?.[0];
                return select ? `${select.value}|${option?.textContent ?? ""}` : "";
                "##,
            )
            .await;
            if zoom.as_deref() != Some("100|100%") {
                return Err("diagram_zoom_not_100");
            }
            reveal("#meetingram-discussion-map")
                .await
                .map_err(|_| "diagram_reveal_failed")?;
        }
        TourAction::DiscussionMapPerformance => {
            #[derive(serde::Deserialize)]
            struct Timing {
                fast_30: u32,
                fast_100: u32,
                longest_task: u32,
                long_run_width: u32,
                long_run_warning: bool,
            }
            let data = tokio::time::timeout(
                STEP_TIMEOUT,
                dom::<Timing>(include_str!("discussion_diagram_e2e.js")),
            )
            .await
            .map_err(|_| "diagram_timing_timeout")?
            .ok_or("diagram_timing_failed")?;
            tracing::info!(
                fast_30 = data.fast_30,
                fast_100 = data.fast_100,
                longest_task_ms = data.longest_task,
                cloud_long_run_width = data.long_run_width,
                cloud_long_run_warning = data.long_run_warning,
                "scripted discussion map timing"
            );
            // svg-diagram breaks the long run: it renders at 940 (0 is a failed
            // render, ADR 0006 §6 r8). The warning is only logged: a URL of Latin
            // letters did not raise one in headless Chromium.
            if data.long_run_width != 940 {
                return Err("diagram_long_run_failed");
            }
            if data.fast_30 < 9 || data.fast_100 < 9 || data.longest_task > 500 {
                return Err("diagram_timing_limit");
            }
        }
        TourAction::StopRecordingFromUi => {
            let ready = std::path::PathBuf::from(
                std::env::var_os("MEETINGRAM_E2E_TOUR_DIR").ok_or("tour_directory_missing")?,
            )
            .join("stop-from-ui.ready");
            wait(Duration::from_secs(115), || async {
                tokio::fs::try_exists(&ready)
                    .await
                    .ok()
                    .filter(|exists| *exists)
            })
            .await?;
            click("button", "← 戻る").await?;
            wait(STEP_TIMEOUT, || async {
                dom::<bool>("return !!document.querySelector('button.stop:not([disabled])');")
                    .await
                    .filter(|ready| *ready)
            })
            .await
            .map_err(|_| "stop_control_missing")?;
            let latency = dom::<u64>(r#"
                const stop = document.querySelector('button.stop');
                if (!stop || stop.disabled) return null;
                const start = performance.now();
                stop.click();
                while (performance.now() - start <= 500) {
                    if (stop.disabled || !stop.isConnected) return Math.ceil(performance.now() - start);
                    await new Promise(resolve => setTimeout(resolve, 4));
                }
                return null;
            "#).await.ok_or("stop_control_not_accepted")?;
            tracing::info!(latency_ms = latency, "scripted stop control accepted");
            // The next step switches between the two completed sessions.
            click(HISTORY, "").await?;
        }
        TourAction::SaveDiscussionMap => {
            save_figure("meetingram-discussion-map", "discussion-map.svg").await?;
        }
        TourAction::ConflictCloudCandidates => {
            click("#meetingram-kind-cloud", "").await?;
            // The question this scenario's scripted model answers for.
            wait(STEP_TIMEOUT, || async {
                dom::<bool>(&cloud_candidate_script(false))
                    .await
                    .filter(|found| *found)
            })
            .await
            .map_err(|_| "conflict_candidate_missing")?;
        }
        TourAction::ConflictCloud => {
            wait(STEP_TIMEOUT, || async {
                dom::<bool>(&cloud_candidate_script(true))
                    .await
                    .filter(|found| *found)
            })
            .await
            .map_err(|_| "conflict_candidate_missing")?;
            click("#meetingram-create-conflict-cloud", "対立解消図を作る").await?;
            wait(STEP_TIMEOUT, || async {
                dom::<bool>(CLOUD_READY).await.filter(|ready| *ready)
            })
            .await
            .map_err(|_| "conflict_cloud_not_drawn")?;
            let count = cloud_marks()
                .await
                .ok_or("conflict_cloud_preview_missing")?;
            tracing::info!(marks = count, "scripted conflict cloud drawn");
            if count == 0 {
                return Err("conflict_cloud_without_marks");
            }
            *marks = Some(count);
            scroll_to("#meetingram-conflict-cloud", "start").await?;
        }
        TourAction::ConflictCloudTable => {
            // Guesses first: the table opens with the premises to check.
            let counts = dom::<(usize, usize)>(
                r#"
                const check = visible('table[aria-label="前提と打ち手"] tbody[data-group="check"] tr[data-origin="inferred"]').length;
                const all = visible('table[aria-label="前提と打ち手"] tr[data-origin]').length;
                return [check, all];
                "#,
            )
            .await
            .ok_or("conflict_table_query_failed")?;
            tracing::info!(
                to_check = counts.0,
                rows = counts.1,
                "scripted conflict cloud table"
            );
            if counts.0 == 0 || counts.1 < counts.0 {
                return Err("conflict_table_without_guesses");
            }
            scroll_to(r#"table[aria-label="前提と打ち手"]"#, "start").await?;
        }
        TourAction::SaveConflictCloud => {
            save_figure("meetingram-conflict-cloud", "conflict-cloud.svg").await?;
        }
        TourAction::GroundConflictCloud => {
            let before = marks.ok_or("conflict_cloud_marks_unknown")?;
            let checks = r#"tbody[data-group="check"] tr[data-origin="inferred"]"#;
            let check_count = format!(
                "return visible({}).length;",
                serde_json::json!(format!(r#"table[aria-label="前提と打ち手"] {checks}"#))
            );
            let guesses = dom::<usize>(&check_count)
                .await
                .ok_or("conflict_table_query_failed")?;
            click(
                r#"table[aria-label="前提と打ち手"] tbody[data-group="check"] button[data-element^="premise-"]"#,
                "",
            )
            .await?;
            // A related utterance, else the other utterances of the input.
            wait(STEP_TIMEOUT, || async {
                dom::<bool>(
                    r#"
                    const root = visible('section[aria-label="要素の根拠"]')[0];
                    if (!root) return false;
                    const buttons = Array.from(root.querySelectorAll('button'));
                    const ground = buttons.find(button => !button.disabled
                        && button.textContent.trim() === 'この発言で述べられている');
                    if (ground) {
                        ground.scrollIntoView({block: 'center'});
                        ground.click();
                        return true;
                    }
                    const others = buttons.find(button =>
                        button.textContent.trim() === '入力のほかの発言から選ぶ');
                    if (others && !others.dataset.e2eOpened) {
                        others.dataset.e2eOpened = 'true';
                        others.click();
                    }
                    return false;
                    "#,
                )
                .await
                .filter(|done| *done)
            })
            .await
            .map_err(|_| "conflict_ground_button_missing")?;
            // The element is now stated by a person: its mark is gone from the
            // figure and its row left the guesses.
            wait(STEP_TIMEOUT, || async {
                let now = cloud_marks().await?;
                let left = dom::<usize>(&check_count).await?;
                let grounded = dom::<usize>(
                    r#"return visible('table[aria-label="前提と打ち手"] tr[data-origin="grounded"]').length;"#,
                )
                .await?;
                (now + 1 == before && left + 1 == guesses && grounded == 1).then_some(())
            })
            .await
            .map_err(|_| "conflict_ground_not_applied")?;
            scroll_to(r#"table[aria-label="前提と打ち手"]"#, "start").await?;
        }
        TourAction::UngroundConflictCloud => {
            let before = marks.ok_or("conflict_cloud_marks_unknown")?;
            click(
                r#"section[aria-label="要素の根拠"] button"#,
                "付けた根拠を外す",
            )
            .await?;
            wait(STEP_TIMEOUT, || async {
                let now = cloud_marks().await?;
                let grounded = dom::<usize>(
                    r#"return visible('table[aria-label="前提と打ち手"] tr[data-origin="grounded"]').length;"#,
                )
                .await?;
                (now == before && grounded == 0).then_some(())
            })
            .await
            .map_err(|_| "conflict_unground_not_applied")?;
            scroll_to(r#"table[aria-label="前提と打ち手"]"#, "start").await?;
        }
        TourAction::LiveEvidence => {
            wait_status(state, Duration::from_secs(80), |status| {
                status.recording && status.elapsed_ms >= 60_000
            })
            .await?;
            click(NODES, "").await?;
            reveal(EVIDENCE).await?;
        }
        TourAction::Consolidated => {
            wait_status(state, Duration::from_secs(100), |status| {
                !status.recording
                    && status
                        .graph
                        .as_ref()
                        .is_some_and(|graph| graph.consolidated && !graph.running)
            })
            .await?;
        }
        TourAction::HistoryEvidence => {
            history_outline(first.as_deref().ok_or("first_session_missing")?).await?;
            click(
                r#"section[aria-label="アウトライン"] button[data-node-kind="issue"]"#,
                "",
            )
            .await?;
            reveal(EVIDENCE).await?;
        }
        TourAction::Approve => review(state, "承認").await?,
        TourAction::Reject => review(state, "却下").await?,
        TourAction::GraphSettings => {
            click("button", "← 戻る").await?;
            click(SETTINGS, "").await?;
            let body = r#"
                const section = visible('#graph-settings')[0];
                if (!section) return false;
                section.scrollIntoView({block: 'center'});
                const bounds = section.getBoundingClientRect();
                return bounds.top >= 0 && bounds.bottom <= window.innerHeight;
            "#;
            wait(STEP_TIMEOUT, || async {
                dom::<bool>(body).await.filter(|ready| *ready)
            })
            .await
            .map_err(|_| "graph_settings_outside_viewport")?;
        }
        TourAction::RebuildStarted => {
            click("button", "← 戻る").await?;
            click(HISTORY, "").await?;
            click(TABS, "グラフの操作").await?;
            select_session(
                OPERATIONS_SELECTOR,
                first.as_deref().ok_or("first_session_missing")?,
            )
            .await?;
            click("button", "グラフを作り直す").await?;
            let previous = crate::control_server::status_dto(state)
                .await
                .graph
                .ok_or("graph_missing")?
                .rev;
            click("button", "作り直す").await?;
            wait_status(state, STEP_TIMEOUT, |status| {
                status
                    .graph
                    .as_ref()
                    .is_some_and(|graph| graph.rev < previous && !graph.consolidated)
            })
            .await?;
        }
        TourAction::RebuildComplete => {
            wait_status(state, Duration::from_secs(90), |status| {
                status
                    .graph
                    .as_ref()
                    .is_some_and(|graph| graph.rev > 0 && graph.consolidated && !graph.running)
            })
            .await?;
            click(TABS, "アウトライン").await?;
            select_session(
                HISTORY_SELECTOR,
                first.as_deref().ok_or("first_session_missing")?,
            )
            .await?;
            reveal(NODES).await?;
        }
        TourAction::FirstSession => {
            let first = first.as_deref().ok_or("first_session_missing")?;
            let status = wait_status(state, Duration::from_secs(90), |status| {
                !status.recording
                    && status
                        .last_session_id
                        .as_deref()
                        .is_some_and(|id| id != first)
                    && status
                        .graph
                        .as_ref()
                        .is_some_and(|graph| graph.consolidated && !graph.running)
            })
            .await?;
            *second = status.last_session_id;
            // Reopen the outline so its session picker reloads the completed recordings.
            click(TABS, "グラフの操作").await?;
            reveal(OPERATIONS_SELECTOR).await?;
            click(TABS, "アウトライン").await?;
            select_session(HISTORY_SELECTOR, first).await?;
            reveal(NODES).await?;
            click(NODES, "").await?;
            reveal(EVIDENCE).await?;
        }
        TourAction::SecondSession => {
            select_session(
                HISTORY_SELECTOR,
                second.as_deref().ok_or("second_session_missing")?,
            )
            .await?;
            let body = format!(
                "return visible({}).length > 0 && visible({}).length === 0;",
                serde_json::json!(NODES),
                serde_json::json!(EVIDENCE)
            );
            wait(STEP_TIMEOUT, || async {
                dom::<bool>(&body).await.filter(|ready| *ready)
            })
            .await
            .map_err(|_| "previous_evidence_visible")?;
            click(NODES, "").await?;
            reveal(EVIDENCE).await?;
        }
    }
    Ok(())
}
