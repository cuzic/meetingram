# PR #51 レビュー（round 1）

対象: meetingram feat/cloud-inferred-marks @ 3f5f4674ac190852dc2c02e28c90ef4630daf0f8

## 結論（先に）
推測の箱を灰色・破線の枠・「推測」の札で描く変更は、ADR 0006 §6 r9 のとおり。ただ、前提が推測で打ち手が述べられている（人が根拠を付けた）とき、svg-diagram の muted が打ち手の行まで灰色にする。§8 で直した打ち手が、図では推測のように見えたままになる。converged: no。

## Findings

### M1（Major）: 根拠を付けた打ち手が、図では推測のまま灰色になる
- 根拠: `renderer.ts` の `libAssumption` は、`item.inferred` なら `INFERRED_ASSUMPTION`（`tone: 'muted'` と札）を付ける。svg-diagram v0.10.2 の muted は「番号、本文、injection の行、矢印の上の番号」を灰色にする（cuzic/svg-diagram ADR 0087）。人が §8 で打ち手だけに根拠を付けると、前提は `inferred`、打ち手は `stated` になるが、打ち手の行は灰色のまま。ADR 0006 §8 の「直した要素の印を外す」に反する。E2E は前提を選ぶので、この組み合わせを通らない。
- 修正案: 前提が推測で打ち手が述べられているときは、`tone` を付けずに札だけにする（灰色にしない）。前提も打ち手も推測（または打ち手が無い）ときだけ muted と札。前提が述べられていて打ち手が推測なら、今のまま打ち手に「〔推測〕」。4 通りを `renderer.ts` の node テストで確かめ、ADR 0006 r9 の本文にも書く。

### n1（nit）: `project_cloud` の説明文
- 根拠: 「Text is cut to svg-diagram's 120 units, less the 4 …」とあるが、実際に切るのはコアの `CLOUD_TEXT_UNITS`（116）。
- 修正案: 「コアの 116 単位で切る。打ち手に前置きの 4 単位が付いても 120 に収まる」と書く。

## Open questions への答え
- 116 単位のまま: コアは変えない。前置きの 4 単位のために 116 が要る場面が残るので、120 に戻す利点が小さい。
- 札の白い文字の読みやすさ: svg-diagram の判定（コントラストの検査を含む）が ok なので、このまま。owner の実機確認の一覧に足す。

## 判定
converged: no（Blocker 0 / Major 1 / Minor 0 / nit 1）
