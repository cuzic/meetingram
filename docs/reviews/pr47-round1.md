# PR #47 レビュー（round 1）

対象: cuzic/meetingram feat/conflict-cloud-ui @ be0d097225b6de75192f41e8bebc2ef3fd54fd93

## 結論（先に）
converged: **yes**。Issue #46 の「やること」はすべて入っています。録音を止める経路、本文や `uid` のログ出力、§8 の操作の競合は見つかりませんでした。
Minor は 4 件です。
- renderer の幅を広げる再描画は仕様の外です。安くて契約も変えていませんが、ADR 0006 §6 に書き残すべき判断です（Claude が書く）。
- その再描画を確かめるテストがありません。
- 送信の注意の文言が、実際に送るもの（ADR §4 の入力）より狭く書かれています。
- 30 秒ごとの `analysis_ready` が、CLI のプロバイダでは毎回 `--version` のプロセスを起動します。

## 前ラウンドの解消状況（pr45-round1）
- m1（長い英数字の並びで `render_failed`）: 解消。
  - 図を描けなくても、表と §8 の操作は出ます（`opened_view` が `show_table` と `show_operations` を常に true にし、画面は `Drawing::Failed` のとき「図を描き直す」を出す）。
  - 幅の再描画で、英数字と URL は 116 単位まで描けます。手元の headless Chromium で、全 5 箱と前提 8 件に 116 単位の URL を入れた図が幅 3000 で描けました。WebView2 でも、E2E の `cloud_long_run_width=3000` が出ています。
  - 空白の無いカタカナが約 70 文字を超えるものは直りません（タスク 4。PR の Open question 2）。
- m2（ゲートが codex CLI を反映しない）: 解消。`analysis_ready` は `analysis_gate` の後に `backend()` を組み立て、録音の開始時と同じ理由を返します（テスト `analysis_is_not_ready_when_the_backend_cannot_be_built`）。
- n1（fixture）: 解消。`rendered-cloud-8.svg` と `rendered-cloud-long.svg` を足し、許可リストのテストを追加しています。
- n2（map で `root` が無いと `render_failed`）: 未対応。nit のため follow-up のままで構いません。

## 確かめたこと
- CI（be0d097）: linux、Windows・macOS の build、e2e-windows がすべて pass。
- E2E のログ（run 46281239175）:
  - `conflict-cloud-candidates`・`conflict-cloud`・`conflict-cloud-table`・`saved-conflict-cloud`・`grounded-conflict-cloud`・`ungrounded-conflict-cloud` がすべて `result="ok"`。
  - `conflict cloud saved ... dropped=0 downgraded=0`、`drawn marks=8`、`table to_check=4 rows=5` が出ています。
  - `conflict cloud edit ... operation="ground"` と `operation="unground"` は、操作の種類だけを出しています。
  - 「印が 1 つ減る・戻る」は、ツアーのコードの待ち条件で判定しています（付けると `now + 1 == before && left + 1 == guesses && grounded == 1`、外すと `now == before && grounded == 0`）。ログに数は出ませんが、満たさなければ step が失敗します。
- ログ:
  - `conflict_cloud_view.rs` は何もログに出しません。
  - `e2e_tour` は `cfg(all(windows, feature = "e2e-scripted"))` の中だけで、製品のビルドには入りません。ツアーが出すのは件数と幅だけです。
- 録音:
  - 画面の 250 ms ごとのポーリングで呼ぶのは、`status()`（sessions の同期ロック、短時間）・`analysis_running()`・`analysis_gate()`（設定の clone）だけです。
  - `load_all` は `(rev, generation)` が変わったときだけ `db()` 経由で読みます。`SessionStore` と実行ロックは取りません。
  - 作成・削除・操作は `tokio::spawn` で動き、画面を離れても分析は捨てられません。
- §8:
  - 付ける・外すは、開いている行の `(created_at, revision)` を渡します。結果にかかわらず行を読み直し、`Changed` と `Missing` は固定文で出します。
  - 作り直しの確認は「図を作り直すと、いまの図を置き換えます。人が付けた根拠は消えます。」です。
  - 再構築（世代の変化）では選択と開いた図を捨てます。
- 「入力のほかの発言から選ぶ」に上限がない点: `input_uids` は 24,000 文字以内の入力に載った発話だけです（1 件 200 文字まで）。件数は数百を超えず、手元に表示するだけで外へは送らないので、性能と個人データの面で問題ありません。
- renderer の再描画のコストを、headless Chromium（Linux、playwright で計測）で測りました。
  - 普通の 8 前提の図は 7〜10 ms で、幅は 940 のままです。
  - 全要素に 116 単位の URL を入れた図は 14 ms（4 段目の 3000 で描けた）です。
  - 4 回とも失敗するカタカナ 90 文字の図は 12〜26 ms です。
  - どの場合も long task は 0 件でした。画面を固めるおそれはありません。
  - map は `build(CLOUD_WIDTHS[0])` で幅の引数を無視し、再描画のループは `cleanCloud` のときだけ回るので、影響を受けません。
  - 入力の検査、失敗コード、1 MiB の上限、例外の握り方は変わっていません。
- `renderer.js` を手元で再生成し、差分なし。
- Linux のテスト: discussion-diagram 27 件と e2e-scripted 6 件が pass。
- 変異（panel.rs。すべて元に戻した）:
  - ほかの発言から `related` を除かない → `other_utterances_leave_out_the_related_ones` が落ちる
  - 推測を下に並べる → 2 件落ちる
  - 撤回された案を生きているとする → `a_subject_is_gone_when_the_issue_or_a_position_is_not_alive` が落ちる
  - 作成中を無視する → `the_create_button_says_why_it_is_disabled` が落ちる
  - `guess_counts` で前提を数えない → 2 件落ちる

## Findings

### m1（Minor）: cloud の幅を広げて描き直す処理は仕様の外で、ADR に書かれていない
- 根拠:
  - Issue #46 は `diagram-renderer/` に触れてよいのを「`maxNodeW` を試すときだけ」とし、「直らなければ Open questions に書き、svg-diagram への依頼はタスク 4」としていました。
  - PR は `CLOUD_WIDTHS = [940, 1400, 2000, 3000]` の自動再描画を入れています（`renderer.ts` 40 行と 124–130 行）。
  - 契約（入力・出力の形・失敗コード）は変わらず、コストも 4 回で 30 ms 未満、map にも影響しないことは上で確かめました。ただ、出力の幅が最大 3000 px まで変わることと、描画を最大 4 回試すことは、アダプターの振る舞いの新しい決定です。ADR 0006 §6 は「ADR 0004 のまま」としか書いていません。
- 修正案: 実装はこのまま受け入れます。Claude が ADR 0006 §6 に改訂（r7）を足し、「cloud は verdict のエラーのとき幅を 940→1400→2000→3000 で描き直す。map は対象外。タスク 4 で長い語の折り返しが入れば外す」と書きます。Codex の修正は要りません。

### m2（Minor）: 幅の再描画を確かめるテストが無い
- 根拠:
  - `rendered-cloud-long.svg` のテストは、許可リストを通るかだけを見ています。
  - E2E の `longRun()` は、失敗すると `0` を返します。ツアーはそれをログに出すだけで、判定していません（`e2e_tour.rs` の `cloud_long_run_width`）。
  - 再描画のループを消しても、Linux・Windows・macOS・e2e-windows のどれも落ちません。
- 修正案: ツアーで `long_run_width > 940` を確かめます（0 か 940 なら step を失敗にする）。

### m3（Minor）: 送信の注意の文言が、実際に送るものより狭い
- 根拠:
  - 画面の文言は「作るときだけ、その問いに関わる発言を要約と同じ要約先に送ります」です（`conflict_cloud_view.rs` 517 行）。
  - ADR 0006 §4 の入力には、発言（根拠の発話の本文と話者ラベル）のほかに、次のものが入ります。
    - 問い・2 つの案・賛否の理由（2 段まで）・決定・行動の本文
    - **その問いと関係しない、同じ会議のほかの議題の本文**（最大 5 件、各 60 文字）
- 修正案: 次のような文言にします。「作るときだけ、この問いと案・賛否・決定の内容、会議のほかの議題名（最大 5 件）、それらの根拠の発言（話者名を含む）を、議論グラフと同じ要約先に送ります」。

### m4（Minor）: `analysis_ready` の 30 秒ごとの確認が、CLI のプロバイダでは毎回プロセスを起動する
- 根拠:
  - `analysis_ready` → `backend()` → `ProductionLlm::graph` は、キーリングを 2 回読みます。CLI のプロバイダなら、さらに `cli.is_available()` を呼びます。
  - `is_available()` はコア v0.16.0 の `cli_backend.rs` 174–191 行で、`claude --version` を起動して終わるまで待ちます。
  - 対立解消図のタブを開いている間、録音中でも 30 秒ごとに Node の CLI が 1 回起動します。録音の経路は止めません（別のプロセスで、await は非同期）。
  - Open question 7 の前提「キーリングの読み出しが軽い」は、この起動を見落としています。
- 修正案: 再確認は「画面を開いたとき・作成の失敗の後・設定の変更時」だけにします。周期で確認するなら、キーリングだけを見る軽い判定（プロバイダが graph に対応しているか）にとどめ、`is_available` は作成の時に任せます。

### n1（nit）: `panel::other_utterances` の doc と実装が合わない
- 根拠: doc は「すでに根拠になっている発話を除く」と書いていますが、実装は `related` を除いています。推測の要素は `grounds` を持たないので、挙動は正しいです。
- 修正案: doc を「`related` に出したものを除く」に直します。

### n2（nit）: renderer のコメントの出典
- 根拠: `renderer.ts` のコメントは「ADR 0006 round 1 m1」ですが、実際の出典は PR #45 のレビューの m1 です。
- 修正案: 「PR #45 review m1」と書きます。

### n3（nit）: cloud の描画失敗の文言が map のもの
- 根拠: cloud の `render_failed` は `render()` の共通の分岐で「議論を図解できませんでした」になります。画面には「図を描けませんでした（議論を図解できませんでした）」と出ます。
- 修正案: cloud の側で、括弧の中を出さないか、文言を「対立解消図」に合わせます。

## Open question 1（workflow の 1 行）
これは Claude（`workflow` の権限）が別の PR で足します。`.github/workflows/windows-e2e.yml` の `upload-artifact` の `path:` で、`discussion-map.svg` の行（139 行目）の下に次の行を足します。

```yaml
            ${{ runner.temp }}/e2e-windows-recording/conflict-cloud.svg
```

## 判定
converged: yes（Blocker 0 / Major 0 / Minor 4 / nit 3）
