# ADR 0008 レビュー（round 3）

対象: meetingram docs/adr-0008-scaling-sheet @ b22bea2（r3）

レビュアー: Opus（herdr-cocla `adr0008-review`、job `01a2294c-42d2-790a-a34d-455a141a5f58`、read-only）

## 結論（先に）

未解決だった 10 件がすべて解消した。新規は Minor 3 件のみ（いずれも r4 で反映済み）。converged: yes。

## 前ラウンドの解消状況

- M5／m1／m4（round 1 の部分解消）：解消。合算見積もり・自前接続読み・算術が訂正された。
- M-A：解消。自前接続での `id` カーソル読み＋往復テストになった。
- M-B：解消。窓 6 件 OR 120 秒・約 100 回／時・合算約 210 回／時になった。
- m-A：解消。`framework_batch_utterances`（6）／`framework_batch_seconds`（120）になった。
- m-B：解消。他経路は既定 OFF、行の有無で履歴判定と定義された。
- m-C：解消。クリア不可規則と訂正経路が定義された。
- m-D：解消。E2E 対象外の明記と `ProductionLlm` のテストが追加された。
- m-E：解消。タスク 1 の関係ファイルに追加された。

## Findings

### n1（Minor）: 再文字起こし行の取り込み主張とフラグ寿命が矛盾する

- 根拠: 会議後の再文字起こしはフラグ消滅後に起きる（`gap_retranscription.rs:85-91` が graph に通知する形）。r4 で v1 の範囲外とした。
- 修正案: 範囲外化（r4 反映済み）。

### n2（Minor）: 抽出未成功の有効セッションが履歴に出ない

- 根拠: 行なし＝無効の判定では、全失敗のセッションが無効扱いになる。r4 で有効化時に `rev` 0 の空枠を作ることにした。
- 修正案: 空枠の先行作成（r4 反映済み）。

### n3（Minor）: `rusqlite` 依存が条件形になっている

- 根拠: SQL が新 crate にある以上、依存は確定。r4 で `rusqlite` 0.43＋`session-store` を確定依存とした。
- 修正案: 確定依存の明記（r4 反映済み）。

## 判定

converged: yes（Blocker 0 / Major 0 / Minor 3 / nit 0。Minor は r4 で反映済み）
