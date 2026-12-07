# Kitty Graphics・Sixel の検証コマンド

`ttb` は [ターミナルブラウザ](../README.ja.md) のほかに、Windows のターミナルで画像を**書けたか・描画されたか・返事を読めたか**を独立して確認するコマンドを備えています。これらのコマンドに WebView2 SDK / Runtime は不要です。

Windows 11 の Rex では RGB / RGBA / PNG・分割転送・再配置・差し替え・削除を実ウィンドウで確認しました。この環境では raw 化だけでは APC の返事を失い、`ENABLE_VIRTUAL_TERMINAL_INPUT` を加えると読めました。すべての conhost に共通する性質ではありません。[実機の画面・比較試験・バージョン](verification.md)を参照してください。

## 検証器のビルド

対象は Windows 11 x64、Rust stable MSVC（検証版 1.100.1）。MSVC リンカと Windows SDK のある環境で実行します。実行時の管理者権限、WSL、Unix 互換レイヤー、外部 Rust クレート、画像ファイルの準備は不要です。

```powershell
rustc -vV     # host: x86_64-pc-windows-msvc
cargo build --release --locked --offline
$k = ".\target\release\ttb.exe"
& $k --help
```

ターゲットを明示する場合は `cargo build --release --target x86_64-pc-windows-msvc`。この場合は `target\x86_64-pc-windows-msvc\release\ttb.exe` を使います。

## Rex で試す

**Rex 内の使い捨てのペイン**で、stdin と stdout をコンソールに接続したまま実行します。パイプ越しのエージェントや IDE のログビューでは画面検証になりません。

```powershell
& $k info
& $k console
& $k query --trace
& $k size --trace
& $k rgb                       # 応答に依存しない目視試験
& $k demo --pause-ms 1400
& $k delete --ack --trace 2> .\target\delete.log
```

| コマンド | 観測すること |
|---|---|
| `info` | OS/ターゲット、標準ハンドル種別・モードまたはエラー、端末関連環境変数。変更なし |
| `console` | 原モード → VT 出力・raw 入力 → 復元値、緑のテスト文字 |
| `query` | 1×1 RGB の `a=q`（非保存）と DA1。ID が一致する `OK` / エラー / 無応答を区別 |
| `size` | Win32 ビューポートと CSI 18 t の列×行、CSI 14 t の領域 px、CSI 16 t のセル px |
| `rgb` / `rgba` / `png` | 24×16 グラデーション、不透明度の市松模様、内蔵 8×8 青・黄タイル |
| `chunked` | 128×96 RGB、36,864 raw bytes → 49,152 Base64 bytes → 12 チャンク |
| `placement` | 表示せず転送し put。同じ画像・配置 ID のまま右に 5 列移動 |
| `update` | 同じ ID に別配色の画素を再転送し、同じ場所に表示 |
| `delete` | 自分の画像を作成 → 配置だけ削除 → 再配置 → データも削除。`--ack` では最後の put が `ENOENT` か確認 |
| `demo` | 同一領域を RGB → RGBA → PNG → 分割 RGB に更新 → 移動 → 削除 |

- `--cells 12x4` は表示枠の列×行（各 1–100）。`--pause-ms 900` は段階間の待ち時間（0–10000 ms）。ペインは枠より十分大きくしてください。
- 既定の描画は `q=2`（応答を抑止）。`--ack` は転送・put ごとに ID を照合し、目視とは別に受付を確認します。**ACK がなくても検証を続けるには外してください。** delete コマンド自体の ACK は仮定しません。
- `--input vt`（既定）は ReadFile + VT 入力 ON。`raw` は同 API で VT OFF。`events` は ReadConsoleInputW + VT OFF、`vt-events` は同 API で VT ON。比較時は他の条件を変えません。
- `--timeout-ms 1200` は**応答 1 回分**の上限（1–10000 ms）。`query` は終了コード 0 が一致する OK、2 が判定不能、1 がエラー。描画の 0 は指定した手続きの完了で、目視成功の証明ではありません。`size` は一部が未回答でも既知の値を出します。
- `size --cell-px 9x18 --area-px 900x720` は報告のなかった値だけに使う手動設定です。測定値とは表示を分けます。列数との積や商による補完はしません。
- 診断は stderr、VT 本体は stdout。`--trace` は制御文字をエスケープし、大きい payload は先頭と省略サイズを記録します。画面をログでスクロールさせたくないときは **stderr だけ**ファイルへ。入力のトレースには打鍵も含み得ます。試験中にパスワード等を入力しないでください。

## ページサイズでの負荷・リサイズ試験

最適化前後を比較するには [Kitty Graphics の性能ベンチマーク](kitty-benchmark.md) を参照してください。端末なしのエンコード計測と Rex への転送計測を分け、p50/p95 を集計できます。

専用 Rex ペインで、例: `& $k bench --pixels 1920x1080 --frames 20 2> .\target\page.log`。全転送の write / send / ACK 時間を別々に出し、`--expect-keys` で更新中の既知キー列を照合できます。`--repair-resize` は転送前後の寸法が変わったときに画素を再送せず配置し直します。オプションは `bench --help`。

[実測と追試手順](page-benchmark.md) に解像度別の p50/p95、キーの負対照、GUI のピクセル観測、実 DPI 遷移の未検証条件をまとめました。

全転送と差分転送を同じ 1080p 画像で比較するには `& $k compare --mode dirty --case input --frames 20 2> .\target\damage.log`。全転送の対照は `--mode full`。実画素の比較は速度試験と別に行います。

## うまくいかない場合

1. `info` の **stdin/stdout の両方**を確認。パイプの `GetConsoleMode: ... (os error 6)` は VT 非対応という意味ではありません。`TERM_PROGRAM=rex` だけも証明になりません。通常の描画だけはリダイレクト可（例: **cmd.exe** で `target\release\ttb chunked > target\frame.vt`）。ファイルへ書いても表示されません。stdout と stderr を結合しないでください。
2. `console` が動き `query` がタイムアウトする場合は、`query --input vt --trace` と `query --input raw --trace` を比較。DA1 だけ返る場合、CSI と APC で通る経路が違う可能性があります。`rgb` は独立して試します。
3. 小さい画像だけ通る場合は `chunked --trace --ack` の `m=1 ... m=0`、バイト数、返信の ID を保存。`placement` と `update` を分けて試します。
4. サイズが不自然なら、Rex を実際に表示した状態で再試行し、フォント・ペインの大きさと比較してください。バックグラウンドの未所有ペインと表示中のペインでは値が異なります。
5. 報告には `cmd /c ver`、`rex --version`、OpenConsole のファイルバージョン、`info`、`--trace` ログ、目視結果を添えてください。ID や打鍵等は共有前に確認してください。

## 制限

同期書き込み・前景単独の入力読者を想定した検証器です。問い合わせ中に混ざった通常入力は消費し、シェルに戻しません。後着の返信がシェルに届く可能性もあります。モードは RAII で戻しますが強制終了、abort、コンソール破棄、他プロセスとの競合時は保証できません。異常終了後は新しいペインで再試験してください。画像 ID は実行ごとに生成し全消去はしませんが、プロトコルには所有権の強制機構はありません。

ファイル/共有メモリ転送、アニメーション再生（ルートフレームの部分編集は検証済み）、一般 PNG デコーダ、他 OS は対象外です。ブラウザ固有の制限は [browse の説明](browser.md)を参照してください。

- [調査と一次資料](research.md)
- [構造・FFI の境界](architecture.md)
- [テスト結果・再現手順・未検証事項](verification.md)
