# PR #45 レビュー（round 1）

対象: cuzic/meetingram feat/conflict-cloud-app @ 155f873f81167a68ee76ab7ad9cfde2918f41025

## 結論（先に）
converged: **yes**。ADR 0006 §3・§5・§6・§7・§8 と Issue #44 の「やること」はすべて入っており、録音を止める経路・会話内容のログ出力・再構築との競合は見つかりませんでした。
許可リストに追加が要らないという主張は、こちらで描いた 16 枚の SVG（前提 8 件・116 単位の長文・英文を含む）でも成り立ちました。
Minor は 2 件です。どちらも 3b で受けられます。1 件目は、空白の無い英数字の並びが約 30 文字を超えると cloud 全体が `render_failed` になることです（PR 本文の「116 文字」より手前で起きます）。2 件目は、`analysis_gate` が Codex CLI の設定を反映しないことです。

## 前ラウンドの解消状況
初回のため無し。

## 確かめたこと
- CI（155f873）: linux・windows・macos・e2e-windows が pass。新規の `graph_consumer` のテスト 11 件は、Windows・macOS の 2 ジョブ（それぞれ通常と e2e-scripted の 2 回）で `ok` が出ていました（ログで名前を照合）。discussion-diagram の 18 件は Linux ジョブで pass。Linux ジョブは `npm ci && npm run build && git diff --exit-code -- renderer.js` を含みます。
- `renderer.js` の再生成: 手元で `npm ci --ignore-scripts && npm run build` を実行し、差分は無し。
- 録音を止めないこと:
  - 分析は `Session::execution` も `SessionStore` も取りません。
  - `db()` の中で行うのは `load_graph` と照合・保存だけで、LLM 呼び出しは `db()` の外です。
  - 同期の Mutex を `.await` をまたいで持つ箇所はありません。
- 再構築との競合:
  - 保存の `db()` の中で `status(sid)` の `rebuilding` と `graph_generation` を照合しています。
  - 再構築は、`rebuilding = true` を同期で立ててから、`delete_session` と世代の加算を 1 回の `db()` の中で行います。
  - ロックの順序は両方とも store → sessions → state で同じです。
  - 再構築の前に保存された分析は、`delete_session` が消します（コア v0.16.0 の `delete_session_removes_its_analyses_and_keeps_other_sessions`）。
- スロットの解放: `AnalysisSlot` は RAII です。早期 return・`?`・panic（unwind）・呼び出し側が future を捨てたとき、のどれでも解放されます。
- 120 秒の上限:
  - 外側の `tokio::time::timeout` が future を捨てると、コアの CLI バックエンドは子プロセスを止めます。Unix は `kill_on_drop`、Windows は `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` の Job の `Drop` です。プロセスツリーごと止まります。
  - 再試行は `validate_cloud` の失敗のときだけで、Provider と Timeout では再試行しません。
- ログ:
  - 新しい `tracing` 呼び出しは 5 か所で、出すのは `session_id`、種類（`kind()` か `ElementOp::kind()`）、`dropped` と `downgraded` の件数だけです。
  - `AnalysisError` はデータを持たない `Copy` の enum で、画面の文言は固定文です。
  - JS は console に出しません。
- Open question（入力の上限）: コアの `build_conflict_cloud` は system と user の合計を `limit` と比べます。再試行で足すのは `RETRY_NOTE`（ASCII 63 文字）と種類（最長 15 文字）で、余白の 16 を含めて 79 文字の内側に収まります。再試行の入力も 24,000 以下です。既存の抽出の `INPUT_LIMIT` と同じ作りで、ADR §3 の「上限 24,000 文字」と矛盾しません。このままでよいです。
- 投影: 〔推測〕を付けるのは `basis == inferred` だけです。D・D2 には常に付けず、人が根拠を付けた要素（`by: user`）は `stated` なので付きません。本文を 116 単位で切ってから印を付けます。
- 許可リスト:
  - 自前の headless Chromium（固定の v0.10.0 の tarball から作った `renderer.js`）で、次の図を描きました。
    - 前提 8 件（ab・ac・bd は 2 件ずつ、cd・dd は 1 件ずつ）の短文版と中文版
    - dd に 2 件、bd・cd に 2 件ずつ
    - 107 文字の英文を全要素に入れたもの
    - 識別子入りの文
    - map
  - できた 16 枚すべてが、PR の `valid_svg` を通りました（一時的なテストで確認。コミットしていません）。足すべき要素・属性はありませんでした。
- 変異（Linux。すべて元に戻した）:
  - D に印を付ける → `cloud_projection_marks_only_inferred_elements` と `marked_text_cut_at_116_units_never_exceeds_120` が落ちる
  - 打ち手に印を付けない → 落ちる
  - 切り詰めを 116 → 120 にする → 落ちる
  - `stated` の前提に印を付ける → 落ちる
  - JS の前提 12 件の上限を外す → `renderer_refuses_version_1_and_malformed_cloud_input` が落ちる
  - JS の `on` の検査を外す → 同じテストが落ちる
- `graph_consumer` の変異は、Linux でアプリをビルドできないため回していません。テストを読んで確かめました。
  - `the_generation_is_checked_in_the_same_db_call_as_the_save` は、照合を `db()` の外に出すと、照合が bump の前に通り、保存が bump の後に走るので落ちます。
  - スロットの `Drop` を外すと、`!analysis_running()` の検査が落ちます。

## Findings

### m1（Minor）: 空白の無い英数字が約 30 文字続くと、cloud 全体が `render_failed` になる（PR 本文の「116 文字」より手前で起きる）
- 根拠:
  - 1 つの箱に、空白の無い英数字の並びを入れて描きました。英字は 25 文字で描けて、30 文字で `render_failed` でした。URL は 35 文字で描けて、40 文字で `render_failed` でした。数字の並びとカタカナの長い連続も失敗しました。
  - 同じ文言は map では 60 文字でも描けます。map は `maxNodeW: 320`、cloud は既定の `CLOUD_W = 220` です。
  - ゼロ幅スペースを挟んでも失敗のままでした。
  - 例外ではなく verdict のエラーとして固定コードで返るので、落ちたりデータを失ったりはしません。保存した分析も残ります。
  - D・D2 は position の本文を使うので、URL やパス、長い英語の複合語を含む案では、図だけが出せなくなります。
- 修正案: 3b の仕様に入れてください。cloud に `maxNodeW` を指定してしきい値が上がるかを試し、上がらなければタスク 4（svg-diagram に長い語の強制改行を依頼）に回します。それまでは、`render_failed` のとき前提の表だけは出す形にしてください。PR 本文の「116 文字」の記述は「約 30 文字」に直してください。

### m2（Minor）: `analysis_gate` が Codex CLI とバックエンドの不可を反映しない
- 根拠: `analysis_gate_with` が見るのは、`enabled()`（OS と `graph_enabled`）・実行中・再構築中だけです（`analysis.rs` の `analysis_gate_with`）。ADR §3 は「満たさなければボタンを無効にし、理由を出す」と定めていて、条件には codex CLI でないことも入っています。今の形では、押してから `Disabled(Provider)` が返ります。
- 修正案: 3b で、ゲートにプロバイダの判定（`build_backend` と同じキーリングの値）を足すか、`status(sid).disabled_reason` と合わせてボタンを無効にしてください。

### n1（nit）: cloud の fixture が前提を 1 矢印 1 件・中程度の長さの文しか含まない
- 根拠: `rendered-cloud.svg` は、5 本の矢印に 1 件ずつの前提と、打ち手 2 件だけです。こちらで描いた前提 8 件（2 件ずつ）と 116 単位の版も、許可リストを通りました。
- 修正案: 前提 8 件・長文の fixture をもう 1 枚足すと、svg-diagram を上げたときの回帰を拾えます。

### n2（nit）: `kind: "map"` で `root` が無い入力が `invalid_input` でなく `render_failed` になる
- 根拠: `renderer.ts` は `sanitize(undefined)` で例外を出し、それを `catch` で `render_failed` にしています。Rust 側の投影は必ず `root` を付けるので、実害はありません。
- 修正案: map でも `root` がオブジェクトかを先に検査してください。

## 判定
converged: yes（Blocker 0 / Major 0 / Minor 2 / nit 2）
