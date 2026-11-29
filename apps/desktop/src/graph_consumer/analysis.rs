//! Conflict-cloud analysis (ADR 0006 sections 3, 7 and 8): create, read, delete and
//! edit a saved analysis. The screen that calls these is `conflict_cloud_view.rs`
//! (Windows only), so other builds see them unused.
//!
//! An analysis runs apart from recording, transcription and graph extraction: it
//! never takes the session executor (`Session::execution`) or the recorder's
//! `SessionStore`, and it never touches the graph's failure count or status. A
//! failure is only a fixed message for the analysis screen.
#![cfg_attr(not(any(windows, test)), allow(dead_code))]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use discussion_graph::store::{AnalysisEditError, NewAnalysis, StoredAnalysis};
use discussion_graph::{
    build_conflict_cloud, conflict_candidates, validate_cloud, AnalysisKind, CloudInputError,
    CloudParseError, ConflictCandidate, ElementKey, ElementOp, Graph, DEFAULT_INPUT_LIMIT,
};
use recorder_domain::SessionId;
use summarize::CompletionRequest;

use super::{AppSettings, Backend, DisabledReason, GraphConsumer};

/// The longest one analysis may take before it is stopped (ADR 0006 section 3).
const ANALYSIS_TIMEOUT: Duration = Duration::from_secs(120);
const RETRY_NOTE: &str = "\nReturn the conflict cloud as one JSON object. Previous error: ";
// The retry appends a note, so the first prompt leaves room for it.
const INPUT_LIMIT: usize = DEFAULT_INPUT_LIMIT - RETRY_NOTE.len() - 16;

/// Why an analysis operation did not happen. Each has one fixed message; nothing
/// from the meeting, the model or the database is in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalysisError {
    Disabled(DisabledReason),
    /// Another analysis is running (one at a time in the whole app).
    Busy,
    /// The graph is being rebuilt, or was rebuilt while the analysis ran.
    Rebuilding,
    /// The chosen issue or positions are not a live conflict.
    Subject,
    /// The input is over the limit even in its smallest form.
    TooLarge,
    Timeout,
    Provider,
    /// The response could not be read, even after one retry.
    Unreadable,
    Storage,
    /// The saved analysis is gone.
    Missing,
    /// The saved analysis was written again since the screen read it.
    Changed,
    UnknownUid,
    UnknownKey,
    NotApplicable,
}

impl AnalysisError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Disabled(DisabledReason::Platform) => "この環境では対立解消図を作れません",
            Self::Disabled(DisabledReason::Disabled | DisabledReason::DisabledDuringRun) => {
                "議論グラフが無効です。設定で有効にしてください"
            }
            Self::Disabled(DisabledReason::Provider) => "選択中の要約先では作れません",
            Self::Disabled(DisabledReason::Backend) => "要約の設定を確認してください",
            Self::Busy => "別の対立解消図を作成中です",
            Self::Rebuilding => "議論グラフの再構築が終わってから作成してください",
            Self::Subject => "選んだ問いと案の組が見つかりません。選び直してください",
            Self::TooLarge => "この問いは図にするには大きすぎます",
            Self::Timeout => "時間内に作成できませんでした",
            Self::Provider => "要約先でエラーが出ました。もう一度お試しください",
            Self::Unreadable => "応答を読み取れませんでした。もう一度お試しください",
            Self::Storage => "分析を保存・読み込みできませんでした",
            Self::Missing => "分析が消えました",
            Self::Changed => "分析が更新されました。開き直してください",
            Self::UnknownUid => "その発言はこの分析の入力に含まれていません",
            Self::UnknownKey | Self::NotApplicable => "この要素にはその操作ができません",
        }
    }

    /// The only thing about a failure that goes to the log.
    pub fn kind(self) -> &'static str {
        match self {
            Self::Disabled(_) => "disabled",
            Self::Busy => "busy",
            Self::Rebuilding => "rebuilding",
            Self::Subject => "subject",
            Self::TooLarge => "too_large",
            Self::Timeout => "timeout",
            Self::Provider => "provider",
            Self::Unreadable => "unreadable",
            Self::Storage => "storage",
            Self::Missing => "missing",
            Self::Changed => "changed",
            Self::UnknownUid => "unknown_uid",
            Self::UnknownKey => "unknown_key",
            Self::NotApplicable => "not_applicable",
        }
    }
}

impl From<AnalysisEditError> for AnalysisError {
    fn from(error: AnalysisEditError) -> Self {
        match error {
            AnalysisEditError::Missing => Self::Missing,
            AnalysisEditError::Stale => Self::Changed,
            AnalysisEditError::UnknownUid => Self::UnknownUid,
            AnalysisEditError::UnknownKey => Self::UnknownKey,
            AnalysisEditError::NotApplicable => Self::NotApplicable,
            _ => Self::Storage,
        }
    }
}

/// A person's operation on one element (ADR 0006 section 8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditOp {
    /// Attach this input utterance to an `inferred` element.
    Ground(String),
    /// Undo a person's grounding.
    Unground,
}

impl EditOp {
    fn as_op(&self) -> ElementOp<'_> {
        match self {
            Self::Ground(uid) => ElementOp::Ground { uid },
            Self::Unground => ElementOp::Unground,
        }
    }
}

/// Holds the app-wide "one analysis at a time" slot until dropped.
struct AnalysisSlot<'a>(&'a AtomicBool);

impl<'a> AnalysisSlot<'a> {
    fn claim(flag: &'a AtomicBool) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self(flag))
    }
}

impl Drop for AnalysisSlot<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl GraphConsumer {
    /// Whether an analysis is running now (the button shows "作成中").
    pub fn analysis_running(&self) -> bool {
        self.analysis_running.load(Ordering::Acquire)
    }

    /// The conditions that need no backend: the same gate as the graph's, no other
    /// analysis running, no rebuild. Whether a backend can be built (a provider the
    /// graph supports, a key) is `analysis_ready`.
    pub fn analysis_gate(&self, sid: SessionId) -> Result<(), AnalysisError> {
        self.analysis_gate_with(sid, cfg!(windows))
    }

    pub(super) fn analysis_gate_with(
        &self,
        sid: SessionId,
        windows: bool,
    ) -> Result<(), AnalysisError> {
        Self::enabled(windows, &self.effective_settings()).map_err(AnalysisError::Disabled)?;
        if self.analysis_running() {
            return Err(AnalysisError::Busy);
        }
        if self.status(sid).rebuilding {
            return Err(AnalysisError::Rebuilding);
        }
        Ok(())
    }

    /// The gate, then whether the backend can be built: the reason the button is
    /// disabled before it is pressed (ADR 0006 section 3). It is the reason the graph
    /// gives at the start of a recording (`status(sid).disabled_reason`): the same
    /// `backend()` decides both, so a codex CLI or a missing key shows up here and
    /// not as a failure after the press (PR #45 review m2).
    pub async fn analysis_ready(self: &Arc<Self>, sid: SessionId) -> Result<(), AnalysisError> {
        let consumer = self.clone();
        self.analysis_ready_with(sid, cfg!(windows), move |settings| async move {
            consumer.backend(cfg!(windows), settings).await
        })
        .await
    }

    pub(super) async fn analysis_ready_with<F>(
        &self,
        sid: SessionId,
        windows: bool,
        load_backend: impl FnOnce(AppSettings) -> F,
    ) -> Result<(), AnalysisError>
    where
        F: std::future::Future<Output = Result<Backend, DisabledReason>>,
    {
        self.analysis_gate_with(sid, windows)?;
        load_backend(self.effective_settings())
            .await
            .map(drop)
            .map_err(AnalysisError::Disabled)
    }

    /// The live graph and the generation it was read under. A rebuild before,
    /// during or after the read is an error: nothing half-rebuilt is returned.
    async fn read_graph_checked(
        self: &Arc<Self>,
        sid: SessionId,
    ) -> Result<(Graph, u64), AnalysisError> {
        let before = self.status(sid);
        if before.rebuilding {
            return Err(AnalysisError::Rebuilding);
        }
        let graph = self
            .db(move |store| store.load_graph(sid))
            .await
            .map_err(|_| AnalysisError::Storage)?;
        let after = self.status(sid);
        if after.rebuilding || after.graph_generation != before.graph_generation {
            return Err(AnalysisError::Rebuilding);
        }
        Ok((graph, before.graph_generation))
    }

    /// The conflict candidates of the graph (ADR 0006 section 4), with the graph the
    /// screen needs to show their text.
    pub async fn conflict_candidates(
        self: &Arc<Self>,
        sid: SessionId,
    ) -> Result<(Graph, Vec<ConflictCandidate>), AnalysisError> {
        let (graph, _) = self.read_graph_checked(sid).await?;
        let candidates = conflict_candidates(&graph);
        Ok((graph, candidates))
    }

    /// Every saved conflict cloud of the session.
    pub async fn list_analyses(
        self: &Arc<Self>,
        sid: SessionId,
    ) -> Result<Vec<StoredAnalysis>, AnalysisError> {
        self.db(move |store| store.analyses(sid, AnalysisKind::Cloud))
            .await
            .map_err(|_| AnalysisError::Storage)
    }

    pub async fn load_analysis(
        self: &Arc<Self>,
        sid: SessionId,
        subject: String,
    ) -> Result<Option<StoredAnalysis>, AnalysisError> {
        self.db(move |store| store.analysis(sid, AnalysisKind::Cloud, &subject))
            .await
            .map_err(|_| AnalysisError::Storage)
    }

    pub async fn delete_analysis(
        self: &Arc<Self>,
        sid: SessionId,
        subject: String,
    ) -> Result<bool, AnalysisError> {
        self.db(move |store| store.delete_analysis(sid, AnalysisKind::Cloud, &subject))
            .await
            .map_err(|_| AnalysisError::Storage)
    }

    /// Apply one person's operation to one element. The core reads the row, checks
    /// the `(created_at, revision)` pair the screen read and writes in one `db()`.
    /// Returns the new revision. Only the kind of the operation is logged.
    pub async fn edit_analysis(
        self: &Arc<Self>,
        sid: SessionId,
        subject: String,
        created_at: String,
        revision: u64,
        key: ElementKey,
        op: EditOp,
    ) -> Result<u64, AnalysisError> {
        tracing::info!(session_id = %sid, operation = op.as_op().kind(), "conflict cloud edit");
        let result = self
            .db(move |store| {
                Ok(store.apply_analysis_edit(
                    sid,
                    AnalysisKind::Cloud,
                    &subject,
                    &created_at,
                    revision,
                    key,
                    op.as_op(),
                ))
            })
            .await
            .map_err(|_| AnalysisError::Storage)
            .and_then(|result| result.map_err(AnalysisError::from));
        if let Err(error) = result {
            tracing::warn!(session_id = %sid, kind = error.kind(), "conflict cloud edit failed");
        }
        result
    }

    /// Make the conflict cloud for an issue and two positions and save it. Returns
    /// the saved row; the screen reads it back to draw it.
    pub async fn create_conflict_cloud(
        self: &Arc<Self>,
        sid: SessionId,
        issue: String,
        positions: [String; 2],
    ) -> Result<StoredAnalysis, AnalysisError> {
        let consumer = self.clone();
        self.create_conflict_cloud_with(
            sid,
            issue,
            positions,
            cfg!(windows),
            move |settings| async move { consumer.backend(cfg!(windows), settings).await },
        )
        .await
    }

    pub(super) async fn create_conflict_cloud_with<F>(
        self: &Arc<Self>,
        sid: SessionId,
        issue: String,
        positions: [String; 2],
        windows: bool,
        load_backend: impl FnOnce(AppSettings) -> F,
    ) -> Result<StoredAnalysis, AnalysisError>
    where
        F: std::future::Future<Output = Result<Backend, DisabledReason>>,
    {
        let result = self
            .run_conflict_cloud(sid, &issue, &positions, windows, load_backend)
            .await;
        match &result {
            Ok(saved) => tracing::info!(
                session_id = %sid,
                dropped = saved.dropped,
                downgraded = saved.downgraded,
                "conflict cloud saved"
            ),
            Err(error) => {
                tracing::warn!(session_id = %sid, kind = error.kind(), "conflict cloud failed");
            }
        }
        result
    }

    async fn run_conflict_cloud<F>(
        self: &Arc<Self>,
        sid: SessionId,
        issue: &str,
        positions: &[String; 2],
        windows: bool,
        load_backend: impl FnOnce(AppSettings) -> F,
    ) -> Result<StoredAnalysis, AnalysisError>
    where
        F: std::future::Future<Output = Result<Backend, DisabledReason>>,
    {
        // One analysis in the whole app; the slot is released when this returns.
        let _slot = AnalysisSlot::claim(&self.analysis_running).ok_or(AnalysisError::Busy)?;
        let settings = self.effective_settings();
        Self::enabled(windows, &settings).map_err(AnalysisError::Disabled)?;
        let backend = load_backend(settings)
            .await
            .map_err(AnalysisError::Disabled)?;

        let (graph, generation) = self.read_graph_checked(sid).await?;
        let prompt = build_conflict_cloud(
            &graph,
            issue,
            [positions[0].as_str(), positions[1].as_str()],
            INPUT_LIMIT,
        )
        .map_err(|error| match error {
            CloudInputError::TooLarge => AnalysisError::TooLarge,
            _ => AnalysisError::Subject,
        })?;

        let mut request = CompletionRequest::new(
            prompt.system.clone(),
            prompt.user.clone(),
            backend.model.clone(),
            ANALYSIS_TIMEOUT,
        );
        let response = self.complete_analysis(&backend, &request).await?;
        let validated = match validate_cloud(&response, &prompt) {
            Ok(validated) => validated,
            Err(error) => {
                let kind = parse_kind(error);
                tracing::warn!(session_id = %sid, kind, "conflict cloud response unreadable");
                request.user.push_str(RETRY_NOTE);
                request.user.push_str(kind);
                let response = self.complete_analysis(&backend, &request).await?;
                validate_cloud(&response, &prompt).map_err(|_| AnalysisError::Unreadable)?
            }
        };

        let body = serde_json::to_string(&validated.diagram).map_err(|_| AnalysisError::Storage)?;
        let subject = prompt.subject.clone();
        let model = backend.model.clone();
        let based_on_rev = graph.rev;
        let (dropped, downgraded) = (validated.dropped, validated.downgraded);
        let consumer = self.clone();
        // The generation check and the write are one `db()`: it holds the store's
        // lock, as the rebuild's `delete_session` and generation bump do, so a
        // rebuild cannot fall between them (ADR 0006 section 3, round 1 M1).
        self.db(move |store| {
            let status = consumer.status(sid);
            if status.rebuilding || status.graph_generation != generation {
                return Ok(Err(AnalysisError::Rebuilding));
            }
            let mut analysis = NewAnalysis::new(AnalysisKind::Cloud, &subject, based_on_rev, &body);
            analysis.provider_model = Some(&model);
            analysis.dropped = dropped;
            analysis.downgraded = downgraded;
            store.save_analysis(sid, &analysis)?;
            Ok(store
                .analysis(sid, AnalysisKind::Cloud, &subject)?
                .ok_or(AnalysisError::Storage))
        })
        .await
        .map_err(|_| AnalysisError::Storage)?
    }

    /// One model call, bounded by the 120-second limit. The provider's error text
    /// is dropped: only its kind could be logged, and the screen shows a fixed line.
    async fn complete_analysis(
        &self,
        backend: &Backend,
        request: &CompletionRequest,
    ) -> Result<String, AnalysisError> {
        let enabled = self
            .settings
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .graph_enabled
            .unwrap_or(true);
        if !enabled {
            return Err(AnalysisError::Disabled(DisabledReason::DisabledDuringRun));
        }
        tokio::time::timeout(request.timeout, backend.summarizer.complete(request))
            .await
            .map_err(|_| AnalysisError::Timeout)?
            .map_err(|error| {
                if error.kind() == "timeout" {
                    AnalysisError::Timeout
                } else {
                    AnalysisError::Provider
                }
            })
    }
}

fn parse_kind(error: CloudParseError) -> &'static str {
    match error {
        CloudParseError::NotJson => "not_json",
        CloudParseError::MissingElement => "missing_element",
        _ => "parse",
    }
}
