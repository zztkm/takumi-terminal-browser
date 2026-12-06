# ソースからビルドする

## 必要なもの

- Windows 11 x64。Windows 以外と ARM64 ネイティブは対象外です。
- [Rust stable](https://www.rust-lang.org/tools/install) の `x86_64-pc-windows-msvc` ホストと、[Visual Studio Build Tools](https://visualstudio.microsoft.com/downloads/#build-tools-for-visual-studio) または Visual Studio の「C++ によるデスクトップ開発」（MSVC と Windows SDK）。`rustc -vV` でホストを確認できます。
- C# ホストのビルドに Windows の .NET Framework 4.x x64 コンパイラ（`Framework64\v4.0.30319\csc.exe`）。
- ブラウザのビルド・実行に [Microsoft.Web.WebView2 SDK](https://www.nuget.org/packages/Microsoft.Web.WebView2)（.NET Framework 用 Core DLL と x64 ローダー）。ページを表示するには別途 [Microsoft Edge WebView2 Evergreen Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) が必要です。Runtime をインストールするだけではビルドできません。
- 表示先に Kitty Graphics 対応の Rex または Sixel 対応の Windows Terminal。ビルド自体には不要です。

## WebView2 SDK を用意する

リポジトリ直下の PowerShell で実行します。以下は動作確認した SDK バージョンを公式 NuGet から取得し、Git 管理外の `target` に展開します。

```powershell
$version = '1.0.3485.44'
$package = 'microsoft.web.webview2'
New-Item -ItemType Directory -Path .\target -Force | Out-Null
Invoke-WebRequest -UseBasicParsing -Uri "https://api.nuget.org/v3-flatcontainer/$package/$version/$package.$version.nupkg" -OutFile .\target\webview2-sdk.zip
Expand-Archive -LiteralPath .\target\webview2-sdk.zip -DestinationPath .\target\webview2-sdk -Force
.\scripts\Build-Browser.ps1 -SdkRoot .\target\webview2-sdk
```

すでに展開済みの SDK があれば、そのディレクトリを `-SdkRoot` に指定できます。対応する SDK を同梱した Visual Studio が検出できる場合は、引数なしの `.\scripts\Build-Browser.ps1` でもビルドできます。スクリプト自体は SDK のダウンロードやインストールを行いません。

既定では `target\release` に `ttb.exe`、`ttb-webview2-host.exe`、`ttb-webview2.paths` が生成されます。3 ファイルを同じディレクトリに置いてください。`ttb-webview2.paths` にはビルド時の SDK の絶対パスが入るため、SDK の移動後や別のマシンではそこでビルドをやり直してください。`ttb.exe` 単体ではブラウザは起動しません。

旧版から更新する場合はビルドをやり直し、以後は `ttb.exe` を使ってください。Cargo は旧 `kitty-probe.exe` を自動では削除しません。

## 起動・テスト

ソースからビルドした TTB を `PATH` に追加せずに試す場合は、既定の出力先 `target\release` に移動し、[README の起動手順](../README.ja.md#起動)の `ttb` を `.\ttb.exe` に置き換えて実行してください。画面外で WebView2 を動かして確認するテストは [ブラウザの検証手順](browser.md#新しい端末を開かずにテストする)にあります。GitHub Releases と同じ ZIP の作成・検証は [リリース手順](../RELEASING.md)を参照してください。

ブラウザを使わずにグラフィックス検証コマンドだけを試す場合や、Rust の通常テストだけを実行する場合は、WebView2 SDK と Runtime は不要です。

```powershell
cargo build --release --locked --offline
cargo fetch --locked --target x86_64-pc-windows-msvc  # テスト依存が未取得の場合のみ
cargo test --locked --offline
```

[グラフィックス検証コマンドの説明](graphics-probes.md)
