//! What the conflict-cloud screen shows, as plain data (ADR 0006 sections 3, 6 and 8).
//!
//! The screen itself is Dioxus and cannot be built on Linux. Everything that
//! decides what appears (the table, its order, the staleness and "subject gone"
//! notices, whether the table is shown when the figure failed) lives here, so a
//! Linux unit test covers it.

use discussion_graph::{
    AssumptionOn, Basis, CloudAssumption, CloudDiagram, CloudElement, ElementKey, Graph,
    GroundedBy, NodeKind, Status,
};

/// How an element relates to the meeting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Backed by an utterance the model or the app named.
    Stated,
    /// A person attached an utterance (`by: user`). It can be taken off.
    GroundedByPerson,
    /// The model's guess: not said in the meeting.
    Inferred,
}

/// One element of a saved cloud, ready to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementView<'a> {
    /// `None` for D and D2, which a person cannot ground.
    pub key: Option<ElementKey>,
    pub text: &'a str,
    pub origin: Origin,
    /// The utterances backing a `stated` element.
    pub grounds: &'a [String],
    /// Up to three input utterances that may state an `inferred` element.
    pub related: &'a [String],
}

fn origin(basis: Basis, by: Option<GroundedBy>) -> Origin {
    match (basis, by) {
        (Basis::Inferred, _) => Origin::Inferred,
        (Basis::Stated, Some(GroundedBy::User)) => Origin::GroundedByPerson,
        (Basis::Stated, _) => Origin::Stated,
    }
}

fn view<'a>(key: Option<ElementKey>, element: &'a CloudElement) -> ElementView<'a> {
    ElementView {
        key,
        text: &element.text,
        origin: origin(element.basis, element.by),
        grounds: &element.grounds,
        related: &element.related,
    }
}

/// The element a key names, in a saved cloud.
pub fn element(cloud: &CloudDiagram, key: ElementKey) -> Option<ElementView<'_>> {
    Some(match key {
        ElementKey::A => view(Some(key), &cloud.a),
        ElementKey::B => view(Some(key), &cloud.b),
        ElementKey::C => view(Some(key), &cloud.c),
        ElementKey::Assumption(index) => assumption_view(cloud.assumptions.get(index)?, index),
        ElementKey::Injection(index) => {
            view(Some(key), cloud.assumptions.get(index)?.injection.as_ref()?)
        }
        _ => return None,
    })
}

fn assumption_view(item: &CloudAssumption, index: usize) -> ElementView<'_> {
    ElementView {
        key: Some(ElementKey::Assumption(index)),
        text: &item.text,
        origin: origin(item.basis, item.by),
        grounds: &item.grounds,
        related: &item.related,
    }
}

/// The five boxes with their letters, in the order the figure shows them.
pub fn boxes(cloud: &CloudDiagram) -> [(&'static str, ElementView<'_>); 5] {
    [
        ("A", view(Some(ElementKey::A), &cloud.a)),
        ("B", view(Some(ElementKey::B), &cloud.b)),
        ("C", view(Some(ElementKey::C), &cloud.c)),
        ("D", view(None, &cloud.d)),
        ("D′", view(None, &cloud.d2)),
    ]
}

/// What an arrow says, for the table's first column.
pub fn arrow_label(on: AssumptionOn) -> &'static str {
    match on {
        AssumptionOn::Ab => "A を満たすには B が要る",
        AssumptionOn::Ac => "A を満たすには C が要る",
        AssumptionOn::Bd => "B を満たすには D が要る",
        AssumptionOn::Cd => "C を満たすには D′ が要る",
        AssumptionOn::Dd => "D と D′ は両立しない",
    }
}

/// One row of the table under the figure: an arrow, its premise and its injection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PremiseRow<'a> {
    /// The 1-based number the figure gives the premise.
    pub number: usize,
    pub arrow: &'static str,
    pub premise: ElementView<'a>,
    pub injection: Option<ElementView<'a>>,
}

impl PremiseRow<'_> {
    /// An inferred premise is one to check in the meeting.
    pub fn to_check(&self) -> bool {
        self.premise.origin == Origin::Inferred
    }
}

/// The table: inferred premises first ("会議で確かめる候補"), then the rest. Each
/// group keeps the saved order, so the figure's numbers stay recognisable.
pub fn premise_rows(cloud: &CloudDiagram) -> Vec<PremiseRow<'_>> {
    let mut rows: Vec<_> = cloud
        .assumptions
        .iter()
        .enumerate()
        .map(|(index, item)| PremiseRow {
            number: index + 1,
            arrow: arrow_label(item.on),
            premise: assumption_view(item, index),
            injection: item
                .injection
                .as_ref()
                .map(|injection| view(Some(ElementKey::Injection(index)), injection)),
        })
        .collect();
    // `sort_by_key` is stable.
    rows.sort_by_key(|row| !row.to_check());
    rows
}

/// How many elements are still guesses, and how many a person grounded. The
/// first is what the meeting can still confirm.
pub fn guess_counts(cloud: &CloudDiagram) -> (usize, usize) {
    let mut views = vec![
        view(None, &cloud.a),
        view(None, &cloud.b),
        view(None, &cloud.c),
    ];
    for item in &cloud.assumptions {
        views.push(assumption_view(item, 0));
        views.extend(
            item.injection
                .as_ref()
                .map(|injection| view(None, injection)),
        );
    }
    (
        views
            .iter()
            .filter(|item| item.origin == Origin::Inferred)
            .count(),
        views
            .iter()
            .filter(|item| item.origin == Origin::GroundedByPerson)
            .count(),
    )
}

/// The other utterances a person can attach to an element: every input utterance
/// that is not in its `related` list. A ground is one `uid` only (ADR 0006 section 8).
pub fn other_utterances<'a>(cloud: &'a CloudDiagram, element: &ElementView<'_>) -> Vec<&'a str> {
    cloud
        .input_uids
        .iter()
        .map(String::as_str)
        .filter(|uid| !element.related.iter().any(|related| related == uid))
        .collect()
}

/// Whether the graph moved on since the analysis was made (ADR 0006 section 3).
pub fn is_stale(based_on_rev: u64, current_rev: u64) -> bool {
    based_on_rev < current_rev
}

/// The three parts of a subject key, `"{issue}:{position}:{position}"`.
pub fn split_subject(subject: &str) -> Option<(&str, [&str; 2])> {
    let mut parts = subject.split(':');
    let (issue, first, second) = (parts.next()?, parts.next()?, parts.next()?);
    (parts.next().is_none() && ![issue, first, second].contains(&""))
        .then_some((issue, [first, second]))
}

/// Whether the issue and both positions of the subject are still alive. A node that
/// is rejected or merged is gone; a position that is retracted is gone too
/// (ADR 0006 section 3, "題材が消えた").
pub fn subject_alive(graph: &Graph, subject: &str) -> bool {
    let Some((issue, positions)) = split_subject(subject) else {
        return false;
    };
    let live = |nid: &str, kind: NodeKind| {
        graph.nodes.get(nid).is_some_and(|node| {
            node.kind == kind
                && node.is_live()
                && (kind != NodeKind::Position || node.status != Status::Retracted)
        })
    };
    live(issue, NodeKind::Issue) && positions.iter().all(|nid| live(nid, NodeKind::Position))
}

/// The button that makes the cloud (ADR 0006 section 3): its label, whether it can
/// be pressed, and the reason shown beside it when it cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreateButton {
    pub label: &'static str,
    pub enabled: bool,
    pub reason: Option<&'static str>,
    /// Pressing it replaces a saved figure, so the screen asks first.
    pub confirm: bool,
}

/// `blocked` is the fixed sentence for why no analysis can start now (the graph is
/// off, being rebuilt, no usable backend). `creating` is any analysis running in the
/// app, this one or another session's (only one at a time, so the button waits).
pub fn create_button(
    subject_chosen: bool,
    exists: bool,
    creating: bool,
    blocked: Option<&'static str>,
) -> CreateButton {
    let label = if exists {
        "図を作り直す"
    } else {
        "対立解消図を作る"
    };
    let (enabled, reason, label) = if creating {
        (false, None, "作成中…")
    } else if let Some(reason) = blocked {
        (false, Some(reason), label)
    } else if !subject_chosen {
        (false, Some("問いと案の組を選んでください"), label)
    } else {
        (true, None, label)
    };
    CreateButton {
        label,
        enabled,
        reason,
        confirm: exists,
    }
}

/// Whether the figure of an opened analysis is still being drawn, drawn, or could
/// not be drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FigureState {
    Pending,
    Drawn,
    Failed,
}

/// What the screen shows around an opened analysis. The table and the operations
/// do not depend on the figure: a figure that could not be drawn (`render_failed`)
/// still leaves the premises to read and the guesses to ground.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenedView {
    /// "グラフが進んでいます（作り直す）".
    pub stale: bool,
    /// "題材がなくなりました": the figure stays, deletion is suggested.
    pub subject_gone: bool,
    pub show_figure: bool,
    pub figure_pending: bool,
    pub figure_failed: bool,
    pub show_table: bool,
    pub show_operations: bool,
}

pub fn opened_view(
    based_on_rev: u64,
    current_rev: u64,
    subject_alive: bool,
    figure: FigureState,
) -> OpenedView {
    OpenedView {
        stale: is_stale(based_on_rev, current_rev),
        subject_gone: !subject_alive,
        show_figure: figure == FigureState::Drawn,
        figure_pending: figure == FigureState::Pending,
        figure_failed: figure == FigureState::Failed,
        show_table: true,
        show_operations: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use discussion_graph::{Node, Review};

    fn cloud() -> CloudDiagram {
        serde_json::from_value(serde_json::json!({
            "a": {"text": "目的", "basis": "inferred", "related": ["u2", "u3"]},
            "b": {"text": "要望", "basis": "stated", "grounds": ["u1"]},
            "c": {"text": "人が付けた", "basis": "stated", "grounds": ["u2"], "by": "user"},
            "d": {"text": "案1", "basis": "stated", "grounds": ["u1"]},
            "d2": {"text": "案2", "basis": "stated", "grounds": ["u3"]},
            "assumptions": [
                {"on": "ab", "text": "前提その1(言われた)", "basis": "stated", "grounds": ["u1"]},
                {"on": "bd", "text": "前提その2(推測)", "basis": "inferred", "related": ["u3"],
                 "injection": {"text": "打ち手(推測)", "basis": "inferred"}},
                {"on": "dd", "text": "前提その3(推測)", "basis": "inferred"}
            ],
            "input_uids": ["u1", "u2", "u3", "u4"]
        }))
        .unwrap()
    }

    #[test]
    fn guesses_come_first_in_the_table_and_keep_their_numbers() {
        let cloud = cloud();
        let rows = premise_rows(&cloud);
        let order: Vec<_> = rows
            .iter()
            .map(|row| (row.number, row.to_check()))
            .collect();
        assert_eq!(order, [(2, true), (3, true), (1, false)]);
        assert_eq!(rows[0].arrow, "B を満たすには D が要る");
        assert_eq!(rows[0].injection.as_ref().unwrap().origin, Origin::Inferred);
        assert_eq!(
            rows[0].injection.as_ref().unwrap().key,
            Some(ElementKey::Injection(1))
        );
        assert!(rows[2].injection.is_none());
    }

    #[test]
    fn origin_tells_stated_from_a_persons_grounding_and_a_guess() {
        let cloud = cloud();
        let origins: Vec<_> = boxes(&cloud)
            .into_iter()
            .map(|(letter, item)| (letter, item.origin, item.key.is_some()))
            .collect();
        assert_eq!(
            origins,
            [
                ("A", Origin::Inferred, true),
                ("B", Origin::Stated, true),
                ("C", Origin::GroundedByPerson, true),
                // D and D′ are copied from the positions and cannot be grounded.
                ("D", Origin::Stated, false),
                ("D′", Origin::Stated, false),
            ]
        );
        assert_eq!(guess_counts(&cloud), (4, 1));
    }

    #[test]
    fn grounding_a_guess_moves_it_out_of_the_check_list_and_ungrounding_brings_it_back() {
        let mut value = serde_json::to_value(cloud()).unwrap();
        let before: CloudDiagram = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(guess_counts(&before).0, 4);
        let item = &mut value["assumptions"][1];
        item["basis"] = "stated".into();
        item["grounds"] = serde_json::json!(["u3"]);
        item["by"] = "user".into();
        let grounded: CloudDiagram = serde_json::from_value(value).unwrap();
        let rows = premise_rows(&grounded);
        assert_eq!(rows.iter().filter(|row| row.to_check()).count(), 1);
        assert_eq!(rows[2].premise.origin, Origin::GroundedByPerson);
        assert_eq!(guess_counts(&grounded), (3, 2));
        // The same cloud with the grounding removed is the first one again.
        assert_eq!(guess_counts(&before), (4, 1));
        assert_eq!(premise_rows(&before)[0].number, 2);
    }

    #[test]
    fn other_utterances_leave_out_the_related_ones() {
        let cloud = cloud();
        let a = element(&cloud, ElementKey::A).unwrap();
        assert_eq!(other_utterances(&cloud, &a), ["u1", "u4"]);
        assert!(element(&cloud, ElementKey::Assumption(9)).is_none());
        assert!(element(&cloud, ElementKey::Injection(0)).is_none());
    }

    #[test]
    fn the_create_button_says_why_it_is_disabled() {
        let ready = create_button(true, false, false, None);
        assert_eq!(
            (ready.label, ready.enabled, ready.reason),
            ("対立解消図を作る", true, None)
        );
        assert!(!ready.confirm);
        // A saved figure is replaced after a question.
        let again = create_button(true, true, false, None);
        assert_eq!(
            (again.label, again.enabled, again.confirm),
            ("図を作り直す", true, true)
        );
        // Running: "作成中", disabled, and no reason (it is not an error).
        let running = create_button(true, true, true, Some("別の対立解消図を作成中です"));
        assert_eq!(
            (running.label, running.enabled, running.reason),
            ("作成中…", false, None)
        );
        // Blocked: the reason is shown, whether or not a subject is chosen.
        for chosen in [true, false] {
            let blocked = create_button(chosen, false, false, Some("議論グラフが無効です"));
            assert_eq!(
                (blocked.enabled, blocked.reason),
                (false, Some("議論グラフが無効です"))
            );
        }
        let none = create_button(false, false, false, None);
        assert_eq!(
            (none.enabled, none.reason),
            (false, Some("問いと案の組を選んでください"))
        );
    }

    #[test]
    fn a_figure_that_failed_still_leaves_the_table_and_the_operations() {
        for figure in [
            FigureState::Pending,
            FigureState::Drawn,
            FigureState::Failed,
        ] {
            let view = opened_view(3, 3, true, figure);
            assert!(view.show_table && view.show_operations, "{figure:?}");
            assert_eq!(
                (view.show_figure, view.figure_pending, view.figure_failed),
                (
                    figure == FigureState::Drawn,
                    figure == FigureState::Pending,
                    figure == FigureState::Failed
                )
            );
        }
    }

    #[test]
    fn staleness_and_a_gone_subject_are_reported_separately() {
        assert!(!opened_view(5, 5, true, FigureState::Drawn).stale);
        assert!(opened_view(4, 5, true, FigureState::Drawn).stale);
        // The graph rebuilt to a lower revision is not "ahead of" the analysis.
        assert!(!opened_view(9, 2, true, FigureState::Drawn).stale);
        let gone = opened_view(5, 5, false, FigureState::Drawn);
        assert!(gone.subject_gone && !gone.stale && gone.show_figure);
    }

    fn node(nid: &str, kind: NodeKind, status: Status, review: Review) -> Node {
        Node {
            nid: nid.into(),
            kind,
            text: nid.into(),
            status,
            merged_into: None,
            confidence: 1.0,
            review,
            created_rev: 1,
            updated_rev: 1,
        }
    }

    #[test]
    fn a_subject_is_gone_when_the_issue_or_a_position_is_not_alive() {
        let mut graph = Graph::default();
        for (nid, kind) in [
            ("i", NodeKind::Issue),
            ("p1", NodeKind::Position),
            ("p2", NodeKind::Position),
        ] {
            graph
                .nodes
                .insert(nid.into(), node(nid, kind, Status::Open, Review::Auto));
        }
        assert!(subject_alive(&graph, "i:p1:p2"));
        for (nid, status, review) in [
            ("i", Status::Merged, Review::Auto),
            ("i", Status::Open, Review::Rejected),
            ("p1", Status::Retracted, Review::Auto),
            ("p2", Status::Merged, Review::Auto),
            ("p2", Status::Open, Review::Rejected),
        ] {
            let mut changed = graph.clone();
            let kind = changed.nodes[nid].kind;
            changed
                .nodes
                .insert(nid.into(), node(nid, kind, status, review));
            assert!(!subject_alive(&changed, "i:p1:p2"), "{nid} {status:?}");
        }
        graph.nodes.remove("p2");
        assert!(!subject_alive(&graph, "i:p1:p2"));
        assert!(!subject_alive(&graph, "broken"));
        assert!(!subject_alive(&graph, "i:p1:p2:extra"));
    }
}
