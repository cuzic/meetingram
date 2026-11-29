use super::*;
use stt_api::SttSessionConfig;

fn design() -> Scenario {
    Scenario::load(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("scenarios/design")
            .as_path(),
    )
    .unwrap()
}

#[test]
fn environment_controls_scenario_activation() {
    const PROBE: &str = "MEETINGRAM_TEST_SCENARIO_ACTIVATION";
    const VARIABLE: &str = "MEETINGRAM_E2E_SCENARIO";
    if let Some(expected) = std::env::var_os(PROBE) {
        let scenario = Scenario::from_environment().unwrap();
        assert_eq!(
            scenario.as_ref().map(Scenario::name),
            (expected == "present").then_some("design")
        );
        return;
    }

    // Isolate the environment from other tests running in parallel.
    for expected in ["absent", "present"] {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", "tests::environment_controls_scenario_activation"])
            .env(PROBE, expected)
            .env_remove(VARIABLE);
        if expected == "present" {
            child.env(
                VARIABLE,
                Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios/design"),
            );
        }
        assert!(
            child.status().unwrap().success(),
            "scenario activation with variable {expected}"
        );
    }
}

fn script() -> Scenario {
    let rows = [
        (Track::Remote, 100),
        (Track::SelfMic, 110),
        (Track::Remote, 120),
        (Track::SelfMic, 400),
    ]
    .into_iter()
    .map(|(track, end_ms)| Utterance {
        row_id: end_ms as i64,
        track,
        start_ms: end_ms - 10,
        end_ms,
        text: "synthetic utterance".into(),
    })
    .collect::<Vec<_>>();
    Scenario {
        llm: design().llm,
        name: "test".into(),
        settings: Settings::default(),
        rows: rows.into(),
    }
}

#[tokio::test(start_paused = true)]
async fn tracks_share_a_clock_and_preserve_script_order() {
    let (self_track, remote_track) = script().providers();
    let (_self_session, mut own) = self_track
        .start_session(SttSessionConfig::new(48_000))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    let (_remote_session, mut remote) = remote_track
        .start_session(SttSessionConfig::new(48_000))
        .await
        .unwrap();
    tokio::select! {
        biased;
        _ = own.recv() => panic!("self track emitted before the earlier remote row"),
        event = remote.recv() => assert_final(event, 9, 10),
    }
    assert_final(own.recv().await, 10, 11);
    assert_final(remote.recv().await, 11, 12);
}

#[tokio::test(start_paused = true)]
async fn reconnect_resumes_and_finalize_closes_without_flushing() {
    let started = Instant::now();
    let (self_track, remote_track) = script().providers();
    let (own_session, mut own) = self_track
        .start_session(SttSessionConfig::new(48_000))
        .await
        .unwrap();
    let (remote_session, mut remote) = remote_track
        .start_session(SttSessionConfig::new(48_000))
        .await
        .unwrap();
    assert_final(remote.recv().await, 9, 10);
    drop(remote);
    drop(remote_session);
    assert_final(own.recv().await, 10, 11);
    let (remote_session, mut remote) = remote_track
        .start_session(SttSessionConfig::new(48_000))
        .await
        .unwrap();
    let event = tokio::time::timeout_at(started + Duration::from_millis(20), remote.recv())
        .await
        .expect("reconnected track missed the original playback deadline");
    assert_final(event, 11, 12);
    assert!(started.elapsed() >= Duration::from_millis(12));

    let worker = self_track
        .playback
        .state
        .lock()
        .unwrap()
        .worker
        .as_ref()
        .unwrap()
        .abort_handle();
    remote_session.finalize().await.unwrap();
    own_session.finalize().await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        assert!(remote.recv().await.is_none());
        assert!(own.recv().await.is_none());
        while !worker.is_finished() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("finalize left a sender or playback worker running");
}

#[test]
fn bundled_design_loads() {
    let scenario = design();
    assert_eq!(scenario.name(), "design");
    assert_eq!(scenario.settings.speed, 10);
    assert_eq!(scenario.settings.latency_ms, 300);
    assert_eq!(scenario.rows.len(), 150);
}

fn assert_final(event: Option<SttEvent>, start: u64, end: u64) {
    assert!(matches!(event, Some(SttEvent::FinalTranscript {
        words: None,
        audio_start_ms: Some(actual_start),
        audio_end_ms: Some(actual_end),
        ..
    }) if actual_start == start && actual_end == end));
}

async fn replayed_graph() -> discussion_graph::Graph {
    use discussion_graph::{apply_patch, build_incremental, parse_ops, Graph, DEFAULT_INPUT_LIMIT};
    use summarize::{CompletionRequest, Summarizer};

    let scenario =
        Scenario::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios/design"))
            .unwrap();
    let summarizer = scenario.summarizer();
    let mut graph = Graph::default();
    let mut history = Vec::new();
    for batch in scenario.rows.chunks(6) {
        let ids: Vec<_> = batch.iter().map(|row| format!("u{}", row.row_id)).collect();
        for (row, uid) in batch.iter().zip(&ids) {
            graph.utterances.insert(
                uid.clone(),
                discussion_graph::Utterance {
                    uid: uid.clone(),
                    row_id: row.row_id,
                    track: None,
                    speaker_label: row.track.label().into(),
                    start_ms: Some(row.start_ms),
                    end_ms: Some(row.end_ms),
                    text: row.text.clone(),
                    is_retranscribed: false,
                },
            );
        }
        let pending: Vec<_> = ids.iter().map(String::as_str).collect();
        let prompt =
            build_incremental(&graph, &pending, &history, false, DEFAULT_INPUT_LIMIT).unwrap();
        let request = CompletionRequest::new(
            prompt.system,
            prompt.user,
            "scripted",
            Duration::from_secs(30),
        );
        let response = summarizer.complete(&request).await.unwrap();
        let allowed: Vec<_> = prompt.allowed_uids.iter().map(String::as_str).collect();
        let result = apply_patch(&graph, &parse_ops(&response).unwrap(), &allowed);
        assert!(result.rejected.is_empty(), "{:?}", result.rejected);
        if !result.applied.is_empty() {
            history.push(result.touched);
        }
        graph = result.graph;
    }
    graph
}

#[tokio::test(start_paused = true)]
async fn incremental_replay_applies_the_gold_graph() {
    let graph = replayed_graph().await;
    assert_eq!(graph.nodes.len(), 39);
    assert_eq!(graph.edges.len(), 32);
}

/// The Windows E2E asks for the cloud of this issue. The scripted reply must come
/// out of the core's validation whole: nothing dropped, nothing downgraded, with
/// both stated and inferred elements (so the screen has guesses to ground).
#[tokio::test(start_paused = true)]
async fn scripted_conflict_cloud_passes_the_core_validation() {
    use discussion_graph::{
        build_conflict_cloud_default, conflict_candidates, validate_cloud, Basis, CLOUD_SYSTEM,
    };
    use summarize::{CompletionRequest, Summarizer};

    const ISSUE: &str = "復旧試験の合成入力で残った区間をどう見分けるか";
    let graph = replayed_graph().await;
    let candidate = conflict_candidates(&graph)
        .into_iter()
        .find(|candidate| graph.nodes[&candidate.issue].text == ISSUE)
        .expect("the issue is a conflict candidate");
    let summarizer = design().summarizer();
    // Either order of the two positions must give a valid, coherent cloud.
    for positions in [
        candidate.default_pair.clone(),
        [
            candidate.default_pair[1].clone(),
            candidate.default_pair[0].clone(),
        ],
    ] {
        let prompt = build_conflict_cloud_default(
            &graph,
            &candidate.issue,
            [positions[0].as_str(), positions[1].as_str()],
        )
        .unwrap();
        let request = CompletionRequest::new(
            CLOUD_SYSTEM,
            prompt.user.clone(),
            "scripted",
            Duration::from_secs(30),
        );
        let response = summarizer.complete(&request).await.unwrap();
        let cloud = validate_cloud(&response, &prompt).unwrap();
        assert_eq!((cloud.dropped, cloud.downgraded), (0, 0), "{response}");
        let diagram = cloud.diagram;
        // B belongs to D and C to D2, whichever position is which.
        let by_text = |text: &str| {
            [&diagram.d, &diagram.d2]
                .iter()
                .position(|element| element.text == text)
        };
        assert_eq!(
            by_text("区間番号を合成音声で読み上げる"),
            Some(usize::from(
                diagram.b.text != "失敗したとき、人が聞いて原因を説明できる"
            ))
        );
        assert_eq!(diagram.a.basis, Basis::Inferred);
        // Every guess has utterances to offer, so the E2E can ground one.
        let guesses = [&diagram.a]
            .into_iter()
            .chain(
                diagram
                    .assumptions
                    .iter()
                    .flat_map(|item| item.injection.as_ref()),
            )
            .map(|element| (element.basis, &element.related))
            .chain(
                diagram
                    .assumptions
                    .iter()
                    .map(|item| (item.basis, &item.related)),
            )
            .filter(|(basis, _)| *basis == Basis::Inferred);
        for (_, related) in guesses {
            assert!(!related.is_empty());
        }
        let on: Vec<_> = diagram.assumptions.iter().map(|item| item.on).collect();
        assert_eq!(on.len(), 5);
        let inferred = diagram
            .assumptions
            .iter()
            .filter(|item| item.basis == Basis::Inferred)
            .count();
        assert_eq!(inferred, 4);
        assert_eq!(diagram.b.basis, Basis::Stated);
        assert_eq!(diagram.c.basis, Basis::Stated);
        assert!(diagram
            .assumptions
            .last()
            .is_some_and(|item| item.on == discussion_graph::AssumptionOn::Dd));
    }
    // An issue the scenario does not script gets an unreadable reply.
    let other = graph
        .nodes
        .values()
        .find(|node| node.text == "どの順番でレビューするか")
        .unwrap();
    let positions: Vec<_> = conflict_candidates(&graph)
        .into_iter()
        .filter(|candidate| candidate.issue == other.nid)
        .collect();
    for candidate in positions {
        let prompt = build_conflict_cloud_default(
            &graph,
            &candidate.issue,
            [
                candidate.default_pair[0].as_str(),
                candidate.default_pair[1].as_str(),
            ],
        )
        .unwrap();
        let request = CompletionRequest::new(
            CLOUD_SYSTEM,
            prompt.user.clone(),
            "scripted",
            Duration::from_secs(30),
        );
        let response = summarizer.complete(&request).await.unwrap();
        assert!(validate_cloud(&response, &prompt).is_err());
    }
}
