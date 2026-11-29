# ADR 0008 レビュー（round 1）

対象: meetingram docs/adr-0008-scaling-sheet @ b4adbc7（r1）

レビュアー: Opus（herdr-cocla `adr0008-review`、job `01a227da-1eea-7525-b1d0-f689165d5b63`、read-only）

## 結論（先に）

r1 の大枠（独立 stream・`complete()`・0004 アダプタ描画）は妥当だが、トリガー条件・全枠上書き・macOS 可否・0001 との関係・同意の単位に Major が 5 件ある。converged: no。

## 前ラウンドの解消状況

なし（round 1）

## Findings

### M1（Major）: AND トリガーでは話し続けると一度も更新されない

- 根拠: r1「新規 3 件以上 かつ 30 秒沈黙」に対し graph は OR 条件（`graph_consumer.rs:41-42`）。30 秒の沈黙がない 1on1 では停止時まで更新されない。「graph より短い」の記述も誤り。
- 修正案: OR 条件＋最大待ち時間にする。

### M2（Major）: 直近 20 ターンからの全枠再生成は内容を失う（0001 の Y 型）

- 根拠: 0001 §X は差分パッチ、r1 は全体再生成（0001 の Y）。20 ターン以前の内容が空上書きで消える。失敗時保持では防げない。再文字起こし行の特例もない。
- 修正案: slot 単位の patch ops と未処理カーソルにする。

### M3（Major）: macOS では動かないのに「両 OS」と書いている

- 根拠: ライブ文字起こしは Windows のみ（`apps/desktop/Cargo.toml:66-69`、core `app-service` の feature、0001 §背景）。`DisabledReason::Platform` 相当のゲートがない。
- 修正案: Windows 限定を明記し、起動条件ゲートを設ける。

### M4（Major）: 0001 からの分岐の根拠が弱く、強い代替案（A2／A3）が抜けている

- 根拠: `graph_grounds` による有界取得を検討していない。graph 呼び出しへの相乗り（A2、LLM 呼び出し増なし）と nodes＋grounds からの導出（A3）がない。Accepted ADR の原則の適用範囲変更に owner 決定と 0001 への相互参照がない。
- 修正案: A2／A3 を追加評価し、Q4 として owner 承認を取る。

### M5（Major）: 全体 opt-in では同意・費用がセッション単位にならない

- 根拠: 全体 ON で全会議がライブ送信になる。coachee の同意・合算費用（graph 約 110 回／時＋枠）の見積もりがない。モデルは要約モデル従属で Sonnet 前提が崩れうる。
- 修正案: per-session 有効化を Q5 として owner に問う。合算を見積もる。

### m1（Minor）: 3 本目の接続なのに §P の safeguard がない

- 根拠: SessionStore・GraphStore に次ぐ 3 本目。`BEGIN IMMEDIATE`・短 txn・テストの移植がない。`apps/desktop` に `rusqlite` 直接依存がない。
- 修正案: safeguard を移植し、依存と結合の守り方を明記する。

### m2（Minor）: 純粋ロジックの置き場と触るファイルの漏れ

- 根拠: `apps/desktop` 内では CI でのみテストできる（`discussion-diagram` の前例あり）。`main.rs`、`control_server.rs` のテスト、`ScriptedLlm` が漏れている。
- 修正案: 新 crate 化と関係ファイルの追加。

### m3（Minor）: `framework()` の意味が曖昧

- 根拠: codex 拒否・Platform ゲートは `graph()` 経路にだけある。どちらに倣うか不明。
- 修正案: `graph()` 倣い（モデル上書きなし）と明記する。

### m4（Minor）: 数値の根拠・算術

- 根拠: 150 字／ターン無出典、スクラッチ計測が再現不能、料金が三次出典、CLI overhead 無視、算術誤り（$0.15–0.30 は $0.09–0.25 が正しい）。
- 修正案: 公式出典・内訳記載・算術訂正。

### m5（Minor）: 「0005 は空き」は誤り

- 根拠: `docs/adr/0005-decision-history.md` が `origin/feat/decision-history` の PR #39（OPEN）にある。
- 修正案: 0008 採番の根拠を訂正する。

### m6（Minor）: 選択肢 C の棄却理由に事実誤認

- 根拠: core docs にはインストールディレクトリ同梱の想定記述がある。
- 修正案: 記述を訂正する（bundle 未含有は維持）。

### m7（Minor）: 自動・手動・終了時の並行性が未定義

- 根拠: 単一 executor・`rev` 比較・停止後生存の上限がない。
- 修正案: 0001 N3 パターンで定義する。

### m8（Minor）: 話者役割を使っていない

- 根拠: 枠は coachee のものだが `speaker_label` の扱いがない。
- 修正案: プロンプト仕様に話者を含める。

## 判定

converged: no（Blocker 0 / Major 5 / Minor 8 / nit 0）
