# ADR 0008 レビュー（round 2）

対象: meetingram docs/adr-0008-scaling-sheet @ 030c033（r2）

レビュアー: Opus（herdr-cocla `adr0008-review`、job `01a22949-a31b-7fc9-b9e4-d251c01e3c14`、read-only）

## 結論（先に）

round 1 の 13 件中 10 件が解消、3 件が部分解消。新規 Major 2 件（`id` カーソルと SessionStore API の不整合、呼び出し頻度と 0001 実測の矛盾）がある。converged: no。

## 前ラウンドの解消状況

- M1 解消：OR トリガー（3 件 OR 120 秒）になった。
- M2 解消：patch ops＋未処理カーソルになった。
- M3 解消：Windows 限定と Platform ゲートが明記された。
- M4 解消：A2／A3 が追加され、Q4 の owner 承認が付いた。
- M5 部分解消：Q5 の per-session 化は済み。合算見積もりが過小（新規 M-B）。
- m1 部分解消：safeguard は移植済み。読み経路が `id` に対応しない（新規 M-A）。
- m2 解消：新 crate＋関係ファイル追加。CI ファイルの記載漏れあり（新規 m-E）。
- m3 解消：`graph()` 倣い＋default メソッドが明記された。
- m4 部分解消：公式出典・算術は訂正済み。頻度の前提が 0001 と矛盾（新規 M-B）。
- m5／m6／m7／m8 解消。

## Findings

### M-A（Major）: `id` カーソルは `list_transcript_segments` では組めない

- 根拠: `TranscriptSegment` に `id` がなく（core v0.14.0 `store.rs:27-41`）、同 API は全行を録音の Mutex 下で読む（`:729-740`）。毎回全行読み直しになり、「core 変更なし」と矛盾する。
- 修正案: 自前接続での直接読み（往復テスト付き）にする。

### M-B（Major）: 呼び出し頻度の見積もりが 0001 実測と矛盾する

- 根拠: 0001 は 6 件区切りで約 110 回／時（`:463`）。3 件区切りなら約 2 倍の 150–220 回／時になるはずで、30–50 回／時は過小。
- 修正案: 窓を 6 件に上げるか、0001 の率から見積もり直す。

### m-A（Minor）: `framework_debounce_seconds` が取り残された

- 根拠: トリガーが OR 条件に変わり、30 秒の項はもうない。
- 修正案: graph にならう 2 設定にする。

### m-B（Minor）: per-session トグルの他経路と永続化が未定義

- 根拠: 制御ソケット経由の開始での既定と、フラグの置き場がない。
- 修正案: 他経路は既定 OFF、行の有無で履歴判定と定義する。

### m-C（Minor）: 「根拠がある場合のみ」に検証可能な定義がない

- 根拠: patch 形式に根拠の置き場がなく、テストは一律拒否を示唆する。
- 修正案: 一律拒否を明記するか、`clear` op を足す。

### m-D（Minor）: scripted E2E の対象外化が暗黙

- 根拠: default `Disabled` で枠が E2E 対象外になることの明記と、`ProductionLlm` が backend を返すテストがない。
- 修正案: 明記とテスト追加。

### m-E（Minor）: タスク 1 の関係ファイル漏れ

- 根拠: workspace `Cargo.toml` と `app-build.yml` が触るファイルにない。
- 修正案: 追加する。

## 判定

converged: no（Blocker 0 / Major 2 / Minor 5 / nit 0）
