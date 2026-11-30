# ADR 0008 レビュー（round 4）

対象: meetingram docs/adr-0008-scaling-sheet @ 484a627710c838c7b6fee81ac90af3410344f819

## 結論（先に）
round 1〜3 の指摘は反映されている。ただ、この ADR は main の 50d97e3（PR #43 のマージ）を起点に書かれていて、その後に main に入った ADR 0006 の実装（アダプターの `version: 2`）を踏まえていない。そのまま実装すると、マップの描画が `invalid_input` で必ず失敗する。また、数値をすべて実装の後（タスク 4）に回していて、やめる・作り直す判断の基準が無い。converged: no。

## 前ラウンドの解消状況
- round 1〜3 の M・m・n: ADR の本文と改訂履歴 r2〜r4 で反映を確かめた（再指摘なし）。

## Findings

### M1（Major）: 描画アダプターの契約が古い（`version: 1`）
- 根拠: 背景（14 行）は「入力は `version: 1` と `root: {label, sub?, children?}`」とし、決定の表示（82 行）は「0004 アダプタに `root`＋5 枠の `children` を投げる」としている。main のアダプター（`apps/desktop/diagram-renderer/renderer.ts`、PR #45 で ADR 0006 §6 に合わせた）は `{ version: 2, kind: 'map' | 'cloud', … }` だけを受け、`version: 1` は `invalid_input` で拒む。`root` が無い map も `invalid_input`（PR #45 の n2）。
- 修正案: 背景と §表示を `{ version: 2, kind: 'map', root }` に直し、ADR 0006 §6 を関連に足す。枠の文が長いとき（理由・例外は長くなりやすい）の扱い（`sub` への寄せ方か、切り詰めの長さ）も書く。

### M2（Major）: 数値の計測が実装の後で、やめる基準が無い
- 根拠: §計測は「手元に LLM がない」ので実測せず、トークン・費用・遅延・抽出の精度をすべてタスク 4（UI まで作った後）に回している。design の手順では、数値は ADR を Accepted にする前に spike か出典で取る。この環境では `claude` CLI が使え、ADR 0006 の spike（`spike/conflict-cloud` の `--backend claude`）は合成会議で実 LLM を約 600 回呼んで計測している。タスク 4 の受け入れ条件は「計測値を ADR に反映」だけで、精度が低かったときに A2・A3 に替える、プロンプトを直す、やめる、のどれにするかの基準が無い。
- 修正案: タスク 1 の前に spike を足す（合成の 1on1 で、patch の守られ方、5 枠ごとの正しさ、1 回の遅延 p95、1 時間あたりの回数）。基準（例: 各枠の正しさ 80% 以上、p95 60 秒以下）を先に書き、満たさなければ設計を見直す、と ADR に書く。

### m1（Minor）: 取り込みの SQL が再文字起こしの行を混ぜる
- 根拠: §取り込みの SQL は `is_final = 1 AND id > ?` だけ。`transcript_segments` には `is_retranscribed` 列があり（core v0.16.0 `session-store/src/schema.rs:107`）、再文字起こしの行も `is_final = 1` で、`id` は後ろ、時刻は前になる。議論グラフは、再文字起こしの行を普通の行と同じ回に混ぜない（`graph_consumer.rs` の `extract` の `take_while(… is_retranscribed …)`）。「範囲外」と書いても、SQL は止めていない。
- 修正案: `AND is_retranscribed = 0` を足し、往復テストに再文字起こしの行を 1 行入れる。

### m2（Minor）: 描画が同時に 1 つだけであることに触れていない
- 根拠: アダプターは同時に 1 つしか描かず、2 つ目は `busy` を返す（`renderer.ts` の `active`）。アプリはそれを「前の描画が終わるまでお待ちください」のエラーにする（`discussion_diagram_view.rs` 67 行）。枠のマップは録音中に自動で描き直すので、議論マップや対立解消図の描画と重なると、どちらかがエラーになる。
- 修正案: 枠のマップをいつ描くか（自動か、画面を開いたときか）を書き、`busy` なら少し置いてやり直す、か、アプリ側で描画を 1 本の列に並べる、と決める。

### m3（Minor）: coachee の見分け方を LLM 任せにしている
- 根拠: 「coachee 側を主として抽出する。どちらが coachee かの指定は設けない」。話者ラベルはトラックで「自分」「相手」になる（`transcript.rs` の `track_label`）。対面の 1on1 では両方が「自分」のトラックに入る。コーチ自身の数字（「私なら 7 点」など）が枠に入っても、検査では落とせない。
- 修正案: 既定を「アプリを使う人がコーチ。coachee は『相手』」とし、対面のときの扱いを決めるか、M2 の spike で誤りの割合を測ってから決める。

### m4（Minor）: 参照の版が古い
- 根拠: core の参照が v0.14.0（`summarize/src/lib.rs:243` など）だが、アプリは v0.16.0 を参照している。`graph_consumer.rs:41-42` の窓は今 43〜45 行。費用の出典は Sonnet 4.5 の料金だが、モデルは利用者の設定に従う。
- 修正案: v0.16.0 で行番号を確かめ直す。費用は「選んだモデルの料金 × トークン数」の式にし、例として今の既定のモデルの料金を出典付きで書く。

## 判定
converged: no（Blocker 0 / Major 2 / Minor 4 / nit 0）
