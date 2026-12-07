# Kitty Graphics の性能を比較する

**エンコード、端末への転送、実画面の反応を別々に測る。** `ttb bench` はどちらのモードでも同じ決定的な RGBA 2 枚を交互に使います。WebView2 は不要です。実ブラウザの既定経路は全 PNG なので、RGBA の測定値だけでブラウザの FPS や入力遅延は判断しません。

## 1. エンコードだけを測る（端末不要）

`cargo build --release --locked --offline` で Release ビルドします。最適化前後の EXE は別名で保存し、同じマシンで測ってください。次はリポジトリ直下の **cmd.exe** での例です。

```bat
target\before.exe bench --encode-only --pixels 1920x1080 --frames 30 2>target\encode-before.log
target\after.exe  bench --encode-only --pixels 1920x1080 --frames 30 2>target\encode-after.log
```

`before.exe` はベンチが入った時点の基準ビルドです。単独で測るなら `target\release\ttb.exe` を使えます。`--encode-only` は stdout に制御列を出しません。画素生成とログ出力を計測の外に置き、Base64・APC 組み立てと軽量なメモリ上の受け口を含む経過時間 `encode_ms` を記録します。`wire` は生成したグラフィックスのバイト数、`chunks` は APC 数です。

## 2. Rex への転送を測る（専用の可視 Rex ペイン）

別々の実行を **同じ専用テストペインの cmd.exe** で行います。stdout と stdin はコンソールのまま、stderr だけをファイルへ。試験中は入力・リサイズをしません。

```bat
target\before.exe bench --pixels 1920x1080 --frames 30 2>target\rex-before.log
target\after.exe  bench --pixels 1920x1080 --frames 30 2>target\rex-after.log
```

| 指標 | 範囲 |
| --- | --- |
| `write_calls` | 画像アップロード中の実 `WriteFile` 呼び出し数。部分書き込み後の呼び直しも含む。`chunks` と別に記録 |
| `write_ms` | 画像アップロード中の書き込み処理の合計経過時間。ConPTY など下流の待ちを含み得る |
| `send_ms` | エンコード開始から最後の write 完了まで。エンコード・書き込み・途中の入力 poll を含む |
| `ack_ms` | 同じ開始点から一致する OK を解析するまで。**描画完了ではない** |

いずれも画素生成、前後の寸法問い合わせ、位置決めのための制御列は除きます。`send_ms` と `ack_ms` は同じ始点なので足しません。画像 ID の桁数が違うと `wire` にわずかな差が出ます。

## 3. p50/p95 と前後差を集計する

PowerShell で実行します。`-Candidate` を省けば基準値だけを出します。

```powershell
.\scripts\Measure-KittyBench.ps1 -Baseline target\encode-before.log -Candidate target\encode-after.log -Warmup 2 |
  Select-Object metric,percentile,baseline,candidate,change_pct,samples_per_build | Format-Table

.\scripts\Measure-KittyBench.ps1 -Baseline target\rex-before.log -Candidate target\rex-after.log -Warmup 2 |
  Export-Csv -NoTypeInformation -NoClobber target\rex-comparison.csv
```

- `change_pct` が負なら候補の値が小さい（基準が 0 なら比較率なし）。p50/p95 は nearest-rank。`-Warmup` は各 run の先頭から除外するフレーム数で、既定は 2。生ログには全フレームが残ります。
- 変更を評価するときは A → B → B → A のように順を変えて複数回走らせ、別々のファイルへ保存します。`-Baseline a1.log,a2.log -Candidate b1.log,b2.log` で、ウォームアップを除いたサンプルをビルドごとにまとめられます。
- 集計はモード、画像寸法、フレーム数、間隔、Rex のペイン寸法・セル寸法の不一致を拒否します。中断やリサイズを含む run、キー注入・リサイズ補正の試験ログも対象外です。Windows / Rex / OpenConsole の版、コミット、フォント、ビルド条件は別途記録してください。

## 同じビルドで APC をまとめる実験

`bench --batch-apcs N`（1–16、既定 1）は、画像ごとに連続する完全な APC をまとめて `WriteFile` に渡します。プロトコル上の APC や Base64 のチャンク境界は変えません。`browse`、`compare`、`scroll` の転送はこのオプションの対象外です。

2026-12-07、Windows 11 build 26300、Core i7-14700F、Rex preview.50 / Server preview.27、MSVC Release。同じ EXE・専用 Rex タブ・80×24 セル（8×16 px/cell）の報告寸法で計測しました。各サイズ・各条件 30 フレーム × 4 ラン。条件の順序を入れ替え、各ランの先頭 2 枚を除外した 112 枚/条件をプールしています。除外前の 960 フレームはすべて一致する OK を受信しました。

| 最大 APC / write | 1080p の write 回数 | 1080p の送信 p50 / p95 (ms) | 128×96 の write 回数 | 128×96 の送信 p50 / p95 (ms) |
| ---: | ---: | ---: | ---: | ---: |
| 1（対照） | 2,700 | 105.343 / 111.302 | 16 | 0.605 / 0.781 |
| 4 | 675 | 72.137 / 81.957 | 4 | 0.417 / **0.549** |
| 8 | 338 | **64.245 / 67.877** | 2 | **0.371** / 0.615 |
| 16 | 169 | 76.438 / 81.958 | 1 | 0.468 / 0.836 |

- **大転送の候補は 8 APC。** 1080p 送信 p95 は約 39% 短縮し、ACK p95 も 111.649 → 68.218 ms。16 APC は書き込み回数をさらに減らしましたが、8 APC より遅くなりました。原因までは分かっていません。
- **小転送の差はサブミリ秒。** 128×96 は wire 約 65.8 KB の合成 RGBA です。4 APC の送信 p95 が最小ですが、絶対差は基準より約 0.23 ms。似た転送量の PNG でも同じ速度になるとは限りません。
- 保持した全サンプルで APC 数はそれぞれ 2,700 / 16 個、wire は画像 ID と配置 ID の桁数分しか変わりません。単体テストで、同じ画像から出るコマンド列がバッチサイズによらずバイト単位で一致することを確認しています。Rex の画素比較・FPS・入力遅延の試験ではありません。

再計測するには、専用 Rex タブの **cmd.exe** で未使用の出力先を指定します。

```bat
scripts\Measure-RexKittyBatch.cmd target\batch-1080 1920x1080
scripts\Measure-RexKittyBatch.cmd target\batch-small 128x96
```

比較スクリプトには `apcs1-r*.log` を基準、評価する条件のログを候補として渡します。各グループ内のバッチサイズは同じでなければなりません。

```powershell
$dir = 'target\batch-1080'
$base = (Get-ChildItem -LiteralPath $dir -Filter 'apcs1-r*.log').FullName
$next = (Get-ChildItem -LiteralPath $dir -Filter 'apcs8-r*.log').FullName
.\scripts\Measure-KittyBench.ps1 -Baseline $base -Candidate $next |
  Export-Csv -NoTypeInformation -NoClobber "$dir\comparison-8.csv"
```

## 実ブラウザでの確認

`ttb browse --trace-frames` は送信したフレームごとに `op=refresh|scroll|resize|redraw|edit`、`kind=png|patch|sixel`、`host_ms`、`send_ms`、`bytes`、`chunks`、`write_calls` を stderr に記録します。`host_ms` はホストへの要求から返答まで、`send_ms` はグラフィックスの組み立て・書き出しに要した時間です。バイト数と回数の対象は画像コマンドのみで、独立した配置・カーソル操作は含めません。未送信の更新や入力からの待ち時間はこれらのログに含まれません。

このログは `Measure-KittyBench.ps1` の対象外です。ブラウザの体感評価には [フォーム入力と表示 FPS の観測手順](browser.md#連続する局所更新の表示-fps) を、同一画素での全転送対差分や静的スクロールには [グラフィックスの検証コマンド](graphics-probes.md#ページサイズでの負荷リサイズ試験) を使います。
