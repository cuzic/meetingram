# PR #51 レビュー（round 2）

対象: meetingram feat/cloud-inferred-marks @ 53e8bf83469b07386750120f486a545a6d45f1c6

## 結論（先に）
M1 と n1 は直っている。CI の 4 ジョブがすべて通り、Windows の E2E で推測の札 5 個（`marks=5`）の図が描け、根拠を付けた後の数の減りも通った。converged: yes。

## 前ラウンドの解消状況
- M1: 解消。`libAssumption` が（前提, 打ち手）の 4 通りに分かれ、推測の前提に述べられた打ち手が付くときは札だけで、灰色にしない。fixture に bd（前提は推測、打ち手は述べられた）と cd（両方述べられた）を足し、`pinned_cloud_shows_tags_dashed_frames_and_the_legend` が打ち手 4 行の色と前置きを確かめる。常に muted にする変異でこのテストが落ちることを、実装者が確かめた。
- n1: 解消。`project_cloud` の説明文がコアの 116 単位に合った。

## 確かめたこと
- `renderer.js` は lock から `npm ci && npm run build` でバイト単位で同じになる。
- 4 通りの確かめは fixture 経由で、renderer と fixture を一緒に変えたときに効く（node に DOM が無いため）。PR #50 と同じ形で、受け入れる。

## 判定
converged: yes（Blocker 0 / Major 0 / Minor 0 / nit 0）
