# Rust 実装の検証・堅牢化

基準: `aff92ae5356159b25d85c0ce3997b87e8dc8b322`（開始時の `main`、未コミット変更なし）。Windows 11 x64 / MSVC Rust 1.100.1（cargo 1.100.1）、OS 非依存部分は Ubuntu 24.04 / WSL2 x86-64 でも検証。これは Rust 実装と WebView2 との接続点の記録であり、[端末の実画面の過去の検証](verification.md)とは別。

## 対象、契約、優先順位

```text
Win32 キー・マウス → ttb の状態機械 ── コマンド ──→ C# STA ホスト → WebView2
                 ペインの描画 ← Kitty / Sixel ← 画素・差分 ← RBW 専用パイプ
端末の CSI / APC → Win32 reader 子プロセス → 有界チャネル → Parser → サイズ / ACK
```

| 優先 | 責務と検証すべき性質 | ソース |
|---|---|---|
| 高 | `transfer` / `patch_rgba`: 借用の画素スライス。正の寸法とバイト数、`u32` の終端座標、`usize` の計算範囲を検査してから出力。非ゼロ ID。Kitty の APC を順に 1 件ずつ callback に渡し、I/O エラーで停止（すでに送信した分を取り消せない）。`put`・`crop_put`・`delete`・`query` は制御 APC。PNG の検証は端末の責務。 | [`graphics`](../src/graphics.rs), [`base64`](../src/base64.rs) |
| 高 | `Parser::push` は 1 byte ごとに 0/1 イベント。CSI の `高さ;幅` は `(幅, 高さ)` に正規化。APC では非ゼロ数値 ID を保持、対象外の入力を正常 ACK と混同しない。中断した応答の後の ESC で再同期し、未完データは最大 1,024 bytes。 | [`response`](../src/response.rs), 照合例 [`bench`](../src/bench.rs) |
| 高 | Sixel は RGB のみ。寸法・面積と転送量を制限。6×6×6 の色立方体と 24 階調に減色し、6 行ごとに色別のビット列を RLE。最終バンドのパディングは未描画、各有効ピクセルは 1 回だけ描画。 | [`sixel`](../src/sixel.rs) |
| 高 | RBA1 / RBW8 / RBW9 の版別ヘッダ、ステータス、PNG/RGB/RGBA 差分。パイプは 1 要求 1 応答・有界チャネル。RBA1 の自動取得タスクは 1 件までで、PNG は Rust が取得を確認したときだけ返す。遷移・リサイズで古い結果を無効化する。サイズ・長さ・矩形が整合し、短い読み取りでも次のフレームを消費しない。差分は表示済みのベースにだけ適用。 | [`Engine::request` / `read_frame`](../src/browser/engine.rs), [`Screen::draw` / `update`](../src/browser/mod.rs), [`WebHost.Send` / `PollRefresh`](../browser/WebHost.cs) |
| 高（実環境） | std handle は非所有で閉じない。親監視の `OpenProcess` だけ `OwnedHandle` に移譲。`repr(C)` とサイズ／オフセットの静的検査、タグを見てから union を参照。同期 FFI に渡すスライスは呼び出し中生存。mode guard はエラー・unwind・通常終了で復元。reader と WebView2 は子プロセス所有、読取スレッドと容量 1 のチャネル、終了時は kill/reap または EOF 後に reap。 | [`ffi`](../src/ffi.rs), [`console`](../src/console.rs), [`input`](../src/input.rs), [`engine`](../src/browser/engine.rs) |
| 中 | キー reducer の通常／URL 下書き／編集中／終了。モード変更は明示操作かホスト応答。CLI 入力上限、URL 下書き最大 4,096 ASCII、貼り付けバースト制限。画面の計測は整合する標本だけ採用、更新クロックは単調時刻で駆動。 | [`keys`](../src/browser/keys.rs), [`refresh`](../src/browser/refresh.rs), [`browser`](../src/browser/mod.rs), [`Lean モデルの範囲`](../formal/README.md) |
| 中 | 合成画像ベンチ。差分は直前の ACK 済みフレームを基準にし、スクロールは固定長リングで必要な両帯を保持。CLI 統合試験で stdout / stderr 分離と redirect 時の拒否を確認。 | [`compare`](../src/bench/compare.rs), [`scroll`](../src/bench/scroll.rs), [`CLI tests`](../tests/cli.rs) |

期待値は [Kitty Graphics Protocol（direct / chunking / responses / animation frames）](https://sw.kovidgoyal.net/kitty/graphics-protocol/)、[RFC 4648](https://www.rfc-editor.org/rfc/rfc4648)、[操作契約](../README.ja.md)、[アーキテクチャ](architecture.md)、C# の wire 生成から取った。1024 byte は Kitty の要件ではなくアプリの**未完バッファ**制限。終端バイト自体はバッファ不要。ASCII の未知エスケープ／不完全シーケンスからの `Other` と `Malformed` の全分類、拡張 APC キー（`I` を含む）の網羅的サポート、8-bit CSI/APC は公開仕様としない。PNG の中身・Sixel の実装差（特に RLE と描画結果）はこのテストのオラクルの範囲外。

## 発見・修正

- **端末応答の境界:** `Parser::push` が terminator の処理と再同期より先に長さを検査し、保持長が 1,024 の時の正しい CSI/APC と、長い APC 直後の CSI を捨てた。バッファに追加する時にだけ長さを検査。元の実装に `exact_pending_limit_and_resync` を載せて、境界 APC が `Malformed` になることを確認した。寸断、非対応エスケープ、ID、DA1 についても回帰テストを追加。
- **仮想キー:** Win32 の取り込み側は `UnicodeChar=0` でも Enter / Backspace を残すのに、通常と URL 下書きでは code unit しか見なかった。ゼロの場合だけ該当する仮想キーを正規化。修正前の `native_enter_and_backspace_without_a_code_unit` は Enter が `Ignore` で失敗した。
- **回復後の差分:** `Screen::show` がホストの空エラー応答で画像を消した後、自動更新で完全な画像を描画できても `has_image` が false のままだった。`Screen::update` で描画に成功した時点で true に戻し、次の差分と末尾の案内行が新しいベースを参照するようにした。これは呼び出し経路の調査で検出した欠陥。ホストの回復から実端末までを含む強制エラーシナリオは未実行。
- 検証用に RGBA の寸法検査を `patch_len`、Sixel の転送長検査を `encode_bounded` に分離した。Sixel の 24 MiB 制限は末尾の ST を含む。小さいフィクスチャの予算を変えて「ちょうど収まる」と「1 byte 不足」を別々に検証できる。通常ビルドの外部依存は引き続きゼロ。

## 実施した検証

### ビルド・通常テスト・プロパティ

- **開始前:** `cargo build --locked`、`cargo fmt --all -- --check`、`cargo clippy --locked --all-targets -- -D warnings`、`cargo test --locked --all-targets` は成功。48 件成功（lib 10 / bin 34 / CLI 4）、8 件は環境依存で既定 ignored。
- **変更後:** ビルド・fmt・Clippy と `cargo test --locked --offline --all-targets` は成功。69 件成功（23 / 42 / 4）、既定 ignored は同じ 8 件。SDK 1.0.3485.44 を用いたホスト再ビルドと、実 WebView2 の画面外統合テスト 7 件（ナビゲーション、入力、マウス、RGB、差分、アイドル更新）も別に実行して成功。対話コンソール専用テストは今回未実行。
- `proptest` 1.12.0 は各性質の既定 256 ケースに加え、`PROPTEST_CASES=1024`・`PROPTEST_RNG_SEED=13846` で通常テストを再実行。独立したオラクルと固定の境界例を併用した。

| 場所 | 追加した性質・参照モデル |
|---|---|
| [`wire_properties.rs`](../src/wire_properties.rs) | `base64` 0.22.1 で**全体**を符号化し RFC 4648 出力・4096 文字の分割と比較。形式別メタデータ、転送順、callback 失敗後に出力なし。`u128` の byte 数と `u64` の座標で入力承認を照合。端末の型付き応答からストリームを組み立てて順序比較、任意の byte 列＋寸断入力後の再同期と上限。 |
| [`sixel_properties.rs`](../src/sixel_properties.rs) | 小さい独立したデコーダーでラスタを復元し、座標が範囲内／欠落も二重描画もないことを確認。最近傍色を全候補の距離比較で決め、エンコーダーの算術式は使わない。高さ 6 の前後に加えて複数バンド、不連続な色、グレーを生成。 |
| [`keys.rs`](../src/browser/keys.rs), [`engine.rs`](../src/browser/engine.rs) | 下書きを `Vec<u8>` モデルと比較し、印字／削除／巨大 repeat／無操作の列で完全一致。RBW8 の有効な連続フレームに断片化・途中 EOF を注入し、画素、状態、読み取り境界を照合。構造化生成に入らない異常な RBW ヘッダ・パッチ座標は固定の負例を追加。 |

実装の境界バグは決定的なテストとしてソースに残した。追加したプロパティで本実装から shrink された失敗 seed はなかった。今後、通常実行が生成する `proptest-regressions/` の seed はオラクルを確認し、必要なら固定の回帰例とともにコミットする。隔離した mutant や Miri の実行から生成された seed はコミットしない。

### Mutation Testing

cargo-mutants **27.1.0**、Windows x64 MSVC、別々のスナップショットとツール既定の scratch copy。`base64` / `graphics` / `response` / `sixel` とブラウザの `engine` / `keys` / `refresh` に限定。通常テストだけで検出できるかを測るため、実 WebView2・対話コンソールの ignored テストはここでは起動していない。再走では proptest seed `13846`。既存コードの変異と追加テストが同じ条件で照合できるよう、集計はコンパイル不可・タイムアウトとテスト失敗を分けた。

| 実行 | 総数 | Caught | Missed | Unviable | Timeout |
|---|---:|---:|---:|---:|---:|
| 元のソース・テスト（約 6 分） | 363 | 280 | 62 | 20 | 1 |
| 修正・テスト追加後の第 1 再走（約 9 分、ツール生値） | 394 | 312 | 61 | 20 | 1 |
| 同上、通常ビルドされない Kani ハーネスの変異 27 件を除外 | 367 | 312 | 34 | 20 | 1 |
| 追加の境界テスト後: RGBA、CSI、Sixel と RBW 予算の焦点再走 | 38 | 38 | 0 | 0 | 0 |
| 追加の境界テスト後: 再同期、キー、RBW 寸法と一時プロファイルの焦点再走 | 28 | 26 | 2 | 0 | 0 |
| 最後の 1 件: バッファ満杯直後の ESC の回帰を追加 | 1 | 1 | 0 | 0 | 0 |

第 1 再走は最初のバグ修正と proptest 追加後、予算・ANSI 入力の追加回帰より**前**の状態。コード変更で生成される変異が変わるため、行間の差は同じ集合の検出率ではない。最後の各焦点再走は上述の対応箇所の結果で、最終ツリーの全候補を再走した数ではない。2 回の広域走査に共通する timeout は `sixel::rle` の `==` → `!=`（連長 0 で進まない）。タイムアウトで打ち切ったため caught に含めない。

| 生存した変異の分類 | 根拠と対応 |
|---|---|
| 有効・無効例の不足 | 画像番号 `I`、重複 `p/r`、空メッセージ、誤った DA1 を追加。Sixel の中間色や色別バンドは復元ラスタと比較。`patch_len` で片軸だけ 0、バッファ上限直後の ESC は確率任せにせず固定ケース化。焦点再走で対応する条件反転・論理演算変異を検出した。 |
| 観測点・境界の不足 | 無効な RBW が body/次フレームを読まないことを cursor で観測し、上限ちょうどは拒否しないことを確認。ST を含む Sixel の転送予算、`RefreshClock` の grace 失効時刻、ゼロ repeat、一時プロファイルの後始末も観測した。 |
| 等価 | Base64 の OR → XOR が 2 件。結合するビット範囲が互いに重ならないため、全 `u8` で出力が同じ。実装やアサーションは変更していない。 |
| 異常時の契約の粒度 | RBW8 の `n < 8` → `n <= 8` は `n=8` を早く拒否する。どちらも RGB を生成せず、エンジンは読み取りエラー後に接続を再利用しない。正確なエラー文や `n=8` の読み取り位置は契約化していないため、内部観測まで強めて検出していない。 |
| 実環境・障害注入不足 | `Engine::drop` の待ち条件・kill/reap 5 件、フレーム読取スレッドの終了条件 1 件は第 1 再走で生存。ホストのハング・異常終了や停止後のパイプには、専用の子プロセス fixture が必要。独立した正常時の WebView2 テスト成功では代替できない。 |
| 非到達・ツール制約 | Kani 専用 `cfg(kani)` は通常のテストで非到達（別の負の対照を実行）。Unviable はビルド失敗、timeout は未判定で、等価とは扱わない。 |

今回のローカル生データ: `target/qa-{baseline,after,focused,edge,guard}/mutants.out/` の `outcomes.json`、`missed.txt`、`timeout.txt` と差分。名前・行番号は各スナップショット基準。再現する場合は次の節のコマンドを使う。

### Kani と負の対照

Linux/WSL、Kani 0.68.0 / CBMC 6.11.0、Kani 同梱の `nightly-2026-08-21`。**3/3 成功、到達カバー 6/6**。`kani::any` の入力には `assume` なし。反復処理のない関数で、手動のループ展開上限は不要（既定の unwinding checks）。harness ごとの上限 150 秒。

| Harness | 実際に証明した範囲 |
|---|---|
| `patch_geometry_and_byte_count` | 任意の `(x,y,w,h): (u32,u32,u32,u32)`。空・座標加算・`usize` の byte 長 overflow の拒否と、受理時の `4*w*h`。64-bit `usize` の検証。割当・callback や端末に既存画像があることは証明していない。 |
| `rgb_size_budget` | 任意の `u32` 幅・高さ。1..=4,096、面積 ≤ 8,294,400 のときだけ `Some(3*w*h)`。不正入力でも panic や整数 overflow がないこと。 |
| `palette_index_in_bounds` | 全 24-bit RGB。index `< 240` と RGB パレット定義が各 0..=100、算術に overflow なし。ラスタ変換、RLE、ピクセルごとの色の正しさは別途テスト。 |

[`Verify-Core.sh negative`](../scripts/Verify-Core.sh) で一時コピーにだけ (1) RGBA の下端チェックを無効化、(2) Sixel の面積比較を `>` から `>=` に変更、(3) グレーのパレット添字を 1 ずらした。3 件とも想定した**仕様のアサーション**に CBMC の反例が出た（タイムアウトやビルド失敗とは区別）。各一時ソースを終了時に削除し、元ツリーは無変更。ログは `target/proof-negative.*`。

### Miri / Fuzz

Miri は `nightly-2026-11-21` (`c7d5ba59d8`) を使用。Linux ライブラリで **23 件成功**（proptest は 1 性質あたり 3 ケース、seed 13846）。最後に追加した満杯直後の ESC アサーションも、そのテストを単独で再実行して成功。ケース数を増やした別試行には時間枠での打ち切りがあり、成功の集計には入れていない。初回は proptest の失敗永続化が `getcwd` を呼ぶため、Miri の隔離設定で停止した。以後は**隔離を残し**、テスト用環境変数だけを渡し、Miri のときだけファイルへの永続化を無効化。本番のアサーションは無変更。WSL の Windows x64 MSVC **クロスターゲット**では `console::` の union デコードと mode guard の mock テスト 5 件成功、実コンソール試験 1 件は ignored。Win32 API、実ハンドル、子プロセスや C# はこの Miri 実行に含まれない。

cargo-fuzz 0.13.2 / libfuzzer-sys 0.4.13 / `nightly-2026-11-21`、AddressSanitizer。バイトストリームを入力する `response` を優先。保持上限と末尾に付けた正規 CSI による再同期を検査した。空コーパスで 1,082,481 実行、構造化 seed 付きで 788,188 実行（各 46 秒、指定入力上限 8,192 bytes、seed 13846）。panic・ASan エラー・アーティファクトなし。時間制限付きの探索であり、任意長の安全性や入力 ID の認証を保証しない。RBW は自プロセス群の内部フォーマットで、今回は構造化生成と厳密な境界テストを優先し別 fuzz ターゲットにはしていない。

## 再現方法

日常は Windows/MSVC stable と [CI](../.github/workflows/windows.yml) の fmt、Clippy、通常テスト。今回と同じ Rust に揃える場合は既存の `+1.100.1` を各 `cargo` に指定。proptest と参照 Base64 は dev-dependency のみで `Cargo.lock` を利用する。

```powershell
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo build --locked --offline
cargo fmt --all -- --check
cargo fmt --manifest-path fuzz/Cargo.toml -- --check
cargo clippy --locked --offline --all-targets -- -D warnings
$env:PROPTEST_CASES = '1024'
$env:PROPTEST_RNG_SEED = '13846'
cargo test --locked --offline --all-targets
Remove-Item Env:PROPTEST_CASES,Env:PROPTEST_RNG_SEED
# WebView2 SDK 1.0.3485.44 を展開済みの場合のみ
.\scripts\Build-Browser.ps1 -SdkRoot .\target\webview2-sdk
cargo test --locked --bin ttb browser::engine::tests::webview2_ -- --ignored --test-threads=1
```

Mutation は Windows の任意タスク。初回は `target` 内に `cargo-mutants` をインストールし、PATH へ一時的に追加する。ベースラインを取るときは `git archive aff92ae` を別ディレクトリへ展開し、そこで同じコマンドを実行。`--in-place` は使わない。

```powershell
cargo install --locked --root "$PWD/target/qa-tools" --version 27.1.0 cargo-mutants
$env:Path = "$PWD/target/qa-tools/bin;$env:Path"
$env:PROPTEST_RNG_SEED = '13846'
cargo mutants -C=--locked -j 8 --timeout 30 --build-timeout 100 -f 'src/{base64,graphics,response,sixel}.rs' -f 'src/browser/{engine,keys,refresh}.rs' -E 'proofs::'
# -E を外すと、通常では到達できない cfg(kani) 変異も列挙する
# 再走を絞る場合: -F 'in patch_len$|in csi$|in encode_bounded$|in read_frame$'
```

Kani・Miri・Fuzz は Linux x64 / WSL の Linux ファイルシステム上のコピーで実行。Rustup/Cargo の既定は変更不要。未導入時の例（Kani の Rustup は隔離、Miri に必要なのは指定 nightly の `miri` と `rust-src`）:

```bash
# Fuzz には C/C++ コンパイラ、negative には Python 3 も必要。
cargo +1.100.1 install --locked --root "$PWD/target/qa-tools" --version 0.68.0 kani-verifier
cargo +1.100.1 install --locked --root "$PWD/target/qa-tools" --version 0.13.2 cargo-fuzz
export PATH="$PWD/target/qa-tools/bin:$PATH"
(
    export KANI_HOME="$PWD/target/qa-kani" RUSTUP_HOME="$PWD/target/qa-kani-rustup"
    mkdir -p "$KANI_HOME" "$RUSTUP_HOME"
    # cargo-kani の実行ファイルを直接呼び、隔離先にセットアップ。
    cargo-kani kani setup
    bash scripts/Verify-Core.sh kani
    bash scripts/Verify-Core.sh negative
)
# rustup toolchain install nightly-2026-11-21 --profile minimal --component miri --component rust-src
bash scripts/Verify-Core.sh miri
cargo +nightly-2026-11-21 miri test --locked --target x86_64-pc-windows-msvc --bin ttb console::
bash scripts/Verify-Core.sh fuzz  # FUZZ_SECONDS で時間枠を変更、corpus/artifacts は Git 管理外
```

## 残存リスクと次の検証

- ソースの確認・Miri の mock・ネイティブの pipe テストと、実コンソールでの ABI／モード復元は別。専用ペインで `cargo test --bin ttb live_restore_after_error -- --ignored --test-threads=1` と [Rex/Windows Terminal の実測](verification.md) を行うこと。同期パイプ書き込みの停止、helper の強制終了と reap、コンソールの競合や異常終了時の復元は今回未検証。
- C# `LockBits` / `Marshal.Copy`、ナビゲーション中のキャプチャと編集、実リサイズ時の描画整合、端末側の解釈は Rust の BMC・Miri の対象外。C# の行 stride、PNG デコードと差分 reconstruction、描画復帰後のパッチを、別途ネイティブの障害注入・端末統合テストで検証したい。Lean モデルは読み合わせと既存共有トレースの Rust 側を実行。Lean の定理の再検査は今回未実行。
- 現状の WebView2 プロトコルは自分で起動したホストを信頼し、上限内の宣言長なら読み取り前に確保する。PNG は IHDR の寸法を読むだけ。ホストの異常終了や巨大フレームでのメモリ・処理時間、高頻度の連続リサイズ、ベンチの全性能特性は未保証。仕様を広げる場合、読み取り期限・疎なパイプ・再同期をどう扱うかは別に決める。
