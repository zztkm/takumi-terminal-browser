# Terminal Browser: WebView2 を使う最初の実装

`kitty-probe browse` は画像ベンチではなく、1 個の WebView2 インスタンスで HTML/CSS をレイアウトし、JavaScript を実行してページ間を移動する、Windows Rex 用の試作です。以下は同梱 HTML を表示した **Rex のウィンドウから採取した画像**（本文上部、フォーム追加前）です。

![Rex に表示された WebView2 のホームページ](images/browser-home.png)

## 起動

Windows 11 x64、Rust MSVC、既存の WebView2 Runtime が必要です。ブラウザだけは追加で x64 WebView2 SDK（.NET Framework 用 Core DLL、対応する native loader）を使います。検証機では既存の Visual Studio 同梱 SDK 1.0.3485.44 を使用しました。ビルドは SDK の DLL を参照し、インストール、ダウンロード、VS からの DLL の再配布は行いません。SDK がない機体でも検証器自体は従来どおりビルドできます。

```powershell
# repo 直下。既存の VS 18/2022 の SDK を検出できる場合
.\scripts\Build-Browser.ps1
# または展開済みの新しい公式 Microsoft.Web.WebView2 SDK のルートを明示
# .\scripts\Build-Browser.ps1 -SdkRoot C:\path\to\Microsoft.Web.WebView2

# 以下は Rex の専用ペイン内で。URL 省略時はネット接続不要の同梱ページ
.\target\release\kitty-probe.exe browse
# .\target\release\kitty-probe.exe browse https://example.org/
```

ヘルパー `terminal-browser-host.exe` とローカルの SDK 参照先 `webview2.paths` が `kitty-probe.exe` の隣に生成されます。SDK を移した場合は再ビルドしてください。Rust の外部クレートは使いません。診断だけ保存するには **cmd.exe** で `target\release\kitty-probe.exe browse 2>target\browser-form.log`。このログは画面録画でも操作履歴でもなく、正常時は空で構いません。

| 入力 | 操作 |
|---|---|
| マウスホイール | 本文上で回すと上下にスクロール。スクロール枠の上では WebView2 がその枠を対象にします。入力プロンプトなどが表示されている間だけ、最下行はスクロール対象外です |
| `j` / `k` | 本文を表示領域の約 7 割ずつ下 / 上にスクロール |
| `n` → `Enter` | 次の表示中の HTTP(S) リンクを選び、同じタブで開く |
| `Tab` / `Enter` | WebView 内で次の要素にフォーカス / フォーカスしたリンク・ボタンを起動 |
| `i` | フォーカスした通常テキスト欄向けの入力を開始。ASCII で入力し `Enter` でまとめて挿入、`Esc` で破棄。フォームの送信は別操作 |
| `b` / `f` / `r` | ブラウザ履歴を戻る / 進む / 再読み込み |
| `o` | URL 入力。`Enter` で移動、`Esc` で取り消し。HTTP(S) の ASCII URL のみ |
| `v` | 寸法を取り直して再描画（セル寸法だけ変わった場合にも使用） |
| `q` | 終了。アドレス・テキスト入力中の `q` は通常文字なので、`Esc` → `q` |

同梱フォームはホームで `n` → `Tab` → `i` → テキスト → `Enter` → `Tab` → `Enter`。GET で送ったテキストを 2 ページ目が `textContent` で表示します。**試験用の平文だけを入力**してください。パスワード・認証・IME・任意の編集ウィジェットには対応していません。

## 境界と検証結果

- `src/browser/` はキーとブラウザコマンドの振り分け、計測済みセル寸法からの viewport 設定、画像配置と後始末を担当。Rust が起動した x64 C# ヘルパー (`browser/WebHost.cs`) が WebView2 の STA、画面外の専用 HWND、メッセージループ、履歴、`CapturePreviewAsync` を担当します。制御と PNG は専用の標準入出力パイプで渡し、外部から接続できるデバッグポートは開きません。
- viewport は Rex が報告する面積・セル・列行と Win32 の列行の整合を確認して決定します。通常は先頭行から最終行まで本文を表示し、ショートカット一覧や現在の URL は常時表示しません。`o` / `i` の入力中や操作に失敗したときだけ最下行を一時的に使います。`Esc` で閉じるとページのレイアウトを変えずに本文全体に戻ります。操作後に PNG の IHDR 寸法を照合して同じ画像 ID に全転送します。クエリの ACK を起動時に確認しますが、描画ごとの ACK を画面表示の証拠にはしません。
- Rust のパイプ受信には 25 秒の期限、PNG 40 MiB / 画素数 8,294,400 の上限があります。入力文字は JS ソースに埋め込まず、ヘルパー内の WebView2 入力 API に JSON データとして渡します。URL 等は ANSI 制御列として出力しません。既存の Edge プロファイルは開かず、通常終了時にはこのプロセスが新規作成した一時ディレクトリだけを削除します。強制終了時は残る場合があります。
- HTTP(S) ナビゲーションを対象にし、ポップアップ・外部プロトコル起動・ダウンロード・権限要求は許可しません。URL 制限はネットワークサンドボックスではありません。任意のサイトの安全な運用や認証を保証する製品ではありません。
- **Rex preview.46 実画面:** ホーム → `n`/`Enter` → リンク先 → 戻る → 下部までスクロール → 上に戻る → 進むを実行。専用ウィンドウの `PrintWindow` でホームの青 420,886 px、リンク先の緑 329,570 px、下部の黄 138,642 px をそれぞれ確認。`o` でローカル HTTP サーバーの URL を入力した場合も青いページを確認しました。`file:` の入力は拒否。フォームのフォーカスと挿入プロンプトは Rex 上で確認、送信データの検査は次の独立したホスト試験で実施しました。
- **ホイールの実画面試験:** 専用の Rex preview.46 ウィンドウに Windows の `WM_MOUSEWHEEL` を送って検証しました（物理デバイスを手で回した試験ではありません）。下方向でホームの青いヘッダーから黄色いフッターへ、逆方向で元のヘッダーへ戻ることを実画素で確認。終了後は primary screen に戻り、マウス報告モード 1000/1006 は両方 OFF。Rex のセル座標から本文内の位置を求め、そのセルの中央で WebView2 にホイール入力を渡します。連続した同じセル・方向の入力はまとめます。上下ホイールのみ対象で、クリックや Ctrl＋ホイールのズームは未対応です。
- **実エンジン試験:** 下記テストはオフラインで、2 ページ間の履歴、スクロールによる PNG の変化、800×500 → 640×360 の再キャプチャ、通常欄への `jq Rex!` 挿入 → ボタンから GET 送信 → `reader.html?note=jq+Rex%21`、一時プロファイルの消去を検査します。GUI の描画とホストからの応答を区別しています。

```powershell
cargo test --locked --offline
# Build-Browser.ps1 実行後。既定以外の target ディレクトリなら REX_BROWSER_TEST_HOST に exe の絶対パスを指定
cargo test --locked --offline --bin kitty-probe webview2_ -- --ignored --test-threads=1
# webview2_wheel_hit_test はスクロール枠の内外にホイールを送り、枠と本文のどちらが動いたかを照合する
# 別シェルから、自分が作ったテスト GUI の PID のみ指定する
.\scripts\Test-RexBrowserPage.ps1 -RexPid <PID> -Expected home
```

## 次に接続するもの

現在は**操作した時点での全 viewport のスナップショット**です。自律更新・動画・連続描画、マウスクリック、一般的なフォーム編集、iframe 内フォーカスは未対応。ナビゲーション直後の短い待機は描画完了の保証ではなく、遅延ロード後は `v` で更新します。操作中は次の入力処理まで待つため、キー入力から表示までのレイテンシも別途測る必要があります。

[30 fps を実証したリング方式](scroll-30fps.md)は、同一画素を再利用できる静的本文に対する別試験です。今の `browse` が 30 fps という意味ではありません。次の描画マイルストーンは、実ページで再利用可能なスクロールと、固定要素・再レイアウトで全再描画が必要な場合を分離し、操作から Rex の実表示までを測ることです。
