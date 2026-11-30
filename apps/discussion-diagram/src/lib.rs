use discussion_graph::{
    build_outline, detect_gaps, truncate_utf16, AssumptionOn, Basis, CloudDiagram, CloudElement,
    EdgeKind, Graph, Node, NodeKind, OutlineNode, Review, Status, CLOUD_TEXT_UNITS,
};
use serde::Serialize;
use std::collections::BTreeSet;

pub mod panel;

pub const MAX_SVG_BYTES: usize = 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum ProjectionError {
    Empty,
    UnknownAgenda,
    Limit,
}

#[derive(Serialize)]
pub struct Diagram {
    version: u8,
    kind: &'static str,
    root: Branch,
}

/// The renderer contract version (ADR 0006 section 6). Version 1 is not accepted.
const CONTRACT_VERSION: u8 = 2;

/// The request for a conflict cloud: `{version: 2, kind: "cloud", cloud}`.
#[derive(Serialize)]
pub struct CloudRequest {
    version: u8,
    kind: &'static str,
    cloud: Cloud,
}

/// A box of the cloud: a bare string when stated, `{text, inferred: true}` when
/// inferred. The renderer maps `inferred` to the library's marks (ADR 0006 section 6, r9).
#[derive(Serialize)]
#[serde(untagged)]
enum CloudBox {
    Stated(String),
    Inferred { text: String, inferred: bool },
}

#[derive(Serialize)]
struct Cloud {
    a: CloudBox,
    b: CloudBox,
    c: CloudBox,
    d: CloudBox,
    d2: CloudBox,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    assumptions: Vec<CloudArrowAssumption>,
}

#[derive(Serialize)]
struct CloudArrowAssumption {
    on: AssumptionOn,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    injection: Option<String>,
    /// The premise itself is an inference.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    inferred: bool,
    /// The injection is an inference. The renderer has no mark for the injection alone:
    /// it prefixes the text unless `inferred` already covers both.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    injection_inferred: bool,
}

#[derive(Serialize)]
struct Branch {
    label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    sub: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    tone: Option<&'static str>,
    /// The line to the parent. Only stances set it.
    #[serde(skip_serializing_if = "Option::is_none")]
    edge: Option<BranchEdge>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tags: Vec<Tag>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    children: Vec<Branch>,
}

#[derive(Serialize)]
struct BranchEdge {
    tone: &'static str,
    line: &'static str,
}

#[derive(Serialize)]
struct Tag {
    text: &'static str,
    tone: &'static str,
}

pub fn agendas(graph: &Graph) -> Vec<(&str, &str)> {
    build_outline(graph)
        .agendas
        .into_iter()
        .map(|entry| (entry.node.nid.as_str(), entry.node.text.as_str()))
        .collect()
}

pub fn project(
    graph: &Graph,
    agenda: Option<&str>,
    threshold: f64,
    caption: String,
) -> Result<Diagram, ProjectionError> {
    let outline = build_outline(graph);
    let derived = Derived::new(graph);
    let mut root = Branch {
        label: "議論の全体像".into(),
        sub: caption,
        tone: None,
        edge: None,
        tags: vec![],
        children: vec![],
    };
    let mut remaining = 99; // The root is also a displayed item.
    if let Some(id) = agenda {
        let selected = outline
            .agendas
            .iter()
            .find(|entry| entry.node.nid == id)
            .ok_or(ProjectionError::UnknownAgenda)?;
        root.label = "選択した議題".into();
        root.children.push(project_branch(
            selected,
            1,
            threshold,
            &derived,
            &mut remaining,
        )?);
    } else {
        for entry in &outline.agendas {
            root.children.push(project_branch(
                entry,
                1,
                threshold,
                &derived,
                &mut remaining,
            )?);
        }
        if !outline.unattached.is_empty() {
            check_limit("未整理", 1, &mut remaining)?;
            let mut unattached = Branch {
                label: "未整理".into(),
                sub: String::new(),
                tone: None,
                edge: None,
                tags: vec![],
                children: vec![],
            };
            for node in outline.unattached {
                check_limit(&node.text, 2, &mut remaining)?;
                unattached
                    .children
                    .push(node_branch(node, None, false, threshold, &derived));
            }
            root.children.push(unattached);
        }
    }
    if root.children.is_empty() {
        return Err(ProjectionError::Empty);
    }
    let diagram = Diagram {
        version: CONTRACT_VERSION,
        kind: "map",
        root,
    };
    if serde_json::to_vec(&diagram).map_or(true, |json| json.len() > 128 * 1024) {
        return Err(ProjectionError::Limit);
    }
    Ok(diagram)
}

const MAX_CLOUD_ASSUMPTIONS: usize = 12;

/// Project a validated analysis into the renderer's `cloud` input. An `inferred`
/// element carries `inferred: true` (the renderer draws the mark); D, D2 and `stated`
/// elements (including the ones a person grounded) never do. Text is cut to the
/// core's `CLOUD_TEXT_UNITS` (116), so an injection that still gets the renderer's
/// 4-unit prefix fits svg-diagram's 120.
pub fn project_cloud(cloud: &CloudDiagram) -> Result<CloudRequest, ProjectionError> {
    if cloud.assumptions.len() > MAX_CLOUD_ASSUMPTIONS {
        return Err(ProjectionError::Limit);
    }
    let mut assumptions = Vec::with_capacity(cloud.assumptions.len());
    for item in &cloud.assumptions {
        assumptions.push(CloudArrowAssumption {
            on: item.on,
            text: cloud_text(&item.text)?,
            injection: item
                .injection
                .as_ref()
                .map(|injection| cloud_text(&injection.text))
                .transpose()?,
            inferred: item.basis == Basis::Inferred,
            injection_inferred: item
                .injection
                .as_ref()
                .is_some_and(|injection| injection.basis == Basis::Inferred),
        });
    }
    let request = CloudRequest {
        version: CONTRACT_VERSION,
        kind: "cloud",
        cloud: Cloud {
            a: cloud_box(&cloud.a, true)?,
            b: cloud_box(&cloud.b, true)?,
            c: cloud_box(&cloud.c, true)?,
            d: cloud_box(&cloud.d, false)?,
            d2: cloud_box(&cloud.d2, false)?,
            assumptions,
        },
    };
    if serde_json::to_vec(&request).map_or(true, |json| json.len() > 128 * 1024) {
        return Err(ProjectionError::Limit);
    }
    Ok(request)
}

fn cloud_box(element: &CloudElement, may_mark: bool) -> Result<CloudBox, ProjectionError> {
    let text = cloud_text(&element.text)?;
    Ok(if may_mark && element.basis == Basis::Inferred {
        CloudBox::Inferred {
            text,
            inferred: true,
        }
    } else {
        CloudBox::Stated(text)
    })
}

fn cloud_text(text: &str) -> Result<String, ProjectionError> {
    let plain: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let body = truncate_utf16(plain.trim(), CLOUD_TEXT_UNITS);
    if body.is_empty() {
        return Err(ProjectionError::Empty);
    }
    Ok(body.to_owned())
}

fn check_limit(label: &str, depth: usize, remaining: &mut usize) -> Result<(), ProjectionError> {
    if depth >= 16 || label.chars().count() > 240 {
        return Err(ProjectionError::Limit);
    }
    *remaining = remaining.checked_sub(1).ok_or(ProjectionError::Limit)?;
    Ok(())
}

fn project_branch(
    entry: &OutlineNode<'_>,
    depth: usize,
    threshold: f64,
    derived: &Derived,
    remaining: &mut usize,
) -> Result<Branch, ProjectionError> {
    check_limit(&entry.node.text, depth, remaining)?;
    let mut branch = node_branch(
        entry.node,
        entry.relation,
        entry.is_reference,
        threshold,
        derived,
    );
    if !entry.is_reference {
        for child in &entry.children {
            branch.children.push(project_branch(
                child,
                depth + 1,
                threshold,
                derived,
                remaining,
            )?);
        }
    }
    Ok(branch)
}

/// What the edges say about each issue, independent of its stored status.
struct Derived {
    unanswered: BTreeSet<String>,
    decided: BTreeSet<String>,
}

impl Derived {
    fn new(graph: &Graph) -> Self {
        let live = |nid: &str| graph.nodes.get(nid).is_some_and(Node::is_live);
        let decided = graph
            .edges
            .values()
            .filter(|edge| {
                edge.kind == EdgeKind::Resolves
                    && edge.review != Review::Rejected
                    && live(&edge.src)
                    && live(&edge.dst)
                    && graph.nodes[&edge.src].kind == NodeKind::Decision
            })
            .map(|edge| edge.dst.clone())
            .collect();
        Self {
            unanswered: detect_gaps(graph, false)
                .unanswered_issues
                .into_iter()
                .collect(),
            decided,
        }
    }
}

fn node_branch(
    node: &Node,
    relation: Option<EdgeKind>,
    reference: bool,
    threshold: f64,
    derived: &Derived,
) -> Branch {
    let kind = match node.kind {
        NodeKind::Issue => "問い",
        NodeKind::Position => "案",
        NodeKind::Argument => "理由",
        NodeKind::Decision => "決定",
        NodeKind::Action => "宿題",
        _ => node.kind.as_str(),
    };
    // Only questions and homework carry a state. A question's state and tone
    // come from one judgment over its edges (a live decision, an answer), not
    // from the stored status.
    let question = (node.kind == NodeKind::Issue).then(|| {
        if derived.decided.contains(&node.nid) {
            "決定済み"
        } else if node.status == Status::Retracted {
            "撤回済み"
        } else if derived.unanswered.contains(&node.nid) {
            "未回答"
        } else {
            "検討中"
        }
    });
    let state = match node.kind {
        NodeKind::Issue => question.map(|text| {
            let tone = match text {
                "未回答" => "danger",
                "決定済み" => "accent",
                _ => "muted",
            };
            Tag { text, tone }
        }),
        NodeKind::Action => Some(Tag {
            text: match node.status {
                Status::Open => "未解決",
                Status::Resolved => "解決済み",
                Status::Decided => "決定済み",
                Status::Retracted => "撤回済み",
                _ => node.status.as_str(),
            },
            tone: "muted",
        }),
        _ => None,
    };
    // A low-confidence item is faded so that it is not emphasised, whatever its
    // kind (a doubtful decision must not stand out).
    let doubtful = node.review == Review::Auto && node.confidence < threshold;
    let tone = if doubtful {
        Some("muted")
    } else {
        match node.kind {
            NodeKind::Decision => Some("solid"),
            NodeKind::Action => Some("accent"),
            NodeKind::Issue if question == Some("未回答") => Some("danger"),
            _ => None,
        }
    };
    let (stance, edge) = match relation {
        Some(EdgeKind::Supports) => (
            Some(Tag {
                text: "賛成",
                tone: "accent",
            }),
            Some(BranchEdge {
                tone: "accent",
                line: "solid",
            }),
        ),
        Some(EdgeKind::ObjectsTo) => (
            Some(Tag {
                text: "反対",
                tone: "danger",
            }),
            Some(BranchEdge {
                tone: "danger",
                line: "dashed",
            }),
        ),
        _ => (None, None),
    };
    // At most two tags: the kind, then the question state or the stance.
    let tags = [
        Some(Tag {
            text: kind,
            tone: "muted",
        }),
        state.or(stance),
    ]
    .into_iter()
    .flatten()
    .collect();
    let sub = if reference { "参照" } else { "" }.to_string();
    let label = node
        .text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    Branch {
        label,
        sub,
        tone,
        edge,
        tags,
        children: vec![],
    }
}

// Only the fixed emitter's two literal rules are accepted. Updating the pinned
// renderer requires checking the actual output against this policy.
const FONT_RULES: &str = concat!(
    "text { font-family: 'Hiragino Sans','Hiragino Kaku Gothic ProN','Yu Gothic','YuGothic',Meiryo,'Noto Sans JP',sans-serif; }\n",
    "    .emoji { font-family: 'Noto Color Emoji','Segoe UI Emoji',sans-serif; }"
);
const SVG_NS: &str = "http://www.w3.org/2000/svg";

pub fn valid_svg(svg: &str) -> bool {
    if svg.len() > MAX_SVG_BYTES || svg.contains("<?") || svg.contains("<!") {
        return false;
    }
    let Ok(doc) = roxmltree::Document::parse(svg) else {
        return false;
    };
    let root = doc.root_element();
    root.has_tag_name((SVG_NS, "svg"))
        && root
            .descendants()
            .filter(|node| node.is_element())
            .all(|node| {
                if node.tag_name().namespace() != Some(SVG_NS) {
                    return false;
                }
                let allowed = match node.tag_name().name() {
                    "svg" if node == root => {
                        &["width", "height", "viewBox", "role", "aria-labelledby"][..]
                    }
                    "title" | "desc" => &["id"][..],
                    "style"
                        if node.text().is_some_and(|css| css.trim() == FONT_RULES)
                            && node.children().all(|child| child.is_text()) =>
                    {
                        &[][..]
                    }
                    "rect" => &[
                        "x",
                        "y",
                        "width",
                        "height",
                        "rx",
                        "fill",
                        "stroke",
                        "stroke-width",
                        "stroke-dasharray",
                    ][..],
                    "path" => &[
                        "d",
                        "fill",
                        "stroke",
                        "stroke-width",
                        "stroke-dasharray",
                        "stroke-linecap",
                    ][..],
                    "text" => &["x", "y", "text-anchor", "font-size", "font-weight", "fill"][..],
                    "tspan" => &["class"][..],
                    _ => return false,
                };
                node.attributes().all(|attr| {
                    attr.namespace().is_none()
                        && allowed.contains(&attr.name())
                        && match attr.name() {
                            "fill" | "stroke" => {
                                attr.value() == "none"
                                    || attr.value().strip_prefix('#').is_some_and(|hex| {
                                        hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())
                                    })
                            }
                            "class" => attr.value() == "emoji",
                            "stroke-linecap" => attr.value() == "round",
                            "stroke-dasharray" => {
                                let value = attr.value();
                                (1..=8).contains(&value.len())
                                    && value.split(',').count() == 2
                                    && value.split(',').all(|part| {
                                        !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())
                                    })
                            }
                            _ => true,
                        }
                })
            })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_graph_is_not_exported() {
        assert!(matches!(
            project(&Graph::default(), None, 0.6, String::new()),
            Err(ProjectionError::Empty)
        ));
    }

    #[test]
    fn accepts_pinned_renderer_output() {
        assert!(valid_svg(include_str!(
            "../tests/fixtures/rendered-map.svg"
        )));
    }

    #[test]
    fn rejects_active_svg_and_accepts_inert_content() {
        let wrap = |body: &str| format!("<svg xmlns=\"{SVG_NS}\">{body}</svg>");
        assert!(valid_svg(&wrap(&format!(
            "<style>{FONT_RULES}</style><text x=\"7\">判断 &amp; 根拠</text>"
        ))));
        for fragment in [
            "<script/>",
            "<foreignObject/>",
            "<text onclick=\"x()\"/>",
            "<rect fill=\"url(https://example.com)\"/>",
            "<style>text { fill: \\75rl(x) }</style>",
            "<image href=\"https://example.com\"/>",
            "<rect stroke-dasharray=\"url(#x)\"/>",
            "<rect stroke-dasharray=\"6,4,2\"/>",
            "<path stroke-linecap=\"square\"/>",
            "<path stroke-dasharray=\"url(#x)\"/>",
        ] {
            assert!(!valid_svg(&wrap(fragment)), "{fragment}");
        }
    }

    #[test]
    fn projects_a_selected_agenda_and_excludes_rejected_nodes() {
        let mut graph = Graph::default();
        for (id, text, review) in [
            ("a", "検討事項", Review::Auto),
            ("b", "却下した項目", Review::Rejected),
        ] {
            graph.nodes.insert(
                id.into(),
                Node {
                    nid: id.into(),
                    kind: NodeKind::Issue,
                    text: text.into(),
                    status: Status::Open,
                    merged_into: None,
                    confidence: 0.4,
                    review,
                    created_rev: 1,
                    updated_rev: 1,
                },
            );
        }
        assert_eq!(agendas(&graph), vec![("a", "検討事項")]);
        let json = serde_json::to_string(&project(&graph, Some("a"), 0.6, "rev 1".into()).unwrap())
            .unwrap();
        assert!(json.contains("検討事項") && json.contains("\"tone\":\"muted\""));
        assert!(!json.contains("却下した項目"));
        graph.nodes.get_mut("a").unwrap().text = "長".repeat(241);
        assert!(matches!(
            project(&graph, None, 0.6, String::new()),
            Err(ProjectionError::Limit)
        ));
    }

    fn node(id: &str, kind: NodeKind, status: Status) -> Node {
        Node {
            nid: id.into(),
            kind,
            text: format!("text {id}"),
            status,
            merged_into: None,
            confidence: 1.0,
            review: Review::Auto,
            created_rev: 1,
            updated_rev: 1,
        }
    }

    fn edge(src: &str, dst: &str, kind: EdgeKind) -> discussion_graph::Edge {
        discussion_graph::Edge {
            eid: format!("{src}-{dst}"),
            src: src.into(),
            dst: dst.into(),
            kind,
            confidence: 1.0,
            review: Review::Auto,
            created_rev: 1,
        }
    }

    fn tones_graph() -> Graph {
        let mut graph = Graph::default();
        for (id, kind, status) in [
            ("open", NodeKind::Issue, Status::Open),
            ("done", NodeKind::Issue, Status::Open),
            ("pos", NodeKind::Position, Status::Open),
            ("pro", NodeKind::Argument, Status::Open),
            ("con", NodeKind::Argument, Status::Open),
            ("dec", NodeKind::Decision, Status::Decided),
            ("act", NodeKind::Action, Status::Open),
        ] {
            graph.nodes.insert(id.into(), node(id, kind, status));
        }
        for (src, dst, kind) in [
            ("pos", "done", EdgeKind::RespondsTo),
            ("pro", "pos", EdgeKind::Supports),
            ("con", "pos", EdgeKind::ObjectsTo),
            ("dec", "done", EdgeKind::Resolves),
            ("act", "dec", EdgeKind::Assigns),
        ] {
            graph
                .edges
                .insert(format!("{src}-{dst}"), edge(src, dst, kind));
        }
        graph
    }

    fn find<'a>(branch: &'a serde_json::Value, label: &str) -> &'a serde_json::Value {
        if branch["label"] == label {
            return branch;
        }
        branch["children"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|child| find(child, label))
            .find(|found| !found.is_null())
            .unwrap_or(&serde_json::Value::Null)
    }

    fn project_json(graph: &Graph) -> serde_json::Value {
        serde_json::to_value(project(graph, None, 0.6, String::new()).unwrap()).unwrap()
    }

    /// The tags of a node as "text:tone" strings.
    fn tags(json: &serde_json::Value, id: &str) -> Vec<String> {
        find(&json["root"], &format!("text {id}"))["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|tag| {
                format!(
                    "{}:{}",
                    tag["text"].as_str().unwrap(),
                    tag["tone"].as_str().unwrap()
                )
            })
            .collect()
    }

    fn tone<'a>(json: &'a serde_json::Value, id: &str) -> Option<&'a str> {
        find(&json["root"], &format!("text {id}"))["tone"].as_str()
    }

    #[test]
    fn tones_tags_and_edges_follow_kind_and_edges() {
        let json = project_json(&tones_graph());
        let node = |id: &str| find(&json["root"], &format!("text {id}")).clone();
        // A decision is solid; its tags carry no state.
        assert_eq!(tone(&json, "dec"), Some("solid"));
        assert_eq!(tags(&json, "dec"), ["決定:muted"]);
        // The stored status is "open", yet a live decision makes it decided.
        assert_eq!(tags(&json, "done"), ["問い:muted", "決定済み:accent"]);
        assert_eq!(tone(&json, "done"), None);
        // An unanswered question is danger.
        assert_eq!(tone(&json, "open"), Some("danger"));
        assert_eq!(tags(&json, "open"), ["問い:muted", "未回答:danger"]);
        // Stances: a tag and a line, no box tone, no state.
        assert_eq!(tone(&json, "pro"), None);
        assert_eq!(tone(&json, "con"), None);
        assert_eq!(tags(&json, "pro"), ["理由:muted", "賛成:accent"]);
        assert_eq!(tags(&json, "con"), ["理由:muted", "反対:danger"]);
        assert_eq!(
            node("pro")["edge"],
            serde_json::json!({"tone": "accent", "line": "solid"})
        );
        assert_eq!(
            node("con")["edge"],
            serde_json::json!({"tone": "danger", "line": "dashed"})
        );
        // Other nodes get no edge.
        for id in ["pos", "dec", "act", "done"] {
            assert!(node(id)["edge"].is_null(), "{id}");
        }
        // Positions are plain; homework is accented with its state tag.
        assert_eq!(tone(&json, "pos"), None);
        assert_eq!(tone(&json, "act"), Some("accent"));
        assert_eq!(tags(&json, "act"), ["宿題:muted", "未解決:muted"]);
        // The sub line is only for references and the root caption.
        assert_eq!(node("pos")["sub"], serde_json::Value::Null);
    }

    #[test]
    fn low_confidence_fades_the_box_whatever_its_kind() {
        let mut graph = tones_graph();
        for id in ["dec", "act", "open", "pro"] {
            graph.nodes.get_mut(id).unwrap().confidence = 0.1;
        }
        let json = project_json(&graph);
        // Faded, not emphasised; no review tag.
        for id in ["dec", "act", "open", "pro"] {
            assert_eq!(tone(&json, id), Some("muted"), "{id}");
        }
        assert_eq!(tags(&json, "open"), ["問い:muted", "未回答:danger"]);
        assert_eq!(tags(&json, "pro"), ["理由:muted", "賛成:accent"]);
        // The stance line does not depend on confidence.
        assert_eq!(
            find(&json["root"], "text pro")["edge"],
            serde_json::json!({"tone": "accent", "line": "solid"})
        );
        // A reviewed (approved) item is confident whatever its score.
        graph.nodes.get_mut("dec").unwrap().review = Review::Approved;
        assert_eq!(tone(&project_json(&graph), "dec"), Some("solid"));
    }

    #[test]
    fn answered_question_without_decision_is_under_discussion() {
        let mut graph = tones_graph();
        graph.edges.remove("dec-done");
        let json = project_json(&graph);
        assert_eq!(tags(&json, "done"), ["問い:muted", "検討中:muted"]);
        assert_eq!(tone(&json, "done"), None);
    }

    #[test]
    fn decided_question_without_answer_is_not_danger() {
        // A confirmation question decided at once: a decision, no responds_to.
        let mut graph = Graph::default();
        graph
            .nodes
            .insert("q".into(), node("q", NodeKind::Issue, Status::Open));
        graph
            .nodes
            .insert("d".into(), node("d", NodeKind::Decision, Status::Decided));
        graph
            .edges
            .insert("d-q".into(), edge("d", "q", EdgeKind::Resolves));
        let json = project_json(&graph);
        assert_eq!(tags(&json, "q"), ["問い:muted", "決定済み:accent"]);
        assert_eq!(tone(&json, "q"), None);
    }

    #[test]
    fn retracted_question_is_not_danger() {
        // m1: retracted comes before unanswered.
        let mut graph = Graph::default();
        graph
            .nodes
            .insert("q".into(), node("q", NodeKind::Issue, Status::Retracted));
        let json = project_json(&graph);
        assert_eq!(tags(&json, "q"), ["問い:muted", "撤回済み:muted"]);
        assert_eq!(tone(&json, "q"), None);
    }

    #[test]
    fn a_rejected_decision_does_not_decide_the_question() {
        let mut graph = tones_graph();
        graph.nodes.get_mut("dec").unwrap().review = Review::Rejected;
        let json = project_json(&graph);
        assert_eq!(tags(&json, "done"), ["問い:muted", "検討中:muted"]);
    }

    #[test]
    fn a_rejected_resolves_edge_does_not_decide_the_question() {
        // m2
        let mut graph = tones_graph();
        graph.edges.get_mut("dec-done").unwrap().review = Review::Rejected;
        let json = project_json(&graph);
        assert_eq!(tags(&json, "done"), ["問い:muted", "検討中:muted"]);
    }

    #[test]
    fn unattached_items_alone_can_exceed_the_limit() {
        // m2: the group header plus 99 unattached items exceed the budget of 99.
        let mut graph = Graph::default();
        for i in 0..99 {
            let id = format!("n{i:03}");
            graph
                .nodes
                .insert(id.clone(), node(&id, NodeKind::Action, Status::Open));
        }
        assert!(matches!(
            project(&graph, None, 0.6, String::new()),
            Err(ProjectionError::Limit)
        ));
        graph.nodes.remove("n098");
        assert!(project(&graph, None, 0.6, String::new()).is_ok());
    }

    fn cloud_json(value: serde_json::Value) -> CloudDiagram {
        serde_json::from_value(value).unwrap()
    }

    fn element(text: &str, basis: &str) -> serde_json::Value {
        serde_json::json!({"text": text, "basis": basis})
    }

    fn sample_cloud() -> CloudDiagram {
        cloud_json(serde_json::json!({
            "a": element("共通の目的", "inferred"),
            "b": {"text": "言われた要望", "basis": "stated", "grounds": ["u1"]},
            "c": {"text": "人が根拠を付けた要望", "basis": "stated", "grounds": ["u2"], "by": "user"},
            // D and D2 are always stated; a stored `inferred` must still get no mark.
            "d": element("案その1", "inferred"),
            "d2": {"text": "案その2", "basis": "stated", "grounds": ["u3"]},
            "assumptions": [
                {"on": "ab", "text": "推測の前提", "basis": "inferred",
                 "injection": element("推測の打ち手", "inferred")},
                {"on": "dd", "text": "言われた前提", "basis": "stated", "grounds": ["u4"],
                 "injection": element("言われた打ち手", "stated")}
            ],
            "input_uids": ["u1", "u2", "u3", "u4"]
        }))
    }

    #[test]
    fn cloud_projection_marks_only_inferred_elements() {
        let json = serde_json::to_value(project_cloud(&sample_cloud()).unwrap()).unwrap();
        assert_eq!(json["version"], 2);
        assert_eq!(json["kind"], "cloud");
        let cloud = &json["cloud"];
        assert_eq!(
            cloud["a"],
            serde_json::json!({"text": "共通の目的", "inferred": true})
        );
        assert_eq!(cloud["b"], "言われた要望");
        // A person's grounding makes it stated: the mark is gone.
        assert_eq!(cloud["c"], "人が根拠を付けた要望");
        assert_eq!(cloud["d"], "案その1");
        assert_eq!(cloud["d2"], "案その2");
        let assumptions = cloud["assumptions"].as_array().unwrap();
        assert_eq!(assumptions[0]["on"], "ab");
        assert_eq!(assumptions[0]["text"], "推測の前提");
        assert_eq!(assumptions[0]["inferred"], true);
        assert_eq!(assumptions[0]["injection"], "推測の打ち手");
        assert_eq!(assumptions[0]["injection_inferred"], true);
        assert_eq!(assumptions[1]["on"], "dd");
        assert_eq!(assumptions[1]["text"], "言われた前提");
        assert_eq!(assumptions[1]["injection"], "言われた打ち手");
        // Stated: the flags are absent, not false.
        assert!(assumptions[1].get("inferred").is_none());
        assert!(assumptions[1].get("injection_inferred").is_none());
    }

    #[test]
    fn cut_text_leaves_room_for_the_injection_prefix() {
        // The renderer prefixes an inferred injection of a stated premise with a
        // 4-unit mark, so every text is cut to 116. Surrogate pairs (2 units each)
        // and a pair straddling the cut.
        let prefix = "〔推測〕";
        assert_eq!(prefix.encode_utf16().count(), 4);
        for body in [
            "あ".repeat(200),
            "𠮷".repeat(100),
            format!("あ{}", "𠮷".repeat(100)),
        ] {
            let mut value = serde_json::to_value(sample_cloud()).unwrap();
            value["a"]["text"] = body.clone().into();
            value["d"]["text"] = body.clone().into();
            value["assumptions"][1]["injection"]["text"] = body.clone().into();
            value["assumptions"][1]["injection"]["basis"] = "inferred".into();
            let json = serde_json::to_value(project_cloud(&cloud_json(value)).unwrap()).unwrap();
            let texts = [
                json["cloud"]["a"]["text"].as_str().unwrap(),
                json["cloud"]["d"].as_str().unwrap(),
                json["cloud"]["assumptions"][1]["injection"]
                    .as_str()
                    .unwrap(),
            ];
            for text in texts {
                let units = text.encode_utf16().count();
                assert!(units <= CLOUD_TEXT_UNITS, "{units}");
                assert!(units + 4 <= 120);
                assert!(!text.starts_with(prefix), "the projection adds no prefix");
            }
            // The stated premise with an inferred injection: only the injection flag.
            assert!(json["cloud"]["assumptions"][1].get("inferred").is_none());
            assert_eq!(json["cloud"]["assumptions"][1]["injection_inferred"], true);
        }
    }

    #[test]
    fn cloud_projection_rejects_empty_text_and_too_many_assumptions() {
        let mut value = serde_json::to_value(sample_cloud()).unwrap();
        value["b"]["text"] = " \n ".into();
        assert!(matches!(
            project_cloud(&cloud_json(value)),
            Err(ProjectionError::Empty)
        ));
        let mut value = serde_json::to_value(sample_cloud()).unwrap();
        let one = value["assumptions"][0].clone();
        value["assumptions"] = vec![one; 13].into();
        assert!(matches!(
            project_cloud(&cloud_json(value)),
            Err(ProjectionError::Limit)
        ));
    }

    #[test]
    fn map_projection_uses_contract_version_2() {
        let mut graph = Graph::default();
        graph
            .nodes
            .insert("q".into(), node("q", NodeKind::Issue, Status::Open));
        let json = project_json(&graph);
        assert_eq!(json["version"], 2);
        assert_eq!(json["kind"], "map");
    }

    #[test]
    fn accepts_pinned_cloud_output_and_still_the_map() {
        let cloud = include_str!("../tests/fixtures/rendered-cloud.svg");
        assert!(valid_svg(cloud));
        assert!(valid_svg(include_str!(
            "../tests/fixtures/rendered-map.svg"
        )));
        // A text edit does not matter, a new element or attribute does.
        for (from, to) in [
            ("<rect ", "<circle "),
            ("<path ", "<polygon "),
            ("<rect ", "<rect onclick=\"x()\" "),
            ("<rect ", "<rect filter=\"url(#f)\" "),
            ("<path ", "<path marker-end=\"url(#m)\" "),
            ("<text ", "<text font-family=\"serif\" "),
            ("<text ", "<text transform=\"rotate(3)\" "),
            ("<path ", "<path stroke-opacity=\"0.5\" "),
            ("fill=\"#f6f8fa\"", "fill=\"url(#grad)\""),
            ("<title ", "<desc xml:space=\"preserve\" "),
        ] {
            assert!(cloud.contains(from), "{from}");
            let changed = cloud.replacen(from, to, 1);
            assert!(!valid_svg(&changed), "{to}");
        }
    }

    /// The marks of an inferred element (ADR 0006 §6 r9): the pinned figure has two
    /// inferred boxes and three inferred premises, each with a 「推測」 tag, and dashed
    /// frames. The prefix is gone except on the injection of a stated premise.
    #[test]
    fn pinned_cloud_shows_tags_dashed_frames_and_the_legend() {
        let cloud = include_str!("../tests/fixtures/rendered-cloud.svg");
        let tag = |svg: &str| svg.matches(">推測</text>").count();
        assert_eq!(tag(cloud), 5);
        // The four (premise, injection) cases, in the order of the fixture's premises
        // (ADR 0006 section 6 r9). The injection lines are the ones starting with an arrow.
        let lines: Vec<&str> = cloud.lines().filter(|line| line.contains(">→ ")).collect();
        let fill = |line: &str| line.split("fill=\"").nth(1).unwrap()[..7].to_owned();
        let (accent, grey) = ("#1d5fa8", "#6f6659");
        assert_eq!(lines.len(), 4);
        // premise stated, injection inferred: the prefix, not greyed
        assert!(lines[0].contains("→ 〔推測〕") && fill(lines[0]) == accent);
        // premise inferred, injection stated: tag only, the injection stays unmuted
        assert!(!lines[1].contains("〔推測〕") && fill(lines[1]) == accent);
        // both stated: nothing
        assert!(!lines[2].contains("〔推測〕") && fill(lines[2]) == accent);
        // both inferred: the premise's mark covers the injection, no prefix
        assert!(!lines[3].contains("〔推測〕") && fill(lines[3]) == grey);
        assert_eq!(cloud.matches("〔推測〕").count(), 1, "one prefix only");
        assert!(cloud.contains("stroke-dasharray=\"6,4\""));
        assert!(cloud.contains("会議では述べられていない"), "legend");
        assert!(valid_svg(cloud));
        // The allow-list does not take a dash pattern the emitter never writes.
        assert!(!valid_svg(&cloud.replacen("6,4", "6,4,2", 1)));
    }

    /// A cloud with the most premises and long text (8 premises with injections, 110
    /// units each), and one with 116-unit unbroken URLs that svg-diagram >= 0.10.1
    /// breaks inside a 940px figure (ADR 0006 §6 r8).
    #[test]
    fn accepts_pinned_eight_premise_and_long_run_cloud_output() {
        let eight = include_str!("../tests/fixtures/rendered-cloud-8.svg");
        let long_run = include_str!("../tests/fixtures/rendered-cloud-long.svg");
        assert!(eight.matches("<text").count() > 40, "eight premises");
        assert!(long_run.contains("width=\"940\""), "940px");
        for svg in [eight, long_run] {
            assert!(valid_svg(svg));
            assert!(!valid_svg(&svg.replacen("<rect ", "<circle ", 1)));
        }
    }

    /// The renderer is bundled JS; run the real bundle in Node (no DOM is needed
    /// before the input is checked) to see that it refuses version 1.
    #[test]
    fn renderer_refuses_version_1_and_malformed_cloud_input() {
        let renderer = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../desktop/diagram-renderer/renderer.js"
        );
        let script = r#"
            const vm = require('node:vm');
            vm.runInThisContext(require('node:fs').readFileSync(process.argv[1], 'utf8'));
            const render = globalThis.__meetingramDiagram;
            const cloud = { a: 'a', b: 'b', c: 'c', d: 'd', d2: 'e' };
            (async () => {
              const out = [];
              for (const request of [
                { version: 1, root: { label: 'x' } },
                { version: 1, kind: 'map', root: { label: 'x' } },
                { version: 1, kind: 'cloud', cloud },
                { version: 2, kind: 'crt' },
                { version: 2, kind: 'map' },
                { version: 2, kind: 'map', root: 'x' },
                { version: 2, kind: 'cloud', cloud: { ...cloud, d2: 'x'.repeat(121) } },
                { version: 2, kind: 'cloud', cloud: { ...cloud, assumptions: [{ on: 'zz', text: 't' }] } },
                { version: 2, kind: 'cloud', cloud: { ...cloud, assumptions: Array(13).fill({ on: 'ab', text: 't' }) } },
                { version: 2, kind: 'cloud', cloud: { ...cloud, a: { text: 'a', inferred: 'yes' } } },
                { version: 2, kind: 'cloud', cloud: { ...cloud, a: { inferred: true } } },
                { version: 2, kind: 'cloud', cloud: { ...cloud, assumptions: [{ on: 'ab', text: 't', inferred: 1 }] } },
                { version: 2, kind: 'cloud', cloud: { ...cloud, assumptions: [{ on: 'ab', text: 't', injection: 'i', injection_inferred: 'x' }] } },
                // An injection that gets the 4-unit prefix has 116 units at most.
                { version: 2, kind: 'cloud', cloud: { ...cloud, assumptions: [{ on: 'ab', text: 't', injection: 'x'.repeat(117), injection_inferred: true }] } },
              ]) out.push(await render(request));
              console.log(JSON.stringify(out));
            })();
        "#;
        let output = std::process::Command::new("node")
            .args(["-e", script, renderer])
            .output()
            .expect("node is needed to run the bundled renderer (the CI Linux job installs it)");
        assert!(output.status.success(), "node failed");
        let results: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(results.len(), 14);
        for result in results {
            assert_eq!(result, serde_json::json!({"error": "invalid_input"}));
        }
    }
}
