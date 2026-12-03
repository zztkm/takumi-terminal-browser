# Terminal Browser: WebView2 を使う最初の実装

`kitty-probe browse` は画像ベンチではなく、1 個の WebView2 インスタンスで HTML/CSS をレイアウトし、JavaScript を実行してページ間を移動する試作です。Rex では Kitty、Windows Terminal では [Sixel](#windows-terminal-の-sixel-試験実装) を使います。以下は同梱 HTML を表示した **Rex のウィンドウから採取した画像**（本文上部、フォーム追加前）です。

![Rex に表示された WebView2 のホームページ](images/browser-home.png)

## 起動

Windows 11 x64、Rust MSVC、既存の WebView2 Runtime が必要です。ブラウザだけは追加で x64 WebView2 SDK（.NET Framework 用 Core DLL、対応する native loader）を使います。検証機では既存の Visual Studio 同梱 SDK 1.0.3485.44 を使用しました。ビルドは SDK の DLL を参照し、インストール、ダウンロード、VS からの DLL の再配布は行いません。SDK がない機体でも検証器自体は従来どおりビルドできます。

```powershell
# repo 直下。既存の VS 18/2022 の SDK を検出できる場合
.\scripts\Build-Browser.ps1
# または展開済みの新しい公式 Microsoft.Web.WebView2 SDK のルートを明示
# .\scripts\Build-Browser.ps1 -SdkRoot C:\path\to\Microsoft.Web.WebView2

# 専用ペインでいずれかを実行。URL 省略時はネット接続不要の同梱ページ
.\target\release\kitty-probe.exe browse                  # Rex / Kitty (既定)
.\target\release\kitty-probe.exe browse --graphics sixel # Windows Terminal
# 入力不要の動作確認：同梱ページの背景色とカウンターが 2 秒ごとに変わる
# .\target\release\kitty-probe.exe browse https://rex-browser.invalid/live.html
# .\target\release\kitty-probe.exe browse https://example.org/
# .\target\release\kitty-probe.exe browse --vim https://example.org/
```

ヘルパー `terminal-browser-host.exe` とローカルの SDK 参照先 `webview2.paths` が `kitty-probe.exe` の隣に生成されます。SDK を移した場合や本体を更新した場合は `Build-Browser.ps1` でヘルパーも再ビルドしてください。Rust の外部クレートは使いません。診断だけ保存するには **cmd.exe** で `target\release\kitty-probe.exe browse 2>target\browser-form.log`。このログは画面録画でも操作履歴でもなく、正常時は空で構いません。

**通常の操作**（`--vim` の有無にかかわらず有効）

| 入力 | 操作 |
|---|---|
| 左クリック | リンクを開く、またはフォームにフォーカス。通常モードでは、テキスト欄にそのまま入力できます。URL プロンプト表示中は無効です |
| マウスホイール | 本文上で回すと上下にスクロール。スクロール枠の上では WebView2 がその枠を対象にします。最下行は Kitty ではプロンプト表示中だけ、Sixel では常に対象外です |
| `Tab` / `Shift+Tab` | 次 / 前の要素にフォーカス。通常モードならテキスト欄への入力も開始 |
| `Enter` | フォーカスしたリンク・ボタンを起動。テキスト欄ではフォーム側の動作（送信など） |
| `Backspace` / `Delete` / 矢印 / `Home` / `End` | テキスト欄の文字削除とカーソル移動 |
| `Esc` / `Ctrl+C` | テキスト欄からフォーカスを外す、または通知・URL 入力を閉じる / ブラウザを終了 |

**Vim 風キーバインド**（起動時に `--vim` を指定した場合のみ有効。通常起動では下の英字はコマンドになりません）

| 入力 | 操作 |
|---|---|
| `j` / `k` | 本文を表示領域の約 7 割ずつ下 / 上にスクロール |
| `n` → `Enter` | 次の表示中の HTTP(S) リンクを選び、同じタブで開く |
| `i` | フォーカスしたテキスト欄へ直接入力を開始。`Esc` でフォーカスを外す（入力済みの文字は残る） |
| `b` / `f` / `r` | ブラウザ履歴を戻る / 進む / 再読み込み |
| `o` | URL 入力。`Enter` で移動、`Esc` で取り消し。HTTP(S) の ASCII URL のみ |
| `v` | 寸法を取り直して再描画（セル寸法だけ変わった場合にも使用） |
| `q` | 終了。アドレス・テキスト入力中の `q` は通常文字なので、`Esc` → `q` |

同梱フォームを試すには、通常起動で「試し書き」欄を左クリックし、半角英数字などを入力します。文字は欄の中にそのまま表示され、下端に別の入力プロンプトは出ません。`--vim` 付きの場合だけ、フォーカス後に `i` が必要です。同梱フォームは `Enter` または「メモを開く」で送信でき、2 ページ目にメモが表示されます。**試験用の平文だけを入力**してください。パスワード・認証・IME・任意の編集ウィジェットには対応していません。

キー入力の規則と再現テストは [Lean 4 の状態遷移モデル](../formal/README.md) を参照してください。

## 入力を待たずに更新する仕組み

1. C# ホストは WebView2 の DevTools Protocol の `LayerTree.layerPainted` と `LayerTree.layerTreeDidChange` を購読します。通知は「更新あり」のフラグにまとめ、通知ごとに画像を作ったりパイプへ割り込んで書いたりしません。
2. Rust は入力待ちにも期限を設け、通常は約 200 ms ごとに `refresh` を送ります。フォーム編集ではキーを WebView2 に渡し、1 キーごとに画像を採らず、次の更新を約 50 ms 以内に予約します。実際の表示遅延にはキャプチャと転送の時間も加わります。変更がなければ、ホストはキャプチャせずに画像なしで返します。通知機能を有効にできない Runtime では、フォーム操作以外の変更を約 1 秒ごとのキャプチャで確認します。
3. 更新があれば最新の表示範囲を PNG にし、直前に渡した PNG と SHA-256 が同じなら送信を省きます。キャプチャ中に来た通知は次回分に残します。画像を送るときも入力プロンプトや通知行は消さず、その上の本文だけを表示します。リサイズ・手動再描画・ページ移動などは全画像です。

## 境界と検証結果

- `src/browser/` はキーとブラウザコマンドの振り分け、計測済みセル寸法からの viewport 設定、画像配置と後始末を担当。Rust が起動した x64 C# ヘルパー (`browser/WebHost.cs`) が WebView2 の STA、画面外の専用 HWND、メッセージループ、履歴、`CapturePreviewAsync` を担当します。制御と画像（Kitty は PNG、Sixel は RGB）は専用の標準入出力パイプで渡し、外部から接続できるデバッグポートは開きません。
- ペイン分割直後は Rex と Win32 のサイズ通知が前後することがあります。`browse` は寸法問い合わせの前後で Win32 の列行が変わらず、端末が返す列行・セル寸法・ピクセル面積が整合するまで再計測します。起動・リサイズ・`v` に共通で、1 回の計測全体の待機予算は 3 秒です。期限切れなら最後に取得した値を stderr に示し、古い寸法のまま描画しません。
- Kitty では通常、先頭行から最終行まで本文を表示し、ショートカット一覧や現在の URL は常時表示しません。URL 入力中や操作に失敗したときだけ最下行を一時的に使います。`Esc` で閉じるとページのレイアウトを変えずに本文全体に戻ります。操作後に PNG の IHDR 寸法を照合して同じ画像 ID に全転送します。クエリの ACK を起動時に確認しますが、描画ごとの ACK を画面表示の証拠にはしません。
- Rust のパイプ受信には 25 秒の期限、PNG 40 MiB / 画素数 8,294,400 の上限があります。入力文字は JS ソースに埋め込まず、ヘルパー内の WebView2 入力 API に JSON データとして渡します。URL 等は ANSI 制御列として出力しません。既存の Edge プロファイルは開かず、通常終了時にはこのプロセスが新規作成した一時ディレクトリだけを削除します。強制終了時は残る場合があります。
- HTTP(S) ナビゲーションを対象にし、ポップアップ・外部プロトコル起動・ダウンロード・権限要求は許可しません。URL 制限はネットワークサンドボックスではありません。任意のサイトの安全な運用や認証を保証する製品ではありません。
- **Rex preview.46 実画面:** ホーム → `n`/`Enter` → リンク先 → 戻る → 下部までスクロール → 上に戻る → 進むを実行。専用ウィンドウの `PrintWindow` でホームの青 420,886 px、リンク先の緑 329,570 px、下部の黄 138,642 px をそれぞれ確認。`o` でローカル HTTP サーバーの URL を入力した場合も青いページを確認しました。`file:` の入力は拒否。フォームのフォーカスと挿入プロンプトは Rex 上で確認、送信データの検査は次の独立したホスト試験で実施しました。
- **ホイールの実画面試験:** 専用の Rex preview.46 ウィンドウに Windows の `WM_MOUSEWHEEL` を送って検証しました（物理デバイスを手で回した試験ではありません）。下方向でホームの青いヘッダーから黄色いフッターへ、逆方向で元のヘッダーへ戻ることを実画素で確認。終了後は primary screen に戻り、マウス報告モード 1000/1006 は両方 OFF。Rex のセル座標から本文内の位置を求め、そのセルの中央で WebView2 にホイール入力を渡します。連続した同じセル・方向の入力はまとめます。上下ホイールのみ対象で、Ctrl＋ホイールのズームは未対応です。
- **クリックの実画面試験:** 専用の Rex ウィンドウでホームの「次のページを読む」に `WM_LBUTTONDOWN` / `WM_LBUTTONUP` を送り、`PrintWindow` でリンク先の緑のヘッダー、`b` で戻ったホームの青いヘッダーを確認しました。`Open:` 入力中に同じ場所をクリックしてもホームと入力欄は維持されました。物理マウスでの手動試験とは区別しています。
- 左クリックもホイールと同様に端末セルの中央を使い、WebView2 に左ボタンの押下・解放を渡します。クリック先はブラウザが判定します。細いリンクにセル中央が重ならないときや新規ウィンドウを要求するリンクには、`Tab` → `Enter`（`--vim` なら `n` → `Enter` も可）で同じタブに開く方法もあります。
- **自動再描画の実画面試験:** 専用の Windows Rex preview.48 で上記の `live.html` を開き、追加入力なしで `PrintWindow` の背景が青 → 緑 → 青に変わることを確認しました。`--vim` の `Open: draft` 入力中も本文の色が変わり、更新前後の端末テキストに同じ下書きが残りました。
- **フォームの実画面試験:** Windows Rex preview.48（KGP）と Windows Terminal 安定版 1.25.3131.0（Sixel）で、左クリック後に文字がフォーム欄に直接表示され、Backspace・左矢印・Delete で編集できることを確認。`Enter` を押す前に欄の内容が変わり、送信先にも編集後のメモ（Rex: `KGP q7`、Windows Terminal: `sixelq7`）が表示されました。
- **実エンジン試験:** 下記テストはオフラインで、2 ページ間の履歴、スクロールによる PNG の変化、800×500 → 640×360 の再キャプチャ、通常欄への `jq Rex!` 挿入 → ボタンから GET 送信 → `reader.html?note=jq+Rex%21`、一時プロファイルの消去を検査します。GUI の描画とホストからの応答を区別しています。

### 新しい端末を開かずにテストする

以下は今開いている PowerShell から実行できます。CLI 統合テストは実 EXE の標準出力・標準エラーをパイプで検査し、テストが起動する CLI 実行ファイルとパイプ専用の WebView2 ヘルパーには `CREATE_NO_WINDOW` を指定します。実際の対話入力を読むヘルパーには指定せず、親のコンソールを引き継ぎます。実 EXE の起動回数は減らさず、終了コードや出力の検査を維持します。WebView2 のテストは画面外の HWND を使用しますが、Rex のウィンドウは必要ありません。

```powershell
cargo test --locked --offline
# Build-Browser.ps1 実行後。既定以外の target ディレクトリなら REX_BROWSER_TEST_HOST に exe の絶対パスを指定
cargo test --locked --offline --bin kitty-probe webview2_ -- --ignored --test-threads=1
# webview2_idle_canvas_refresh は初回 PNG を受け取ってから canvas を一度描き変え、
# 入力なしの更新で新しい PNG が届くこと、変化の前後では再送されないことを検査する
# webview2_click_hit_test は余白と 2 番目のリンクをクリックし、遷移先と戻る履歴を照合する
# webview2_click_edit は編集可否、文字削除・カーソル移動、Enter で送信された値を照合する
# webview2_wheel_hit_test はスクロール枠の内外にホイールを送り、枠と本文のどちらが動いたかを照合する
# webview2_rgb_snapshot は Sixel 用 RGB の色順、奇数幅の行、リサイズ後の寸法を照合する
```

Rex に描かれた実画素を確かめる場合だけ、既に開いている専用の Rex ペインを使います。上のテストからは起動しません。ホームを表示した専用 GUI の PID を指定し、別の既存シェルから `.\scripts\Test-RexBrowserPage.ps1 -RexPid <PID> -Expected home` を実行してください。

## Windows Terminal の Sixel 試験実装

ビルド後、Windows Terminal の専用タブで実行します。端末の自動判定はしません。`sixel` 単体は WebView2 SDK がなくても `cargo build --release` で試せます。

```powershell
.\target\release\kitty-probe.exe sixel --trace            # 80×48 のグラデーション
.\target\release\kitty-probe.exe browse --graphics sixel   # 同梱ホーム
# 入力なしの更新を確認する場合
.\target\release\kitty-probe.exe browse --graphics sixel https://rex-browser.invalid/live.html
```

![Windows Terminal 安定版に Sixel で表示した WebView2 のホーム](images/browser-windows-terminal-sixel.png)

- CSI 14 / 16 t が返す [Sixel 用の仮想ピクセル](https://github.com/microsoft/terminal/blob/v1.25.3131.0/src/terminal/adapter/adaptDispatch.cpp#L3499-L3508)を使います。物理ピクセル寸法とは別です。下端の 1 セル行はプロンプト・通知用に常に空け、マウス座標もその行を本文から除外します。Kitty の問い合わせや ACK は使いません。
- WebView2 の PNG を既存の C# ホスト内で RGB に変換し、Rust 側で最大 240 色に減色して Sixel にエンコードします。更新時は本文全体を上書きし、リサイズ時は古い描画を消してから描き直します。Sixel 本体の出力は 24 MiB 上限。Kitty の画像 ID・部分更新・リング方式は使わず、写真や細かなグラデーションでは色差が出ます。
- **実画面（Windows 11、安定版 1.25.3131.0 / Canary 1.27.3361.0）:** 両版でグラデーション、ホーム表示、ホイールスクロール、ウィンドウを縮めた後の再描画、縮小後のリンククリック、終了後に元の画面へ戻ることを確認しました。クリック・ホイールは試験ウィンドウに Windows のマウス入力を送って検証しました。`PrintWindow` でリンク先の緑の見出しや、`live.html` が入力なしで緑から青へ変わることも確認しました。安定版では `Open:` が下端に表示され、`Esc` で本文を残したまま消えることを確認しました。
- 高速スクロールの性能、複数 DPI 間の移動、他の Sixel 端末は未検証です。

## 次に接続するもの

現在の自動更新は**変更通知をまとめて全 viewport を撮り直す方式**です。中間フレームは省かれ、動画や GPU 合成のみのアニメーションの滑らかさ・全フレームの検知は保証しません。キャプチャや転送中は次の入力処理まで待つため、入力から表示までのレイテンシは別途測る必要があります。ドラッグ、右・中クリック、一般的なフォーム編集、iframe 内フォーカスは未対応です。

[30 fps を実証したリング方式](scroll-30fps.md)は、同一画素を再利用できる静的本文に対する別試験です。今の `browse` が 30 fps という意味ではありません。次の描画マイルストーンは、実ページで再利用可能なスクロールと、固定要素・再レイアウトで全再描画が必要な場合を分離し、操作から Rex の実表示までを測ることです。
