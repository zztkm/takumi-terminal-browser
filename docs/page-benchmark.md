# ページ相当フレームの検証（Windows / Rex）

**結論:** この機体で 1920×1080 RGBA を毎回全転送すると、ACK まで中央値 **121.8 ms**。負荷中の既知 ASCII キーは **26/26** 個を順序どおり処理した。一方、ACK が成功しても、転送中にペインが縮めば画像が切れ、広がれば古い枠が残った。サイズを再取得し同じ画像を **put だけ**で再配置すると、両ケースで次フレームを待たずに実画面の寸法が一致した。異なる物理モニター DPI 間の遷移は今回未検証。

## 条件とデータ

2026-12-02（検証機ローカル）。Windows 11 10.0.26300.9974、i7-14700F、RTX 4080 SUPER、Rust 1.100.1 x86_64-pc-windows-msvc、release。**今回は Windows Rex preview.46**、Server preview.25、同梱 OpenConsole 1.25.2609.30003。専用に起動した可視 Rex ウィンドウ内の cmd で実行した。性能試験時は 131×60 セル、11×22 px/cell、GetDpiForWindow=96。stdout はコンソール、stderr だけファイル。ブラウザやスクリーンキャプチャをフレーム生成源としていない。

- [フレーム別ログから抽出した CSV](data/page-frames.csv)（安定サイズ 120 枚＋キー注入時 38 枚）
- [PrintWindow による実画面の観測値](data/page-pixels.jsonl)（リサイズ比較・別フォントサイズ）
- **PASS** は表に記した観測項目についての合格で、将来のすべての端末・負荷についての保証ではない。

## 1. 全画面転送の時間

`bench` は生成済みの不透明 RGBA 2 枚を交互に、同じ Image ID へ `a=T,t=d,f=32` で転送する。各フレームの placement ID で古い ACK と区別。1 チャンク/WriteFile（部分書き込み時は継続）、常に 1 フレームだけが未確認。フレーム間で画素の差分は利用しない。

| 画素 | raw bytes / 枚 | APC チャンク / 枚 | wire bytes / 枚¹ | write 合計 p50 | send p50 / p95 | ACK p50 / p95 |
|---|---:|---:|---:|---:|---:|---:|
| 1280×720 | 3,686,400 | 1,200 | 4,930,858–4,930,859 | 48.3 ms | 56.2 / 66.0 ms | 56.3 / 66.2 ms |
| 1920×1080 | 8,294,400 | 2,700 | 11,094,359–11,094,360 | 105.3 ms | 121.5 / 138.4 ms | 121.8 / 138.7 ms |

¹ 全 APC ヘッダ・ST・Base64 込み、サイズ問い合わせ・位置決め・返信を除く。ID の十進桁数で変動。

- 各解像度 **20 枚 × 3 回**、720p → 1080p の組を 3 回、休止 0。各回の初回も含む 60 枚をプールし nearest-rank で集計。全フレームで一致する OK を取得 (**PASS**)。スナップショット試験・キー注入試験はこの集計に入れていない。
- **write** = 各コンソール write 呼び出しの壁時計時間の和。**send** = 転送開始から最終 write が戻るまで（Base64、APC 組立、入力 poll 等を含む）。**ACK** = 同じ開始点から親が対応する APC 応答を解析するまで。すべて単調時計。同じ始点の send と ACK を加算しない。
- 画素生成、reader 起動、フレーム前後のサイズ取得、任意の休止・再配置は除外。ACK は**描画完了通知ではない**。中央値の逆数は約 17.8 / 8.2 枚/秒だが、これは直列受付の目安であって GUI の表示 FPS ではない。単一機体の短時間試験であり、Windows 一般の性能上限でもない。

## 2. 更新中のキー入力

前回の単発 query は通常キーを消費していた。bench はモードと読者をフレーム間で作り直さず、分割途中の parser も保持する。ヘルパーの受信中に親が転送を続け、8 チャンクごとにノンブロッキングで最大 8 パケットを処理。サイズ応答待ち・ACK 待ち・休止中・最後の 300 ms にも同じ読者を使う。ESC 系列の外の印字 ASCII だけが照合集計の対象。キーログは保存しない。

| 検証 | 刺激 | 結果 |
|---|---|---|
| 負荷中の配送 **PASS** | 1080p × 38 枚、休止 0。`begin` 後、別プロセスから同じ専用ペインへ Rex `send-key` で a–z を 7 群、計 26 キー。すべての送信コマンド成功 | 26/26、欠落 0、重複 0、順序違反 0、余分な印字文字 0。**26 個すべてを転送ループ内で処理**。この回の ACK p50/p95 は 136.1/177.9 ms |
| 計器の負対照 **PASS** | `--expect-keys abc` に対して意図的に `c a a x` を送信 | missing=1、duplicates=1、out_of_order=1、unexpected_printable=1、終了コード 2 |
| 分割・混在の単体テスト **PASS** | 別 placement の ACK、分割 CSI、正しい ACK とキーを混在 | キーと制御列の内容を二重計数せず、別 placement の ACK を採用しない |

`missing` は期待列のうち一度も来なかった文字数。`out_of_order` は最初の到着位置がそれ以前の最大順位より前だった回数。入力の処理時点は分かるが、物理キーボードからのレイテンシは測っていない。**Rex のキー配送経路**の結果であり、IME、修飾キー、キーリピート、任意の貼り付け、実 HID デバイスの無損失を意味しない。休止時しか受け取れなかった場合は `processed_during_send` を見れば区別できる。

## 3. リサイズ・セル寸法・DPI

左上 (1,1) にマゼンタ背景のスペース 1 セル、(2,2) に緑枠のページを置く。配置幅・高さは最新の grid から縦横 2 セルずつ引く。内部は奇数枚目が青、偶数枚目が橙。フレーム前後に Win32 の列行と CSI 14/16/18 t を読み、**列行だけでなく px 値の変化**、および `grid × cell == area` を記録する。`coherent=false` は報告値の変化または不一致で、単独では描画失敗の証拠ではない。問い合わせは原子的スナップショットではない。

### 可視 GUI での比較

1920×1080、6 枚、観測用の間隔 2400 ms。専用 Rex ウィンドウの外寸をフレーム 2 の送信開始後 1720×1370 → 1200×850、フレーム 4 で復元した。前後の列行が異なることは EXE 側でも確認した。観測器は Win32 PrintWindow で**指定した Rex ウィンドウだけ**の実画素を読み、基準セル、そこからのオフセット、枠全体と四辺、内部色を検査する。全デスクトップの記録や原画からの推定ではない。各フレームの完了ログの後、180 ms 以上置いた単発観測である。

| 状態 | 最新 grid、期待枠 px | 修正なしの実画面 | `--repair-resize` の実画面 |
|---|---|---|---|
| 元の寸法 | 131×60、1419×1276 | PASS | PASS |
| 縮小をまたいだフレーム 2 | 84×36、902×748 | **FAIL**。枠の可視範囲 926×783、四辺が揃わずクリップ | **PASS**。902×748、同じ橙フレーム |
| 次のフレーム 3 | 同上 | PASS | PASS |
| 拡大をまたいだフレーム 4 | 131×60、1419×1276 | **FAIL**。902×748 の旧枠のまま | **PASS**。1419×1276、同じ橙フレーム |
| 次のフレーム 5 | 同上 | PASS | PASS |

修正ありでは転送後に新しい整合した寸法が得られた時、**既存の同じ i/p へ一度だけ put** する。縮小/拡大で put は 44/45 bytes、位置決め開始～put ACK は **0.081/0.073 ms**（各 1 標本、再問い合わせ時間は別）。約 11 MB の画像を再送せず直った。なお画像の拡縮と、Web ページを新しい幅で再レイアウトすることは別である。**修正直前のちらつき、連続ドラッグ中の全瞬間の正しさは未測定**。後スナップショット以降に起きた変更は次フレームで扱う。

### DPI に関して言えること・言えないこと

| 条件 | 結果 |
|---|---|
| 同一 DPI でフォントだけ異なる実 GUI | **PASS**。別のテスト GUI を `rex.exe app --new-session --config:font_size=18` で起動（一時 override）。DPI=96 のまま cell=12×25、grid=120×52。マーカー 12×25、offset 12×25、実枠 1416×1250 で一致 |
| 列行不変でセル px だけが変わるサーバ対照 | **PASS（報告と再配置 ACK のみ）**。未所有の専用 Rex block の 80×24 を維持し、`resize` で 12×24 → 16×32 px/cell。3840×2160 転送をまたぎ area=960×576 → 1280×768。Win32 の列行は前後とも同じでも変更を検出し put に OK。**物理 DPI の再現・GUI 描画試験ではない** |
| 実ウィンドウのモニター間 DPI 遷移 | **BLOCKED**。Windows が列挙したディスプレイは 3440×1440 の 1 台のみ。OS の拡大率・レジストリ・Rex の永続設定は変更していない。96→144 DPI 等での合格は主張しない |

## 再現手順

MSVC release で `cargo build --release`。以下は **専用 Rex ペイン内の cmd.exe** の例。stderr をグラフィックスと合流させない。サイズ応答が来ない環境では不明のままエラーで停止する（推定値で図形を合わせない）。

```bat
target\release\kitty-probe bench --pixels 1280x720 --frames 20 2>target\720.log
target\release\kitty-probe bench --pixels 1920x1080 --frames 20 2>target\1080.log
target\release\kitty-probe bench --pixels 1920x1080 --frames 38 --expect-keys abcdefghijklmnopqrstuvwxyz 2>target\keys.log
```

3 本目は別のシェルから `READY` / 最初の `begin` を確認して、**そのテスト専用 session と block の ID を明示**し、終了する前に送る。例（PowerShell）。作業中の他のペインには送らない。

```powershell
foreach ($group in 'abcd','efgh','ijkl','mnop','qrst','uvwx','yz') {
    $keys = ($group.ToCharArray() | ForEach-Object { [string]$_ })
    rex send-key -s $testSession -b $testBlock @keys
    if ($LASTEXITCODE -ne 0) { throw '送信失敗: この試行は無効' }
}
```

リサイズの A/B 比較には 2 つのシェルを使う。

1. 通常サイズ（最大化・最小化でない）の**専用 Rex GUI** を開く。別の PowerShell で下記を実行。PID はこの GUI のものだけを指定し、`NewLog` は未使用の絶対パスまたは repo からのパスにする。指定したウィンドウだけ一時的に縮小し、finally で元の幅・高さに戻す。`Width`/`Height` は元の外寸より小さくする。
2. 40 秒以内にテスト GUI の cmd で下記 bench を起動。フレーム境界・ピクセル観測はスクリプトが同期する。終了後に EXE の `before / after / post_cell` と観測 JSON の `match` を照合する。変更が転送をまたがなければ、その試行を競合の証拠にしない（大きい `--pixels` で再試験）。
3. 新しいログ名で、同じ手順に `--repair-resize` を追加して比較する。

```powershell
.\scripts\Test-RexResize.ps1 -RexPid $testGuiPid -NewLog target\resize-a.log -Width 1200 -Height 850
```

```bat
target\release\kitty-probe bench --pixels 1920x1080 --frames 6 --interval-ms 2400 2>target\resize-a.log
```

**異なる DPI のディスプレイがある場合**は上の自動リサイズを使わず、`--frames 20 --interval-ms 2500 --repair-resize` で起動し、更新中に専用ウィンドウを移動する。移動前後の安定したフレームで、別の PowerShell から `scripts\Measure-RexPage.ps1 -RexPid $testGuiPid -Columns <post_gridの列> -Rows <行>` を実行する。同じ HWND で **dpi 値が実際に変わった**こと、`post_cell` と実測 `marker`、`offset`、`border` の一致を記録する。最後に元のモニターに戻す。スクリプトの DPI awareness は観測側のスレッドだけに設定し復元する。

## ビルドと回帰確認

`cargo fmt --all -- --check`、`cargo check --all-targets`、`cargo clippy --all-targets -- -D warnings`、`cargo test --locked --offline`（17 passed、対話専用 1 ignored）、`cargo build --release --target x86_64-pc-windows-msvc` は **PASS**。`cargo tree` は本体のみ。負荷試験後の同じ Rex コンソールで `query` は OK + DA1、`console` は stdin=01f7 / stdout=0007 への復元を確認した。`live_restore_after_error` も `--ignored --test-threads=1` で別途実行し **PASS**。

## 制限と後続の判断

bench は raw VT 入力、直列 ACK、固定の source pixels、前景独占が前提。各寸法/ACK の期限 5 秒、受信予算全体 1 MiB、run 上限 120 秒（同期 WriteFile 自体が OS 内で停止する場合の強制キャンセルではない）。終了時は自分の ID を削除し、カーソルを表示、alternate screen を抜けてモードを復元する。シェルの文字入力を保持する道具ではない。

今回の結果から、毎回の 1080p 全転送を前提に 30/60 FPS のブラウザを設計すべきではない。変更領域転送との対照試験を行い、[採否を決定した](rendering-decision.md)。入力は一つの連続読者に保ち、キーの一般化（IME/修飾/リピート）と、GUI の実際の表示遅延を別の試験にする。
