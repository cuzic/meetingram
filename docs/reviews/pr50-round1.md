# PR #50 レビュー（round 1）

対象: meetingram deps/svg-diagram-0.10.1 @ 52bfe807ef1607ce41dc3654922016807e5dce2f

## 結論（先に）
svg-diagram v0.10.1 への更新と、cloud の幅の描き直しの廃止は、ADR 0006 §6 r8 のとおり。CI の 4 ジョブがすべて通り、Windows の E2E でも長い語の cloud が 940 px で描けた。converged: yes。

## 確かめたこと
- `renderer.js` は v0.10.1 の lock から `npm ci && npm run build` で作り直すとバイト単位で一致する。lock の integrity は v0.10.1 のリリース資産。
- svg-diagram d34ef35（v0.10.1 の中身）で、アプリと同じ組み方（幅 940、maxNodeW 240、wrap 'bunsetsu-soft'）の長いカタカナ・URL の 3 例が verdict.ok。v0.10.0 では 3 例とも失敗。
- Windows の E2E（run 46315322743）のログに `cloud_long_run_width=940`、`cloud_long_run_warning=false`。v0.10.0 に戻すと描画が失敗して 0 になり、`diagram_long_run_failed` で落ちる。
- 地図は `build(940)` でも幅の引数を使わないので、議論マップの出力は変わらない。fixture は cloud-long だけが変わった（3000 → 940）。

## Findings
### n1（nit）: 警告を必須にしていない
- 根拠: ラテン文字の URL では WebView2 でも警告が出なかった。必須にすると、正しく描けた場合でもツアーが落ちる。
- 修正案: 今のまま（ログに出すだけ）。

## 判定
converged: yes（Blocker 0 / Major 0 / Minor 0 / nit 1）
