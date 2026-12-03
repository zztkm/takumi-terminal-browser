# 検証記録

このページは Rex の基本動作（preview.44）の初回検証と、[Microsoft Windows Terminal での比較](#windows-terminal-での比較)です。Rex の続編: [ページ相当の解像度、更新中の入力、resize / DPI の実測（preview.46）](page-benchmark.md)。

**判定:** この Windows/Rex の組み合わせでは、ネイティブ EXE から direct 転送、GUI 描画、画像の操作、APC 応答受信まで成立した。App・Server・OpenConsole の版、入力モード、ペインに表示クライアントがいるか、を条件に含む結果である。

## 環境と方法

- 検証機のローカル日付 2026-12-02。Windows 11 x64、`cmd /c ver`: 10.0.26300.9974。
- rustc 1.100.1、cargo 1.100.1、host/target `x86_64-pc-windows-msvc`。新規 Rust プロジェクト。ビルド時・実行時に Unix 環境を要求しない。
- Windows Rex **0.1.1-preview.44**、Rex Server **0.1.0-preview.25**。Rex Server の子に同梱 `Superlogical\Rex\bin\OpenConsole.exe`（1.25.2609.30003）を観測。比較用 `System32\conhost.exe` のファイルバージョンは 10.0.26100.9949。
- 最初のエージェント環境は stdout=pipe、stdin=char でも GetConsoleMode は error 6。Rex の環境変数が存在したが**ここでは画面の合否判定をしていない**。
- `rex new` で作った専用セッションの cmd.exe 内で実行。サーバ側の `rex capture` は文字・SGR の確認に使ったが、画像が収録されなかったので描画の証拠には使っていない。
- 既存 GUI への `session.select` は「Rex is not accepting actions. Turn on Client: Remote Control in its Settings.」で **BLOCKED**。設定変更せず、別途 `rex.exe app --new-session --cwd <repo>` で新しい Windows GUI を起動。その**表示中のペイン**の cmd.exe で release EXE を実行した。`rex block call ... size` でも Windows クライアントが owner と確認。検証用に作成したセッションと GUI のみ終了。

## ビルド・自動試験

| コマンド | 期待・実際の結果 | 判定 |
|---|---|---|
| `cargo fmt --all -- --check` | 差分なし | PASS |
| `cargo check --all-targets` | lib / bin / tests が型検査を通過 | PASS |
| `cargo clippy --all-targets -- -D warnings` | 警告なし | PASS |
| `cargo test` | 14 passed（lib 7、bin 5、CLI 統合 2）、対話コンソール専用 1 ignored | PASS |
| `cargo test --bin kitty-probe live_restore_after_error -- --ignored --test-threads=1` | Rex 内で別途実行、両 SetConsoleMode 後の疑似エラーから**実ハンドルの読み戻し値**が復元、1 passed | PASS |
| `cargo build --release` および `cargo build --release --target x86_64-pc-windows-msvc` | ネイティブ EXE 生成 | PASS |
| `cargo tree` | `kitty-probe v0.1.0` の 1 ノードのみ。Cargo.lock にも外部パッケージなし | PASS |

Base64 の余り 0/1/2・記号、raw 長の不一致とオーバーフロー、3072 前後・ちょうど 2 チャンク・端数、i/p、最終 m、分割・連結・不正・過長・未完の応答と期限、通常キーとの混在、サイズの縦横順、ガードの設定/後続処理エラーをテスト。統合試験は実 EXE のパイプ出力を調べ、診断の混入がないこととリダイレクト時の query 拒否も確認した。

開発中の Clippy の固定長チャンク指摘は `as_chunks::<4>()` に修正。診断先を可変借用して返すガードで edition 2024 の impl Trait が不要な lifetime を捕捉するビルドエラーがあり、ガードがハンドル値のみを保持することを `use<>` で明示した。allow で無効化していない。

## 実画面と端末側の状態

次は**テスト画像の原画ではなく、実際に Rex のウィンドウに描画された画面**。Windows の PrintWindow で検証用 GUI のクライアント領域を読み、画像位置に固定した 198×88 px の矩形だけを保存した。左から右へ比較できるよう並べ、欄名を後付けしている。黒い小矩形はカーソル。

![Rex の実描画。上段に RGB/RGBA/PNG/分割転送、中段に再配置と更新の前後、下段に配置とデータの削除過程](images/rex-verification.png)

各コマンドは単独で実行。GUI 比較では cmd の `cls` でこの専用ペイン内の起点をそろえ、`--cells 12x4`（既定）、`--ack`、stderr のみファイルへ。操作の中間状態を撮る回は `--pause-ms 4500`。画像とは別に次の結果を得た。

| 操作 | 期待 | 観測 | 判定 |
|---|---|---|---|
| `console` | 色指定・復元 | capture の緑 SGR とテスト文字。stdin 01f7 → 03b0 → 01f7、stdout 0007 → 0007。次の echo・プロンプト正常 | PASS |
| `rgb` / `rgba` | グラデーション / 透過の市松 | 異なる画像を GUI で確認、各 i,p=1 に OK | PASS |
| `png` | 8×8 の青・黄タイル | 有効な 89 bytes の PNG を転送、GUI にタイル、OK | PASS |
| `chunked` | 全 12 チャンクが 1 枚になる | 36,864 raw bytes、49,152 Base64 bytes、各 payload 4096、最後 m=0、OK。欠けのないグラデーション | PASS |
| `placement` | 保存後 put、同じ i/p を右へ移動 | 保存と 2 回の put に OK。画像左端 x=256 → 311、旧位置には残らず、差は 55 px | PASS |
| `update` | 同じ場所・ID に新しい画素 | 両転送に OK、青系から別の配色に変化 | PASS |
| `delete` | 配置だけ消せば再利用可、データも消せば再利用不可 | 消える → put で戻る → 再び消える。最終 put の返事は `ENOENT: image not found` | PASS |
| `demo` | 連続した転送・移動・消去 | 完走、ACK 版は 4 転送＋put の 5 件 OK。続けて console と echo 成功 | PASS |

ヘッドレスの専用ペインでも、`rgb rgba png chunked placement update delete demo` を **ACK を要求しない既定モード**で全て実行し WriteFile 成功・終了を確認した。こちらは送信の試験で、表の描画判定とは別である。

## APC と入力モードの切り分け

同じ Rex ペインの同じ EXE で `query --trace --timeout-ms 500 --input MODE`。VT input の有無と read API を別々に変更した。下表の判定対象は **APC の完全受信**である。

| MODE | API / input mode | DA1 | 一致する graphics 応答 | 判定 |
|---|---|---|---|---|
| vt | ReadFile / 0x03b0 | あり | OK、5 ms | PASS |
| raw | ReadFile / 0x01b0 | あり | APC はなく単独の 0x5c、508 ms で終了 | FAIL |
| events | ReadConsoleInputW / 0x01b0 | あり | 同じく 0x5c、510 ms で終了 | FAIL |
| vt-events | ReadConsoleInputW / 0x03b0 | あり | 分割された文字を復元し OK、3 ms | PASS |

実例（ESC を可視化。read 単位は常に同じとは限らない）:

```text
tx: ESC_Ga=q,t=d,f=24,s=1,v=1,i=2055308445;AAAA ESC\    +    ESC[c
rx (vt): ESC_Gi=2055308445;OK ESC\ ESC[?62;22c
rx (raw): 5c 1b 5b 3f 36 32 3b 32 32 63
```

応答なしは有限時間で戻った（タイムアウト機能は **PASS**）。raw の rx は端末から親の parser に入れる前の ReadFile バイト列であり、単なる parser の分割バグでは説明できない。イベント経路のログは key-down UnicodeChar の ASCII 射影。`events` でも CSI size は正常だった。**raw なら何でもそのまま届く、または APC は Windows で常に捨てられる、というどちらの仮説もこの結果に合わない。**

比較として、明示的に `%SystemRoot%\System32\conhost.exe cmd.exe /d /c <試験用cmd>` と起動して、同じ `query --trace --timeout-ms 700` を実行。stdout 0003 → 0007、VT input ON でも DA1（`?61;1;6;7;21;22;23;24;28;32;42;52c`）のみ、702 ms でタイムアウト。**APC 応答 FAIL、そこでの画像描画 NOT TESTED**。子が継承した TERM_PROGRAM はこの時さえ rex であり、判定材料として不十分だった。

## サイズ

すべて幅×高さ（セル数は列×行）。API は srWindow、VT は 18 / 14 / 16 t の順に記載。

| 条件 | Win32 | VT grid | VT area px | VT cell px | 判定 |
|---|---:|---:|---:|---:|---|
| Rex、owner なし | 80×24 | 80×24 | 640×384 | 8×16 | 報告値の取得 PASS |
| 同ペインを試験用に 99×31・9×19 px に resize | 99×31 | 99×31 | 891×589 | 9×19 | 再問い合わせ PASS（GUI 測定ではない） |
| Rex、GUI が owner | 131×60 | 131×60 | 1441×1320 | 11×22 | 取得 PASS、block size と一致。12×4 セル枠 132×88 px、5 列移動 55 px と実描画が整合 |
| 単独 conhost 比較 | 120×30 | 120×30 | 応答なし | 応答なし | grid PASS、pixel 問い合わせ FAIL、unknown と表示 |

```text
GUI の受信: ESC[4;1320;1441t ESC[6;22;11t ESC[8;60;131t
```

検証では Rex CLI から所有クライアントの有無を確認し、比較用の未所有ペインだけを resize した。アプリ本体は Rex CLI も GUI API もサイズ取得に使わない。

## 再現の最短手順

Windows の Rex で新規ペインを開き、リポジトリ直下で PowerShell から実行。ログファイル名は必要に応じて変更する。

```powershell
cargo build --release
$k = ".\target\release\kitty-probe.exe"
cmd /c ver
rex --version
& $k info
& $k console
foreach ($mode in "vt","raw","events","vt-events") {
    & $k query --input $mode --timeout-ms 500 --trace 2> ".\target\query-$mode.log"
    "$mode exit=$LASTEXITCODE"
}
& $k size --trace
foreach ($op in "rgb","rgba","png","chunked","placement","update","delete") {
    & $k $op --pause-ms 1400 --trace 2> ".\target\visual-$op.log"
}
& $k delete --ack --trace 2> .\target\delete-ack.log
& $k console
cargo test --bin kitty-probe live_restore_after_error -- --ignored --test-threads=1
```

目視はこのページの比較画像と照合する。描画失敗時も、stdout の VT モード、`tx` ヘッダとチャンク数、`rx` の APC/CSI の違い、待機時間、終了後のモードを個別に記録する。他のアプリの画像があるペインで消去試験をしない。Rex 以外で再現しなければ、同じ Windows 版・実行ファイルを使ったまま端末だけを変えて試す。

## Windows Terminal での比較

2026-12-03、Windows 11 x64（10.0.26300.9974）、`kitty-probe` の release ビルド（`fd18c87`）。各版の `wt.exe` から専用ウィンドウを開き、表示中のタブで stdin/stdout をコンソールにつないだまま実行した。`WindowsTerminal.exe` のパッケージパス、`WT_SESSION`、両ハンドルの `GetConsoleMode` を確認した。起動元から継承した `TERM_PROGRAM=rex` は判定に使っていない。

| 試験 | 安定版 1.25.3131.0 | Canary 1.27.3361.0 |
|---|---|---|
| `console` / `size` | VT モード設定と復元に成功。Win32 と CSI 18 t は 120×30、CSI 14 / 16 t も応答 | 同様。Win32 と CSI 18 t は 133×31 |
| `query --input vt --trace` | DA1 あり、Kitty APC 応答なし（終了 2） | 同左 |
| `rgb` / `rgba` / `png` / `chunked`（ACK なし） | 全コマンド終了 0、画像は描画されず | 同左 |
| `rgb --ack --trace` | ACK 待ちがタイムアウト（終了 1） | 同左 |
| `browse`（既定の Kitty） | 寸法の応答は揃ったが、Kitty ACK がなく初期化失敗（終了 1） | 同左 |
| Sixel（別送した対照画像） | 描画あり | 描画あり |

各 Kitty 画像は縦にずらして送信し、送信前と各コマンドの直後に `PrintWindow` で実ウィンドウを採取した。両版とも ANSI の緑の背景色は表示され、4 回の Kitty 転送はそれぞれ表示領域の変化が **0 ピクセル**。同じタブに対照としてマゼンタの Sixel 矩形を送ると **3,312 ピクセル**が変化した。直前の Canary 1.27.2821.0 でも Kitty の応答・描画と `browse` は同じ結果（Sixel は未試験）。

**判定:** 検証した Windows Terminal では Kitty 描画経路は利用できない。書き込みが成功しても描画成功ではない。どの内部層で Kitty シーケンスが処理されなかったか、他のバージョンでも同じかは、この試験からは断定しない。後から追加した Sixel 経路は、両版で [`browse --graphics sixel` の実画面を確認](browser.md#windows-terminal-の-sixel-試験実装)した。

追試は Windows Terminal の新規タブの cmd.exe で、リポジトリ直下から実行する。画像試験では stderr だけリダイレクトし、`--ack` なしの表示も確認する。

```bat
cargo build --release
target\release\kitty-probe.exe console
target\release\kitty-probe.exe size --trace
target\release\kitty-probe.exe query --input vt --trace
echo query exit=%ERRORLEVEL%
target\release\kitty-probe.exe png 2>target\wt-png.log
target\release\kitty-probe.exe browse
```

## この検証が証明していないもの

- **NOT TESTED:** ここに記載のない Windows/Rex/OpenConsole/Windows Terminal バージョン、SSH 越し、WSL。
- **NOT TESTED:** 転送途中の GUI resize・フォント/DPI 変更、長時間の高フレームレート転送、巨大な画像、クォータ枯渇、画像 ID が他アプリと衝突した場合。
- **NOT TESTED:** 各中間層の内部バイト単位のトレース。表示・一致する応答は end-to-end の確認であり、すべての APC が全ホストで透過という意味ではない。
- 強制終了時の復元保証はない。次段階では対象バージョン範囲を決め、実ページ相当の解像度で転送時間、入力の欠落、resize 中の表示一貫性を計測してからブラウザエンジンと結合する。
