use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use discussion_graph::{EdgeKind, NodeKind, Prompt, CLOUD_SYSTEM};
use serde::Deserialize;
use serde_json::{json, Value};
use summarize::{CompletionRequest, SummarizeOptions, Summarizer, SummarizerError, TranscriptTurn};

use crate::Utterance;

#[derive(Deserialize)]
struct GoldNode {
    id: String,
    kind: NodeKind,
    text: String,
    grounds: Vec<i64>,
}

#[derive(Deserialize)]
struct GoldEdge {
    src: String,
    dst: String,
    kind: EdgeKind,
}

#[derive(Deserialize)]
struct GoldGraph {
    nodes: Vec<GoldNode>,
    edges: Vec<GoldEdge>,
}

/// One element of a scripted conflict cloud. `grounds` are scenario row IDs; the
/// scripted model turns them into the `uid`s of the prompt it is given.
#[derive(Deserialize)]
struct CloudElement {
    text: String,
    basis: String,
    #[serde(default)]
    grounds: Vec<i64>,
}

#[derive(Deserialize)]
struct CloudPremise {
    on: String,
    #[serde(flatten)]
    element: CloudElement,
    injection: Option<CloudElement>,
}

#[derive(Deserialize)]
struct CloudPosition {
    /// The requirement this position serves (B for the D position, C for D2).
    want: CloudElement,
    /// The premise behind the arrow from that requirement (`bd` or `cd`).
    premise: Option<CloudPremise>,
}

/// The conflict cloud answered for one issue. Positions are found by their text,
/// because which one is D and which is D2 depends on node IDs made at run time.
#[derive(Deserialize)]
struct CloudScript {
    issue: String,
    a: CloudElement,
    /// Premises on `ab`, `ac` and `dd`.
    shared: Vec<CloudPremise>,
    positions: HashMap<String, CloudPosition>,
}

pub(crate) struct Script {
    graph: GoldGraph,
    summary: String,
    clouds: Vec<CloudScript>,
}

impl Script {
    pub(crate) fn load(directory: &Path) -> Result<Self, &'static str> {
        let graph = std::fs::read_to_string(directory.join("graph.json"))
            .map_err(|_| "cannot read graph.json")?;
        let graph: GoldGraph = serde_json::from_str(&graph).map_err(|_| "invalid graph.json")?;
        if graph.nodes.iter().any(|node| node.grounds.is_empty()) {
            return Err("gold nodes must have grounds");
        }
        let summary = std::fs::read_to_string(directory.join("summary.md"))
            .map_err(|_| "cannot read summary.md")?;
        // Optional: a scenario without conflict clouds answers one with an unreadable
        // reply, which the app reports as a failure.
        let clouds = match std::fs::read_to_string(directory.join("cloud.json")) {
            Ok(text) => serde_json::from_str(&text).map_err(|_| "invalid cloud.json")?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(_) => return Err("cannot read cloud.json"),
        };
        Ok(Self {
            graph,
            summary,
            clouds,
        })
    }
}

#[derive(Default)]
struct Matches {
    assigned: HashMap<String, i64>,
    consumed: HashSet<i64>,
}

pub struct ScriptedSummarizer {
    script: Arc<Script>,
    rows: Arc<[Utterance]>,
    latency: Duration,
    matches: Mutex<Matches>,
}

impl ScriptedSummarizer {
    pub(crate) fn new(script: Arc<Script>, rows: Arc<[Utterance]>, latency_ms: u64) -> Self {
        Self {
            script,
            rows,
            latency: Duration::from_millis(latency_ms),
            matches: Mutex::default(),
        }
    }

    fn increment(&self, user: &str) -> String {
        let Some(prompt) = Prompt::parse_incremental_user(user) else {
            tracing::info!(
                kind = "consolidation",
                matched = 0,
                operations = 0,
                "scripted LLM"
            );
            return json!({"ops": []}).to_string();
        };
        let mut matches = self.matches.lock().unwrap();
        let mut visible = HashMap::new();
        let mut new = HashMap::new();
        for (utterance, is_new) in prompt
            .reference
            .iter()
            .map(|u| (u, false))
            .chain(prompt.new.iter().map(|u| (u, true)))
        {
            let row_id = matches.assigned.get(&utterance.uid).copied().or_else(|| {
                let row = self
                    .rows
                    .iter()
                    .filter(|row| {
                        row.track.label() == utterance.speaker_label
                            && row.text == utterance.text
                            && !matches.consumed.contains(&row.row_id)
                    })
                    .min_by_key(|row| row.row_id)?;
                matches.assigned.insert(utterance.uid.clone(), row.row_id);
                matches.consumed.insert(row.row_id);
                Some(row.row_id)
            });
            if let Some(row_id) = row_id {
                visible.insert(row_id, &utterance.uid);
                if is_new {
                    new.insert(row_id, &utterance.uid);
                }
            }
        }
        drop(matches);

        let mut endpoints = HashMap::new();
        let mut ops = Vec::<Value>::new();
        for node in &self.script.graph.nodes {
            if let Some(existing) = prompt.context.iter().find(|entry| entry.text == node.text) {
                endpoints.insert(node.id.as_str(), (existing.nid.as_str(), None));
            } else if let Some(first_uid) = new.get(&node.grounds[0]) {
                let grounds: Vec<_> = node
                    .grounds
                    .iter()
                    .filter_map(|row| visible.get(row))
                    .map(|uid| json!({"uid": uid}))
                    .collect();
                ops.push(json!({
                    "op": "add_node", "tmp": node.id, "kind": node.kind,
                    "text": node.text, "grounds": grounds, "confidence": 0.8,
                }));
                endpoints.insert(node.id.as_str(), (node.id.as_str(), Some(*first_uid)));
            }
        }
        for edge in &self.script.graph.edges {
            if let (Some(&(src, src_uid)), Some(&(dst, dst_uid))) = (
                endpoints.get(edge.src.as_str()),
                endpoints.get(edge.dst.as_str()),
            ) {
                if let Some(uid) = src_uid.or(dst_uid) {
                    ops.push(json!({
                        "op": "add_edge", "src": src, "dst": dst, "kind": edge.kind,
                        "grounds": [{"uid": uid}], "confidence": 0.8,
                    }));
                }
            }
        }
        tracing::info!(
            kind = "incremental",
            matched = new.len(),
            operations = ops.len(),
            "scripted LLM"
        );
        json!({ "ops": ops }).to_string()
    }
}

/// The parts of a conflict-cloud prompt the scripted model reads (ADR 0006 section 4):
/// the issue, the two positions in slot order, and the utterances shown.
#[derive(Default)]
struct CloudPromptView {
    issue: String,
    positions: Vec<String>,
    /// `(uid, speaker label, text as shown)`.
    utterances: Vec<(String, String, String)>,
}

impl CloudPromptView {
    fn parse(user: &str) -> Self {
        let mut view = Self::default();
        let mut section = "";
        for line in user.lines() {
            if matches!(
                line,
                "issue"
                    | "other_issues"
                    | "positions"
                    | "arguments"
                    | "decisions"
                    | "actions"
                    | "utterances"
            ) {
                section = line;
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
            match section {
                "issue" => view.issue = text("text"),
                "positions" => view.positions.push(text("text")),
                "utterances" => {
                    view.utterances
                        .push((text("uid"), text("speaker_label"), text("text")))
                }
                _ => {}
            }
        }
        view
    }
}

impl ScriptedSummarizer {
    /// The `uid`s of the prompt's utterances that the scenario rows name. Only the
    /// shown utterances can ground an element, so a row that is not in the prompt
    /// is left out (and the element becomes a guess).
    fn cloud_uids(&self, rows: &[i64], view: &CloudPromptView) -> Vec<String> {
        rows.iter()
            .filter_map(|row_id| {
                let row = self.rows.iter().find(|row| row.row_id == *row_id)?;
                view.utterances
                    .iter()
                    .find(|(_, speaker, text)| {
                        speaker == row.track.label() && row.text.starts_with(text.as_str())
                    })
                    .map(|(uid, _, _)| uid.clone())
            })
            .collect()
    }

    fn cloud_element(&self, element: &CloudElement, view: &CloudPromptView) -> Value {
        json!({
            "text": element.text,
            "basis": element.basis,
            "grounds": self.cloud_uids(&element.grounds, view),
        })
    }

    fn cloud_premise(&self, premise: &CloudPremise, view: &CloudPromptView) -> Value {
        let mut value = self.cloud_element(&premise.element, view);
        value["on"] = json!(premise.on);
        if let Some(injection) = &premise.injection {
            value["injection"] = self.cloud_element(injection, view);
        }
        value
    }

    /// The scripted answer to a conflict-cloud request: the scenario's cloud for the
    /// prompt's issue, or an unreadable reply when there is none.
    fn conflict_cloud(&self, user: &str) -> String {
        let view = CloudPromptView::parse(user);
        let script = self
            .script
            .clouds
            .iter()
            .find(|cloud| cloud.issue == view.issue);
        let positions = view
            .positions
            .iter()
            .map(|text| script.and_then(|cloud| cloud.positions.get(text)))
            .collect::<Vec<_>>();
        let (Some(script), [Some(first), Some(second)]) = (script, positions.as_slice()) else {
            tracing::info!(kind = "cloud", matched = 0, "scripted LLM");
            return "{}".into();
        };
        let mut assumptions = Vec::new();
        for premise in &script.shared {
            if premise.on != "dd" {
                assumptions.push(self.cloud_premise(premise, &view));
            }
        }
        // The premise of the D position sits on `bd`, the D2 position's on `cd`,
        // whichever way the run's node IDs ordered the two positions.
        for (position, on) in [(first, "bd"), (second, "cd")] {
            if let Some(premise) = &position.premise {
                let mut value = self.cloud_premise(premise, &view);
                value["on"] = json!(on);
                assumptions.push(value);
            }
        }
        for premise in script.shared.iter().filter(|premise| premise.on == "dd") {
            assumptions.push(self.cloud_premise(premise, &view));
        }
        tracing::info!(kind = "cloud", matched = assumptions.len(), "scripted LLM");
        json!({
            "a": self.cloud_element(&script.a, &view),
            "b": self.cloud_element(&first.want, &view),
            "c": self.cloud_element(&second.want, &view),
            "d": {"text": view.positions[0]},
            "d2": {"text": view.positions[1]},
            "assumptions": assumptions,
        })
        .to_string()
    }
}

#[async_trait::async_trait]
impl Summarizer for ScriptedSummarizer {
    async fn summarize(
        &self,
        _turns: &[TranscriptTurn],
        _options: &SummarizeOptions,
    ) -> Result<String, SummarizerError> {
        tokio::time::sleep(self.latency).await;
        tracing::info!(
            kind = "summary",
            matched = 0,
            operations = 0,
            "scripted LLM"
        );
        Ok(self.script.summary.clone())
    }

    async fn complete(&self, request: &CompletionRequest) -> Result<String, SummarizerError> {
        tokio::time::sleep(self.latency).await;
        if request.system == CLOUD_SYSTEM {
            return Ok(self.conflict_cloud(&request.user));
        }
        Ok(self.increment(&request.user))
    }
}
