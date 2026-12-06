# 外部依存とライセンス

本プロジェクトのコード・ドキュメントは [MIT ライセンス](LICENSE) です。外部ソフトウェアにはそれぞれの配布元の条件が適用されます。

| 外部ソフトウェア | 用途と入手先 |
| --- | --- |
| Microsoft WebView2 SDK | C# ホストのビルドと実行時の DLL 読み込みに使用します。[公式 NuGet パッケージ](https://www.nuget.org/packages/Microsoft.Web.WebView2) に含まれる `LICENSE.txt` と `NOTICE.txt` を参照してください。 |
| Microsoft Edge WebView2 Runtime | ページを表示するために必要です。[Microsoft の配布ページ](https://developer.microsoft.com/microsoft-edge/webview2/) を参照してください。 |
| Rex / Windows Terminal | 動作を確認したターミナルです。[Rex](https://www.superlogical.com/rex/) または [Windows Terminal](https://github.com/microsoft/terminal) を別途用意してください。 |

通常の Rust ビルドに外部クレートはありません。開発時のみ [proptest](https://crates.io/crates/proptest)（プロパティテスト）と [base64](https://crates.io/crates/base64)（参照実装）、別マニフェストの Fuzz では [libfuzzer-sys](https://crates.io/crates/libfuzzer-sys) を使います。依存のバージョンは `Cargo.lock` と `fuzz/Cargo.lock` に記録しています。

このリポジトリに SDK・Runtime・ターミナル本体のバイナリはコミットしていません。通常のソースビルドはローカルの SDK を参照します。GitHub Releases の配布 ZIP には、公式 NuGet パッケージの `Microsoft.Web.WebView2.Core.dll`（.NET Framework 用）と `WebView2Loader.dll`（x64）、同パッケージの `LICENSE.txt` と `NOTICE.txt` を収録します。Runtime とターミナル本体は収録しません。
