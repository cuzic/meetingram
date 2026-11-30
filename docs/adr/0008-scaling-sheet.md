# ADR 0008: スケーリング質問のライブ枠シート

- Status: Accepted
- 日付: 2026-11-28
- 関連: [ADR 0001](0001-discussion-graph.md)（議論グラフ）、[ADR 0004](0004-svg-discussion-map.md)（svg-diagram 描画）、owner との会話（2026-11-28、コーチング 1on1 の枠テンプレート）

## 背景

コーチングの 1on1 を前提に、スケーリング質問の枠（下記 Q3 の 5 項目）を最初は空白のテンプレートとして表示し、話が進むにつれて内容が埋まっていく機能がほしい。表示は表形式とマインドマップの両方（owner 決定 Q1）。

上流の到達点（本 ADR は `origin/main` 時点で書いている）：

- ADR 0001（Accepted）が議論グラフを定め、実装も進んでいる（`apps/desktop/src/graph_consumer.rs`、`llm_factory.rs`、`graph_*_view.rs`）。原則は「文字起こしと図の間に会議ごとに 1 つの永続的な議論グラフを置き、図やヒントはそこから作る」。抽出窓は「未処理あり かつ（6 件以上 OR 前回から 45 秒）」の OR 条件（`graph_consumer.rs:41-42`）。1 時間あたり約 110 呼び出しの実測がある（0001 §計測。6 件区切りが支配的）。
- 描画は ADR 0004（Accepted）が svg-diagram アダプタを定めた。入力は `version: 1` と `root: {label, sub?, children?}` の構造化 JSON で、Rust が投影して固定 JS に渡す。対象は Windows。
- LLM 呼び出しは `Summarizer::complete(req: &CompletionRequest)`（core v0.14.0 `crates/summarize/src/lib.rs:243`、`CompletionRequest { system, user, model, timeout }` は `:127`、system＋user 合計 24,000 字上限）がある。設定→バックエンド組み立ては `LlmFactory` trait（`apps/desktop/src/llm_factory.rs:19-29`、`graph()`／`summary()`）にまとまっている。起動不可の理由は `DisabledReason`（`graph_consumer.rs:47-53`、`Platform` を含む）。
- SessionStore の公開 API `list_transcript_segments` は `id` を返さず、セッション全行を録音の Mutex 下で読む（core v0.14.0 `session-store/src/store.rs:729-740`、`TranscriptSegment` に `id` 列なし `:27-41`）。`row_id` カーソルでの差分読みには使えない。
- ライブ文字起こしは Windows のみ（`apps/desktop/Cargo.toml:66-69`、`live-transcription` feature は `windows-supervisor` に依存。macOS は `transcript_segments` に何も書かない、0001 §背景）。
- UI は 250ms ポーリングでバッファを読む（`apps/desktop/src/ui.rs:637`）。

本 ADR の中心論点は、枠シートと議論グラフの関係である。0001 の原則どおりグラフから作るか、枠専用の抽出 stream を持つか。

## 決めること / 決めないこと

- 決めること: グラフとの関係、取り込み・抽出・保存・表示・トリガー、LLM 経路、費用目安、失敗時の挙動
- 決めないこと: ミラクル／コーピング／what's good 等の追加フレームワーク（別 ADR）、枠定義の外部ファイル化（初版は Rust 内定義）、枠の履歴（初版は最新のみ保持）、export 連携、graph 呼び出しへの相乗り（将来の移行先として記録）、制御ソケット経由の開始での per-session 指定（v1 は既定 OFF のみ）、会議後の再文字起こし行の取り込み（v1 の範囲外）

## owner の決定

| # | 問い | 決定 | 日付 |
| --- | --- | --- | --- |
| Q1 | 表示形式 | 両方同時（表＋マインドマップ） | 2026-11-28 |
| Q2 | 更新方式 | 自動＋手動 | 2026-11-28 |
| Q3 | 枠の項目 | 推奨の 5 枠：現在値／目標値とありたい姿／そう付けた理由／1点上げる一歩／例外（うまくいっている時） | 2026-11-28 |
| Q4 | 0001 原則の適用範囲 | 「IBIS で表せる議論構造」に明確化し、枠シートを独立 stream で持つことを承認。0001 への逆リンクは 0001 の次回改訂時に回す | 2026-11-29 |
| Q5 | 有効化の単位 | セッションごとに録音開始 UI で選ぶ（既定 OFF）。全体スイッチは設けない | 2026-11-29 |

## 選択肢

### A. 議論グラフからの射影

- 仕組み: グラフのノード・エッジ・根拠（`graph_grounds` で発話を有界取得できる）から枠を導出する。
- 良い点: 0001 の原則に完全準拠する。抽出 stream を増やさない。
- 悪い点: IBIS ノードは scaling の数値を状態として持たない。数値の復元には発話原文の再読解が必要で、結局発話を読むことになる。精度と実装の両面で回り道になる。

### A2. graph 増分呼び出しへの相乗り

- 仕組み: 0001 の増分抽出と同じ LLM 呼び出しの中で slot ops も返させ、枠を更新する。LLM 呼び出し数は増えない。
- 良い点: 追加費用なし。単一 stream で 0001 の懸念（食い違い・費用増）に沿う。
- 悪い点: core 変更（`discussion-graph` のプロンプト・解析・検証・保存）と 0001 改訂が必要で、コア PR → タグ → アプリ PR の順序になる。graph 抽出の失敗と運命を共にする。将来の移行先として記録し、初版では採らない。

### A3. nodes＋grounds から変更時のみ導出

- 仕組み: グラフに変更があったときだけ nodes＋grounds を入力に小さな LLM 呼び出しで枠を導出する。
- 良い点: 入力が小さい。グラフが安定している間は呼ばない。
- 悪い点: 別途 LLM 呼び出しは必要。graph OFF では枠も使えない。数値復元は結局発話が必要（A と同じ）。

### B. 発話 DB からの独立抽出 stream（推奨）

- 仕組み: 0001 と同じ platform パターン（DB カーソル取り込み、`complete()`、`LlmFactory`、同一 DB ファイル＋別接続、0004 アダプタ描画）に乗り、抽出だけ独立 stream で行う。新 crate の純粋ロジック＋`framework_consumer.rs` が確定行を取り込み、`complete()` で枠 patch を得て、表とマップに表示する。
- 良い点: 枠に必要な情報（数値・理由・例外）を直接取れる。1 回の入力は有界で、費用は会議の長さに比例する。アプリ完結で core 変更・タグ待ちなし。graph の成否と独立。
- 悪い点: LLM stream が 1 本増え、費用が積み増しになる（Q4 で承認済み）。枠とグラフの間で内容が食い違う可能性がある。

### C. Rhai プラグイン

- 仕組み: `scaling.rhai` が発話を集めて `ai_summarize` で抽出し、イベントに publish する。
- 捨てた理由: 0001 が同型の選択肢 B を捨てた理由（Scope での状態管理、検証ロジックの書きにくさ、hook 制約）がそのまま当てはまる。加えてプラグイン配布が未整備（bundle に含める手順がなく、`.github/` に言及なし。core docs にはインストールディレクトリ同梱の想定記述はある）。

## 決定

B を選ぶ。Q4 の承認のもと、0001 原則の適用範囲を「IBIS で表せる議論構造」とし、coaching の数値・状態は独立 stream で持つ。A／A3 は数値復元に難があり、A2 は将来の移行先として残す（枠の仕様が安定したら相乗りで費用削減を検討する）。

B の具体化：

- 枠定義：5 スロット固定キー — `current`（現在値）、`goal`（目標値とありたい姿）、`reasons`（そう付けた理由）、`one_step`（1点上げる一歩）、`exceptions`（例外・うまくいっている時）。空は `""`。
- 取り込み：自前接続で `SELECT ... FROM transcript_segments WHERE session_id = ? AND is_final = 1 AND id > ? ORDER BY id` を直接読む（SessionStore 公開 API には `id` がないため）。0001 §1 と同じカーソル方式で、イベントは起床合図にだけ使う。`Lagged` の特別扱いは要らない。並びは `row_id` 順。会議後の再文字起こし行の取り込みは v1 の範囲外（有効化フラグがメモリ上のため。将来は行の有無で再実行する）。core スキーマへの結合は往復テストで守る（0001 と同じ。SessionStore 書き込み→枠読みの一致をテストする）。
- 入出力：`complete()` を使う。system＝枠定義＋現在の枠＋patch 指示、user＝未処理カーソル以降の新規確定行（24,000 字上限に収まる範囲で古い方から。話者ラベルは `summary_consumer.rs` と同じ導出を使い、coachee 側＝コーチングを受ける側の発言を主として抽出する。どちらが coachee かの指定は設けない）。出力はスロットごとの patch ops（`set`／`keep`）。規則：非空スロットのクリアは不可（`clear` op なし。v1）。`set` の非空→非空の上書きは可（訂正経路）。検証に落ちた ops は捨て、枠は不変にする。
- LLM 経路：`LlmFactory` に `framework()` を足す。`graph()` に倣い `Backend`／`DisabledReason` を返す（codex 拒否・`Platform` ゲート含む。`graph_model` 相当の上書きはなし）。`ScriptedLlm` を壊さないよう default メソッド（`Disabled` を返す）とする。v1 の scripted Windows E2E では枠は対象外とする。プロバイダは要約と同じ設定。
- 有効化：録音開始 UI でセッションごとに選ぶ（既定 OFF、Q5）。制御ソケット／CLI 経由の開始では指定手段なし・既定 OFF（v1）。フラグは録音中メモリ保持し、停止後の最終更新まで使う。有効化時に空枠（`rev` 0）を行として作り、履歴表示は行の有無で判定する（抽出が一度も成功しなくても有効だったことが分かる。`enabled` 列は設けない）。開始 UI と設定画面の説明文に「coachee の同意を得て有効化すること」を明記する。
- トリガー：自動＝「未処理あり」かつ「新規 6 件以上 OR 前回発火から 120 秒」の両立で発火（机上値、定数化して調整可能。graph の 6 件 OR 45s と同形。件数は 0001 実測との整合と費用抑制のため graph と同じ 6 とする）。評価は確定受信時とタイマー発火時に行う。debounce はアプリ側で実装し、既知の早期発火 race（core `hint_debounce.rs`）と同等の注意が必要。手動＝ボタン。
- 終了時更新：`session.stopped` 受信後に未処理残があれば最終 1 回の抽出を行う（0001 §P(2) と整合）。停止後は `complete()` の timeout で打ち切る。
- 並行性：自動・手動・終了時はセッションごとに単一 executor で直列化する（0001 N3 パターン）。適用時は `rev` 比較し、古い完了で新しい枠を上書きしない。
- 表示：同一バッファを表（Dioxus ネイティブ）とマップ（0004 アダプタに `root`＋5 枠の `children` を投げる）で表示する。空枠は「—」。機能全体が Windows のみ（文字起こしが Windows のみのため）。起動条件を満たさない環境では枠 UI を出さず理由を表示する。
- 保存：同一 DB ファイルに `framework_sheets` 表（`session_id` 主キー、`sheet_json`、`rev`、`updated_at`、`provider_model`）を足し、アプリ側で 3 本目の接続（SessionStore・GraphStore に次ぐ）を `session_store::open_with_pragmas` で開く。0001 §P の safeguard を移植する（`BEGIN IMMEDIATE`、1 トランザクション 1 upsert、LLM 呼び出し・JSON 解析はトランザクション外、録音・graph 側が待ってから成功するテスト）。自前接続での読みは録音の Mutex を取らない。`framework-sheet` は `rusqlite` 0.43（features `bundled`、`fallible_uint`。core と同版）と `session-store`（`open_with_pragmas` と往復テスト用）に依存する。将来の移行先として session-store 組み込み（core PR）を記録する。
- 設定：`AppSettings.framework_batch_utterances`（既定 6）、`AppSettings.framework_batch_seconds`（既定 120）。graph の同名設定にならう。ON／OFF は per-session のため全体スイッチは設けない。
- 遅延目標：更新処理はバックグラウンド非同期で、UI・録音をブロックしない。トリガー→表示は LLM 往復依存（数秒〜十数秒想定 *(未確認)*）。CLI 経路は lean でも約 650 トークン上乗せ（0001 §2）。
- 失敗時：枠は前回値を保持する（消さない）。検証失敗・LLM 失敗時はエラー表示し、次回トリガーで再試行する。録音・文字起こし・要約・グラフに影響しない。本文は DB のみに保存し、ログには出さない（0001 §1 と同じ）。

## 計測（spike）

実 LLM での実測は未実施。手元に LLM がない（ollama バイナリなし、`localhost:11434` は別サーバの応答のため使用不可）。実測は実装タスク 4 で owner 実機にて行う。

入力文字数は合成 20 ターン＋枠定義 system で実測 1,155 字（内訳 user 857 字・system 298 字。合成 20 ターン平均 43 字／ターン）。実発話は長いため上限 ~4,000 字と仮定する（根拠なし、タスク 4 で実測）。24,000 字上限に十分収まる。

机上見積もり（費用）：Sonnet 4.5 料金 $3/$15 per MTok（出典：[Anthropic 公式 List Prices（2026-06-29）](https://www-cdn.anthropic.com/files/4zrzovbb/website/53da0764b66f75f6cc5521ed77e3e6426f144989.pdf)。ただしモデルは利用者の要約モデルに従う）。1token≒1–2 字と仮定すると *(未確認)* 入力 0.6k–4k tokens → $0.002–0.012、出力 ~0.3k tokens → ~$0.005。合計 ≒$0.006–0.017／回。更新回数は 0001 実測（6 件区切りで約 110 回／時）から約 100 回／時と見積もる *(未確認。枠の窓は 6 件 OR 120 秒で graph と同形のため)* → ≒$0.6–1.7／時。graph との合算で約 210 回／時。費用合算の実測はタスク 4 で行う。

トークン換算・抽出精度（patch 遵守率）・遅延は机上 *(未確認)*。実装後に実測して本 ADR を更新する。

## 影響

- 公開 API・イベント・設定・保存形式の変化：新規 broker subject なし（consumer 内完結、UI は共有バッファ経由）。新 crate `framework-sheet`（純粋ロジック＋SQL。`discussion-diagram` にならい Linux でテストし、`app-build.yml` の linux ジョブに足す）。`AppSettings` に 2 フィールド追加（`Option`＋`serde(default)` で後方互換）。DB に `framework_sheets` 表を追加（`IF NOT EXISTS`、移行不要）。SessionStore・core の変更なし。
- プライバシー：外部送信先は要約と同一（選択中の provider）。送信内容は文字起こし抜粋＋枠状態。保存はローカルのみ。RAG は使わない。送信は録音中の反復送信になるため、開始 UI と設定画面に説明文（coachee 同意の注意含む）を付ける＋既定 OFF（Q5）で対応する。
- 失敗したときの挙動：枠は前回値を保持、エラー表示、次回再試行。録音は止めない。
- 未確認の前提 *(未確認)*：トークン数・費用・遅延・抽出精度。0005 は PR #39（`feat/decision-history`、OPEN）で使用中のため 0008 採番を維持する。0003 は全ブランチに形跡なし（理由不明。予約が判明したら改番する）。

## 実装の分割

| 順 | repo | タスク | 依存 | 受け入れ条件 |
| --- | --- | --- | --- | --- |
| 1 | app | 新 crate `framework-sheet`：枠モデル＋プロンプト組み立て＋patch 検証／適用＋SQL（取り込みクエリ・upsert・往復テスト）。触るファイル：`apps/framework-sheet/` 新規、workspace `Cargo.toml`、`.github/workflows/app-build.yml`（linux ジョブ） | — | 単体テスト（正常・空枠・不正 JSON・非空クリアの拒否・非空→非空の訂正・未知キー無視・往復一致）＋変異 1 件。`cargo test -p framework-sheet` が Linux で緑 |
| 2 | app | `FrameworkConsumer`（DB 取り込み・debounce・`complete()`・保存・手動更新・単一 executor・rev 比較）＋`LlmFactory::framework()`（触るファイル：`framework_consumer.rs` 新規、`llm_factory.rs`、`actions.rs`、`app_state.rs`、`app_settings.rs`、`main.rs`、`control_server.rs` のテスト。`ScriptedLlm` は default メソッドのため触らない） | 1 | fake backend でのテスト（自動／手動／終了時／失敗時保持・単一 executor・rev 比較・`ProductionLlm` が backend を返すこと）＋変異 1 件。CI で緑。録音開始に触るため PR 本文に「実機確認が必要」 |
| 3 | app | UI（開始 UI の per-session トグル＋表＋0004 アダプタ経由マップ＋更新ボタン＋設定説明文） | 2 | CI 3 ジョブ緑＋owner 実機確認（録音中の表示更新、Windows） |
| 4 | app | 実測（トークン・費用・遅延・精度、グラフとの合算含む）と本 ADR の更新 | 3 | 合成＋実セッションでの計測値を ADR に反映。実セッション計測は集計値のみ記録し、本文・ログを残さない。費用は owner の provider 設定で発生するため実施前に確認 |

## 改訂履歴

| 版 | 内容 |
| --- | --- |
| r1 | 初版（Proposed）。古い checkout 由来の旧 0001 草案（Opus レビュー M1–M4／m1–m6 反映済み）を `origin/main` に整合させ 0008 に改番。 |
| r2 | Opus round 1（M1–M5／m1–m8）反映。OR トリガー、slot patch、Windows 限定、A2／A3 追加、per-session 有効化（Q5）、新 crate、3 本目接続の safeguard、公式料金出典、算術訂正、Q4 承認。 |
| r3 | Opus round 2（M-A／M-B／m-A–m-E）反映。自前接続での `id` カーソル読み＋往復テスト、窓 6 件 OR 120 秒・約 100 回／時・約 $1／時、設定 2 件、クリア不可規則、E2E 対象外の明記、タスク 1 の関係ファイル追加。 |
| r4 | Opus round 3（n1–n3）反映。再文字起こしの範囲外化、`rev` 0 の空枠作成、依存の確定。 |
