//! The conflict-cloud screen (ADR 0006 sections 3, 6 and 8): candidates, the figure,
//! the table under it, and grounding a guess in an utterance.
//!
//! What decides what appears lives in `discussion_diagram::panel` (unit-tested on
//! Linux). This file reads the saved analyses through `GraphConsumer` and draws.
//! Nothing here logs: the consumer logs the kind of each operation.

use std::{sync::Arc, time::Duration};

use dioxus::prelude::*;
use discussion_diagram::panel::{self, ElementView, Origin};
use discussion_graph::store::StoredAnalysis;
use discussion_graph::{
    conflict_subject, CloudDiagram, ConflictCandidate, ElementKey, Graph, Utterance,
};
use recorder_domain::SessionId;

use crate::app_state::AppState;
use crate::graph_consumer::analysis::{AnalysisError, EditOp};
use crate::graph_consumer::GraphConsumer;

use super::discussion_diagram_view::{draw_figure, pick_save_path, Figure};

/// How often the saved analyses and the gate are checked again.
const POLL: Duration = Duration::from_millis(250);

#[derive(Clone)]
struct Loaded {
    graph: Graph,
    candidates: Vec<ConflictCandidate>,
    analyses: Vec<StoredAnalysis>,
}

/// An analysis on the screen: what is needed to edit it (`created_at` and
/// `revision` are the pair the core checks) and its body.
#[derive(Clone)]
struct Opened {
    subject: String,
    created_at: String,
    revision: u64,
    based_on_rev: u64,
    body: CloudDiagram,
}

#[derive(Clone)]
enum Drawing {
    Pending,
    Drawn(Figure),
    Failed(&'static str),
}

/// The question and the two answers chosen as D and D2.
#[derive(Clone, PartialEq)]
struct Selection {
    issue: String,
    positions: [String; 2],
}

impl Selection {
    fn subject(&self) -> Option<String> {
        (self.positions[0] != self.positions[1])
            .then(|| conflict_subject(&self.issue, &self.positions[0], &self.positions[1]))
    }
}

/// What is picked in the table, to show its utterances.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Key(ElementKey),
    D,
    D2,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    Recreate,
    Delete,
}

#[derive(Clone)]
enum Action {
    Choose(Selection),
    Open(String),
    Create,
    Ask(Option<Ask>),
    Delete,
    Ground(ElementKey, String),
    Unground(ElementKey),
    Redraw,
}

fn origin_label(origin: Origin) -> &'static str {
    match origin {
        Origin::Inferred => "推測",
        Origin::Stated => "述べられた",
        Origin::GroundedByPerson => "根拠を付けた",
    }
}

fn origin_attr(origin: Origin) -> &'static str {
    match origin {
        Origin::Inferred => "inferred",
        Origin::Stated => "stated",
        Origin::GroundedByPerson => "grounded",
    }
}

fn pick_label(pick: Pick) -> String {
    match pick {
        Pick::D => "D".into(),
        Pick::D2 => "D′".into(),
        Pick::Key(ElementKey::A) => "A".into(),
        Pick::Key(ElementKey::B) => "B".into(),
        Pick::Key(ElementKey::C) => "C".into(),
        Pick::Key(ElementKey::Assumption(index)) => format!("前提 {}", index + 1),
        Pick::Key(ElementKey::Injection(index)) => format!("前提 {} の打ち手", index + 1),
        Pick::Key(_) => String::new(),
    }
}

fn pick_view(body: &CloudDiagram, pick: Pick) -> Option<ElementView<'_>> {
    match pick {
        Pick::Key(key) => panel::element(body, key),
        Pick::D => Some(panel::boxes(body)[3].1.clone()),
        Pick::D2 => Some(panel::boxes(body)[4].1.clone()),
    }
}

async fn load_all(consumer: &Arc<GraphConsumer>, sid: SessionId) -> Result<Loaded, AnalysisError> {
    let (graph, candidates) = consumer.conflict_candidates(sid).await?;
    let analyses = consumer.list_analyses(sid).await?;
    Ok(Loaded {
        graph,
        candidates,
        analyses,
    })
}

/// Draw `body` and keep only the newest request's answer.
fn start_draw(body: CloudDiagram, mut figure: Signal<Drawing>, mut draw_id: Signal<u64>) {
    let id = *draw_id.peek() + 1;
    draw_id.set(id);
    figure.set(Drawing::Pending);
    spawn(async move {
        let result = async {
            let request =
                discussion_diagram::project_cloud(&body).map_err(|_| "図に変換できませんでした")?;
            // The shared wording says "議論を図解できませんでした" (the map's).
            draw_figure(request).await.map_err(|error| {
                if error == "議論を図解できませんでした" {
                    "描画に失敗しました"
                } else {
                    error
                }
            })
        }
        .await;
        if *draw_id.peek() == id {
            figure.set(match result {
                Ok(drawn) => Drawing::Drawn(drawn),
                Err(error) => Drawing::Failed(error),
            });
        }
    });
}

/// Show a saved analysis. The figure is drawn from its body; the table does not wait
/// for it.
fn show(
    row: &StoredAnalysis,
    mut opened: Signal<Option<Opened>>,
    figure: Signal<Drawing>,
    draw_id: Signal<u64>,
    mut message: Signal<Option<&'static str>>,
) {
    match serde_json::from_str::<CloudDiagram>(&row.body_json) {
        Ok(body) => {
            opened.set(Some(Opened {
                subject: row.subject.clone(),
                created_at: row.created_at.clone(),
                revision: row.revision,
                based_on_rev: row.based_on_rev,
                body: body.clone(),
            }));
            start_draw(body, figure, draw_id);
        }
        Err(_) => {
            opened.set(None);
            message.set(Some("分析を読み込めませんでした"));
        }
    }
}

fn node_text<'a>(graph: &'a Graph, nid: &str) -> &'a str {
    graph
        .nodes
        .get(nid)
        .map_or("（消えた項目）", |node| node.text.as_str())
}

fn utterance_rows(graph: &Graph, uids: &[&str]) -> Element {
    rsx! {
        for uid in uids.iter().copied() {
            div { key: "{uid}", "data-uid": "{uid}",
                if let Some(utterance) = graph.utterances.get(uid) {
                    {utterance_text(utterance)}
                } else {
                    p { class: "hint", "この発言を読み込めません" }
                }
            }
        }
    }
}

fn utterance_text(utterance: &Utterance) -> Element {
    rsx! {
        p { class: "hint",
            "{utterance.speaker_label}"
            if let Some(ms) = utterance.start_ms.or(utterance.end_ms) {
                " · {super::format_elapsed(ms)}"
            }
        }
        p { "{utterance.text}" }
    }
}

#[component]
pub(super) fn ConflictCloud(session_id: SessionId) -> Element {
    let state = use_context::<Arc<AppState>>();
    let consumer = state.graph_consumer.clone();

    let mut loaded = use_signal(|| None::<Loaded>);
    let mut load_error = use_signal(|| None::<&'static str>);
    let mut selection = use_signal(|| None::<Selection>);
    let mut opened = use_signal(|| None::<Opened>);
    let figure = use_signal(|| Drawing::Pending);
    let draw_id = use_signal(|| 0_u64);
    let mut picked = use_signal(|| None::<Pick>);
    let mut show_others = use_signal(|| false);
    let mut message = use_signal(|| None::<&'static str>);
    let mut ask = use_signal(|| None::<Ask>);
    let mut creating = use_signal(|| false);
    let mut working = use_signal(|| false);
    let mut saving = use_signal(|| false);
    let mut zoom = use_signal(|| 100_u32);
    // From the poll: the analysis running anywhere in the app, the gate and the
    // backend's reason, and the graph's revision.
    let mut running = use_signal(|| false);
    let mut gate = use_signal(|| None::<AnalysisError>);
    let mut unready = use_signal(|| None::<AnalysisError>);
    let mut recheck = use_signal(|| false);
    let mut current_rev = use_signal(|| consumer.status(session_id).rev);

    use_future({
        let consumer = consumer.clone();
        move || {
            let consumer = consumer.clone();
            async move {
                let mut loaded_key = None::<(u64, u64)>;
                // The backend is checked on opening, after a failed creation and when the
                // gate changes (a settings change), never on a timer: a CLI provider
                // starts a process for each check.
                let mut checked = false;
                let mut gate_was_open = false;
                loop {
                    let status = consumer.status(session_id);
                    if *current_rev.peek() != status.rev {
                        current_rev.set(status.rev);
                    }
                    let now_running = consumer.analysis_running();
                    if *running.peek() != now_running {
                        running.set(now_running);
                    }
                    let now_gate = consumer.analysis_gate(session_id).err();
                    if *gate.peek() != now_gate {
                        gate.set(now_gate);
                    }
                    let key = (status.rev, status.graph_generation);
                    if loaded_key.is_some_and(|old| old.1 != key.1) {
                        // A rebuild renumbers the nodes: nothing chosen before it
                        // means the same thing.
                        loaded_key = None;
                        selection.set(None);
                        opened.set(None);
                        picked.set(None);
                        ask.set(None);
                    }
                    if loaded_key != Some(key) && !status.rebuilding {
                        match load_all(&consumer, session_id).await {
                            Ok(data) => {
                                loaded.set(Some(data));
                                load_error.set(None);
                                loaded_key = Some(key);
                            }
                            Err(error) => {
                                load_error.set(Some(error.message()));
                                tokio::time::sleep(Duration::from_secs(2)).await;
                            }
                        }
                    }
                    let gate_open = now_gate.is_none();
                    let reopened = gate_open && !gate_was_open;
                    gate_was_open = gate_open;
                    if gate_open && (!checked || reopened || *recheck.peek()) {
                        checked = true;
                        recheck.set(false);
                        let ready = consumer.analysis_ready(session_id).await.err();
                        if *unready.peek() != ready {
                            unready.set(ready);
                        }
                    }
                    tokio::time::sleep(POLL).await;
                }
            }
        }
    });

    let act = {
        let consumer = consumer.clone();
        move |action: Action| match action {
            Action::Choose(chosen) => {
                ask.set(None);
                picked.set(None);
                show_others.set(false);
                message.set(None);
                let existing = chosen.subject().and_then(|subject| {
                    loaded
                        .peek()
                        .as_ref()?
                        .analyses
                        .iter()
                        .find(|row| row.subject == subject)
                        .cloned()
                });
                selection.set(Some(chosen));
                match existing {
                    Some(row) => show(&row, opened, figure, draw_id, message),
                    None => opened.set(None),
                }
            }
            Action::Open(subject) => {
                ask.set(None);
                picked.set(None);
                show_others.set(false);
                message.set(None);
                let row = loaded.peek().as_ref().and_then(|data| {
                    data.analyses
                        .iter()
                        .find(|row| row.subject == subject)
                        .cloned()
                });
                if let (Some(row), Some((issue, positions))) = (row, panel::split_subject(&subject))
                {
                    selection.set(Some(Selection {
                        issue: issue.to_owned(),
                        positions: positions.map(str::to_owned),
                    }));
                    show(&row, opened, figure, draw_id, message);
                }
            }
            Action::Ask(question) => ask.set(question),
            Action::Create => {
                if *creating.peek() || consumer.analysis_running() {
                    return;
                }
                let Some(chosen) = selection.peek().clone() else {
                    return;
                };
                creating.set(true);
                ask.set(None);
                message.set(None);
                let task = {
                    let consumer = consumer.clone();
                    let issue = chosen.issue.clone();
                    let positions = chosen.positions.clone();
                    // Not tied to this screen: leaving it must not drop the analysis.
                    tokio::spawn(async move {
                        consumer
                            .create_conflict_cloud(session_id, issue, positions)
                            .await
                    })
                };
                let consumer = consumer.clone();
                spawn(async move {
                    match task.await {
                        Ok(Ok(saved)) => {
                            picked.set(None);
                            show(&saved, opened, figure, draw_id, message);
                            if let Ok(list) = consumer.list_analyses(session_id).await {
                                loaded.with_mut(|data| {
                                    if let Some(data) = data {
                                        data.analyses = list;
                                    }
                                });
                            }
                        }
                        Ok(Err(error)) => {
                            message.set(Some(error.message()));
                            if matches!(error, AnalysisError::Disabled(_)) {
                                recheck.set(true);
                            }
                        }
                        Err(_) => message.set(Some("対立解消図を作成できませんでした")),
                    }
                    creating.set(false);
                });
            }
            Action::Delete => {
                let Some(current) = opened.peek().clone() else {
                    return;
                };
                if *working.peek() {
                    return;
                }
                working.set(true);
                ask.set(None);
                message.set(None);
                let task = {
                    let consumer = consumer.clone();
                    let subject = current.subject.clone();
                    tokio::spawn(async move { consumer.delete_analysis(session_id, subject).await })
                };
                let consumer = consumer.clone();
                spawn(async move {
                    match task.await {
                        Ok(Ok(_)) => {
                            opened.set(None);
                            picked.set(None);
                            message.set(Some("図を削除しました"));
                            if let Ok(list) = consumer.list_analyses(session_id).await {
                                loaded.with_mut(|data| {
                                    if let Some(data) = data {
                                        data.analyses = list;
                                    }
                                });
                            }
                        }
                        Ok(Err(error)) => message.set(Some(error.message())),
                        Err(_) => message.set(Some("図を削除できませんでした")),
                    }
                    working.set(false);
                });
            }
            Action::Ground(key, uid) => edit(
                &consumer,
                session_id,
                (key, EditOp::Ground(uid)),
                (opened, loaded, figure, draw_id, message, working),
            ),
            Action::Unground(key) => edit(
                &consumer,
                session_id,
                (key, EditOp::Unground),
                (opened, loaded, figure, draw_id, message, working),
            ),
            Action::Redraw => {
                if let Some(current) = opened.peek().as_ref() {
                    start_draw(current.body.clone(), figure, draw_id);
                }
            }
        }
    };

    let data = loaded.read();
    let Some(data) = data.as_ref() else {
        return rsx! {
            section { aria_label: "対立解消図", style: "width: 100%; min-width: 0;",
                if let Some(error) = load_error() {
                    p { class: "hint", role: "status", "{error}" }
                } else {
                    p { class: "hint", "議論グラフを読み込んでいます" }
                }
            }
        };
    };

    let chosen = selection();
    let chosen_subject = chosen.as_ref().and_then(Selection::subject);
    let existing = chosen_subject
        .as_ref()
        .is_some_and(|subject| data.analyses.iter().any(|row| &row.subject == subject));
    // The question or an answer of the figure is gone: it cannot be made again.
    let subject_gone = chosen_subject
        .as_ref()
        .is_some_and(|subject| !panel::subject_alive(&data.graph, subject));
    let busy_elsewhere = running();
    let blocked = gate()
        .or(unready())
        .filter(|error| *error != AnalysisError::Busy)
        .map(AnalysisError::message)
        .or(subject_gone.then_some("題材がなくなったため作り直せません。削除してください"));
    let button = panel::create_button(
        chosen_subject.is_some(),
        existing,
        creating() || busy_elsewhere,
        blocked,
    );
    let candidate = chosen.as_ref().and_then(|chosen| {
        data.candidates
            .iter()
            .find(|item| item.issue == chosen.issue)
    });
    let graph = &data.graph;
    let node_text = |nid: &str| node_text(graph, nid);
    let issue_of =
        |subject: &str| panel::split_subject(subject).map_or("", |(issue, _)| node_text(issue));

    let view = opened.read();
    let drawing = figure.read();
    let body_view = view.as_ref().map(|current| {
        panel::opened_view(
            current.based_on_rev,
            current_rev(),
            panel::subject_alive(&data.graph, &current.subject),
            match *drawing {
                Drawing::Pending => panel::FigureState::Pending,
                Drawing::Drawn(_) => panel::FigureState::Drawn,
                Drawing::Failed(_) => panel::FigureState::Failed,
            },
        )
    });
    let zoom_percent = zoom();
    let message_text = message();

    rsx! {
        section { aria_label: "対立解消図", style: "width: 100%; min-width: 0;",
            p { class: "hint",
                "案が対立している問いから、共通の目的・要望・前提を図にします。作るときだけ、この問いと案・賛否・決定の内容、会議のほかの議題名（最大 5 件）、それらの根拠の発言（話者名を含む）を、議論グラフと同じ要約先に送ります。"
            }
            if let Some(error) = load_error() {
                p { class: "hint", role: "status", "{error}" }
            }
            h3 { "案が対立している問い" }
            if data.candidates.is_empty() {
                p { class: "hint", "案が対立している問いはまだありません" }
            }
            for item in data.candidates.iter() {
                {
                    let made = data.analyses.iter().any(|row| {
                        panel::split_subject(&row.subject).is_some_and(|(issue, _)| issue == item.issue)
                    });
                    let current = chosen.as_ref().is_some_and(|chosen| chosen.issue == item.issue);
                    let pick = Selection { issue: item.issue.clone(), positions: item.default_pair.clone() };
                    let mut choose = act.clone();
                    let state = if item.decided { "決定済み" } else { "検討中" };
                    rsx! {
                        div { key: "{item.issue}",
                            button {
                                "data-conflict-issue": "{item.issue}",
                                "data-selected": current,
                                style: if current { "font-weight: 700;" } else { "" },
                                onclick: move |_| choose(Action::Choose(pick.clone())),
                                "{node_text(&item.issue)}"
                                " · 案 {item.positions.len()} 件 · {state}"
                                if made { " · 作成済み" }
                            }
                        }
                    }
                }
            }
            if let (Some(chosen), Some(candidate)) = (chosen.as_ref(), candidate) {
                div { aria_label: "対立する 2 つの案",
                    for slot in 0..2 {
                        {
                            let mut choose = act.clone();
                            let current = chosen.clone();
                            let label = if slot == 0 { "案 1" } else { "案 2" };
                            rsx! {
                                label { key: "{slot}",
                                    "{label} "
                                    select {
                                        "data-conflict-slot": "{slot}",
                                        disabled: candidate.positions.len() <= 2,
                                        onchange: move |event| {
                                            let mut next = current.clone();
                                            next.positions[slot] = event.value();
                                            choose(Action::Choose(next));
                                        },
                                        for nid in candidate.positions.iter() {
                                            option { key: "{nid}", value: "{nid}", selected: *nid == chosen.positions[slot], "{node_text(nid)}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            div {
                {
                    let mut create = act.clone();
                    let mut ask_first = act.clone();
                    let confirm = button.confirm;
                    rsx! {
                        button {
                            id: "meetingram-create-conflict-cloud",
                            class: "primary",
                            disabled: !button.enabled,
                            onclick: move |_| {
                                if confirm {
                                    ask_first(Action::Ask(Some(Ask::Recreate)));
                                } else {
                                    create(Action::Create);
                                }
                            },
                            "{button.label}"
                        }
                    }
                }
                if let Some(reason) = button.reason {
                    p { class: "hint", role: "status", "{reason}" }
                }
            }
            if ask() == Some(Ask::Recreate) {
                {
                    let mut create = act.clone();
                    let mut cancel = act.clone();
                    rsx! {
                        div { role: "alert",
                            p { "図を作り直すと、いまの図を置き換えます。人が付けた根拠は消えます。" }
                            button { disabled: !button.enabled, onclick: move |_| create(Action::Create), "置き換えて作り直す" }
                            button { onclick: move |_| cancel(Action::Ask(None)), "やめる" }
                        }
                    }
                }
            }
            if let Some(text) = message_text {
                p { role: "status", "{text}" }
            }
            if !data.analyses.is_empty() {
                h3 { "作った図" }
                for row in data.analyses.iter() {
                    {
                        let mut open = act.clone();
                        let subject = row.subject.clone();
                        let alive = panel::subject_alive(&data.graph, &row.subject);
                        let current = chosen_subject.as_ref() == Some(&row.subject);
                        let stale = panel::is_stale(row.based_on_rev, current_rev());
                        rsx! {
                            div { key: "{row.subject}",
                                button {
                                    "data-analysis": "{row.subject}",
                                    "data-selected": current,
                                    style: if current { "font-weight: 700;" } else { "" },
                                    onclick: move |_| open(Action::Open(subject.clone())),
                                    "{issue_of(&row.subject)}"
                                    if !alive { " · 題材がなくなりました" }
                                    if stale { " · グラフが進んでいます" }
                                }
                            }
                        }
                    }
                }
            }
            if let (Some(current), Some(plan)) = (view.as_ref(), body_view) {
                {
                    let body = &current.body;
                    let rows = panel::premise_rows(body);
                    let (guesses, grounded) = panel::guess_counts(body);
                    let pick = picked();
                    let picked_view = pick.and_then(|pick| pick_view(body, pick).map(|element| (pick, element)));
                    rsx! {
                        div { aria_label: "図",
                            if plan.stale {
                                p { role: "status", "グラフが進んでいます（作り直す）" }
                            }
                            if plan.subject_gone {
                                p { role: "status", "題材がなくなりました。図はそのまま見られます。不要なら削除してください" }
                            }
                            if plan.figure_pending {
                                p { class: "hint", "図を描いています" }
                            }
                            // A figure that could not be drawn leaves everything below it.
                            if let (true, Drawing::Failed(error)) = (plan.figure_failed, &*drawing) {
                                {
                                    let mut redraw = act.clone();
                                    rsx! {
                                        p { role: "status", "図を描けませんでした（{error}）。下の前提の一覧は使えます" }
                                        button { onclick: move |_| redraw(Action::Redraw), "図を描き直す" }
                                    }
                                }
                            }
                            if let (true, Drawing::Drawn(drawn)) = (plan.show_figure, &*drawing) {
                                    if drawn.warning {
                                        p { class: "hint", "図の一部が読みづらい場合があります" }
                                    }
                                    label {
                                        "表示倍率"
                                        select {
                                            id: "meetingram-conflict-cloud-zoom",
                                            onchange: move |event| {
                                                if let Ok(value) = event.value().parse::<u32>() {
                                                    zoom.set(value);
                                                }
                                            },
                                            option { value: "0", selected: zoom_percent == 0, "全体表示" }
                                            for percent in [50, 75, 100, 125, 150, 200] {
                                                option { key: "{percent}", value: "{percent}", selected: zoom_percent == percent, "{percent}%" }
                                            }
                                        }
                                    }
                                    button { disabled: saving(), onclick: move |_| {
                                        if *saving.peek() { return; }
                                        let drawn = match &*figure.peek() {
                                            Drawing::Drawn(drawn) => drawn.svg.clone(),
                                            _ => return,
                                        };
                                        saving.set(true);
                                        spawn(async move {
                                            if let Some(path) = pick_save_path(session_id, "conflict-cloud").await {
                                                let result = tokio::task::spawn_blocking(move || std::fs::write(path, drawn)).await;
                                                message.set(Some(if matches!(result, Ok(Ok(()))) { "SVG を保存しました" } else { "SVG を保存できませんでした" }));
                                            }
                                            saving.set(false);
                                        });
                                    }, "SVG を保存" }
                                    div { style: "overflow: auto; width: 100%; max-height: 65vh;",
                                        img {
                                            id: "meetingram-conflict-cloud",
                                            alt: "会議の対立解消図",
                                            src: "{drawn.url}",
                                            style: if zoom_percent == 0 { "width: 100%;".to_owned() } else { format!("width: {}px; max-width: none;", drawn.width * zoom_percent / 100) },
                                        }
                                    }
                            }
                            p { class: "hint", "推測: 会議では述べられていない。LLM が補った（図では灰色で、「推測」の札が付きます。箱は枠が破線になります）" }
                            p { class: "hint", "推測 {guesses} 件 · 人が根拠を付けた {grounded} 件" }
                            {
                                let mut ask_delete = act.clone();
                                let mut delete = act.clone();
                                let mut cancel = act.clone();
                                rsx! {
                                    if ask() == Some(Ask::Delete) {
                                        div { role: "alert",
                                            p { "この図を削除します。人が付けた根拠も消えます。" }
                                            button { disabled: working(), onclick: move |_| delete(Action::Delete), "削除する" }
                                            button { onclick: move |_| cancel(Action::Ask(None)), "やめる" }
                                        }
                                    } else {
                                        button { disabled: working(), onclick: move |_| ask_delete(Action::Ask(Some(Ask::Delete))), "この図を削除" }
                                    }
                                }
                            }
                            if plan.show_table {
                            h3 { "目的と要望" }
                            ul { aria_label: "目的と要望", style: "list-style: none; padding: 0;",
                                for (letter, element) in panel::boxes(body) {
                                    {
                                        let target = match letter {
                                            "A" => Pick::Key(ElementKey::A),
                                            "B" => Pick::Key(ElementKey::B),
                                            "C" => Pick::Key(ElementKey::C),
                                            "D" => Pick::D,
                                            _ => Pick::D2,
                                        };
                                        rsx! {
                                            li { key: "{letter}",
                                                button {
                                                    "data-element": "{letter}",
                                                    "data-origin": origin_attr(element.origin),
                                                    onclick: move |_| { picked.set(Some(target)); show_others.set(false); },
                                                    "{letter}: {element.text} · {origin_label(element.origin)}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            h3 { "前提と打ち手" }
                            table { aria_label: "前提と打ち手", style: "width: 100%; border-collapse: collapse; text-align: start;",
                                thead {
                                    tr {
                                        th { "矢印" }
                                        th { "前提" }
                                        th { "推測か" }
                                        th { "打ち手" }
                                    }
                                }
                                for (group, title) in [(true, "会議で確かめる候補"), (false, "会議で述べられた前提")] {
                                    tbody { key: "{title}", "data-group": if group { "check" } else { "stated" },
                                        if rows.iter().any(|row| row.to_check() == group) {
                                            tr { th { colspan: "4", style: "text-align: start;", "{title}" } }
                                        }
                                        for row in rows.iter().filter(|row| row.to_check() == group) {
                                            {
                                                let premise_key = row.premise.key;
                                                let injection = row.injection.clone();
                                                rsx! {
                                                    tr { key: "{row.number}", "data-origin": origin_attr(row.premise.origin),
                                                        td { "{row.arrow}" }
                                                        td {
                                                            button {
                                                                "data-element": "premise-{row.number}",
                                                                onclick: move |_| {
                                                                    if let Some(key) = premise_key { picked.set(Some(Pick::Key(key))); show_others.set(false); }
                                                                },
                                                                "{row.number}. {row.premise.text}"
                                                            }
                                                        }
                                                        td { style: "white-space: nowrap;", "{origin_label(row.premise.origin)}" }
                                                        td {
                                                            if let Some(injection) = injection {
                                                                {
                                                                    let injection_key = injection.key;
                                                                    rsx! {
                                                                        button {
                                                                            "data-element": "injection-{row.number}",
                                                                            "data-origin": origin_attr(injection.origin),
                                                                            onclick: move |_| {
                                                                                if let Some(key) = injection_key { picked.set(Some(Pick::Key(key))); show_others.set(false); }
                                                                            },
                                                                            "{injection.text}"
                                                                        }
                                                                        span { style: "white-space: nowrap;", " · {origin_label(injection.origin)}" }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            }
                            if let (true, Some((pick, element))) = (plan.show_operations, picked_view) {
                                section { aria_label: "要素の根拠",
                                    h3 { "{pick_label(pick)}: {element.text}" }
                                    match element.origin {
                                        Origin::Inferred => rsx! {
                                            p { class: "hint", "推測: 会議では述べられていない。LLM が補った" }
                                            h4 { "関係しそうな発言" }
                                            if element.related.is_empty() {
                                                p { class: "hint", "関係しそうな発言は見つかりませんでした" }
                                            }
                                            {grounding_rows(&data.graph, element.related, pick, &act, working())}
                                            {
                                                let others = panel::other_utterances(body, &element);
                                                rsx! {
                                                    button { onclick: move |_| show_others.set(!show_others()), "入力のほかの発言から選ぶ" }
                                                    if show_others() {
                                                        if others.is_empty() {
                                                            p { class: "hint", "ほかの発言はありません" }
                                                        }
                                                        {grounding_rows(&data.graph, others.as_slice(), pick, &act, working())}
                                                    }
                                                }
                                            }
                                        },
                                        Origin::Stated => rsx! {
                                            p { class: "hint", "会議で述べられた発言が根拠です" }
                                            {evidence_rows(&data.graph, element.grounds)}
                                        },
                                        Origin::GroundedByPerson => {
                                            let mut unground = act.clone();
                                            let key = match pick {
                                                Pick::Key(key) => Some(key),
                                                _ => None,
                                            };
                                            rsx! {
                                                p { class: "hint", "人が根拠の発言を付けました" }
                                                {evidence_rows(&data.graph, element.grounds)}
                                                if let Some(key) = key {
                                                    button { disabled: working(), onclick: move |_| unground(Action::Unground(key)), "付けた根拠を外す" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn evidence_rows(graph: &Graph, uids: &[String]) -> Element {
    let uids: Vec<&str> = uids.iter().map(String::as_str).collect();
    rsx! { {utterance_rows(graph, &uids)} }
}

/// Utterances a guess can be grounded in, each with the button that grounds it.
fn grounding_rows(
    graph: &Graph,
    uids: &[impl AsRef<str>],
    pick: Pick,
    act: &(impl FnMut(Action) + Clone + 'static),
    working: bool,
) -> Element {
    let Pick::Key(key) = pick else {
        return rsx! {};
    };
    rsx! {
        for uid in uids.iter().map(AsRef::as_ref) {
            {
                let mut ground = act.clone();
                let target = uid.to_owned();
                rsx! {
                    div { key: "{uid}", "data-uid": "{uid}",
                        if let Some(utterance) = graph.utterances.get(uid) {
                            {utterance_text(utterance)}
                        } else {
                            p { class: "hint", "この発言を読み込めません" }
                        }
                        button { disabled: working, onclick: move |_| ground(Action::Ground(key, target.clone())), "この発言で述べられている" }
                    }
                }
            }
        }
    }
}

type EditSignals = (
    Signal<Option<Opened>>,
    Signal<Option<Loaded>>,
    Signal<Drawing>,
    Signal<u64>,
    Signal<Option<&'static str>>,
    Signal<bool>,
);

/// Ground or unground one element, then read the row again and draw it. A refused
/// edit (the row changed, or is gone) shows the core's fixed sentence and reads the
/// row again too, so the screen never keeps a body the database no longer has.
fn edit(
    consumer: &Arc<GraphConsumer>,
    session_id: SessionId,
    (key, op): (ElementKey, EditOp),
    (mut opened, mut loaded, figure, draw_id, mut message, mut working): EditSignals,
) {
    let Some(current) = opened.peek().clone() else {
        return;
    };
    if *working.peek() {
        return;
    }
    working.set(true);
    message.set(None);
    let task = {
        let consumer = consumer.clone();
        let current = current.clone();
        tokio::spawn(async move {
            consumer
                .edit_analysis(
                    session_id,
                    current.subject,
                    current.created_at,
                    current.revision,
                    key,
                    op,
                )
                .await
        })
    };
    let consumer = consumer.clone();
    spawn(async move {
        let result = task.await;
        let refused = match &result {
            Ok(Ok(_)) => None,
            Ok(Err(error)) => Some(error.message()),
            Err(_) => Some("操作できませんでした"),
        };
        message.set(refused);
        // Read back what is stored, whatever the outcome.
        let row = consumer
            .load_analysis(session_id, current.subject.clone())
            .await;
        match row {
            Ok(Some(row)) => show(&row, opened, figure, draw_id, message),
            Ok(None) => opened.set(None),
            Err(error) => message.set(Some(error.message())),
        }
        if let Ok(list) = consumer.list_analyses(session_id).await {
            loaded.with_mut(|data| {
                if let Some(data) = data {
                    data.analyses = list;
                }
            });
        }
        working.set(false);
    });
}
