# Takumi Terminal Browser のリリース手順

## バージョンとタグ

winzsh と同じ [CalVer](https://calver.org/) の `YYYY.MM.MICRO` 形式を使います。`YYYY.MM` はリリース年月（UTC）で、月はゼロ埋めしません。`MICRO` はその月の正式版の番号で、`0` から始まります。

同じ正式版に向けた開発版は `2026.12.0-dev.0` → `2026.12.0-dev.1` → `2026.12.0-dev.2` の順で採番し、`MICRO` は変えません。これらはすべて `2026.12.0` に向けた開発版です。同じ月に次の正式版の開発を始めるときは `2026.12.1-dev.0` から始めます。

タグは `v` に Cargo のパッケージバージョンを続けたものです。`-dev.N`（`N` はゼロ埋めしない 0 以上の整数）は GitHub Releases で Pre-release として公開します。番号なしの `-dev` は使いません。

## 公開手順

接尾辞のない正式版は、正式版として公開することが明示された場合にだけ出します。「リリースして」だけなら開発版の接尾辞を維持します。

1. [Cargo.toml](Cargo.toml)、[Cargo.lock](Cargo.lock)、[fuzz/Cargo.lock](fuzz/Cargo.lock) の TTB バージョンを揃える PR を `main` にマージします。
2. `git fetch origin main` でマージ結果を取得し、`git show origin/main:Cargo.toml` でバージョンを確認します。
3. リリース対象コミットに一致するタグを付け、そのタグだけを push します。たとえば `origin/main` の先端が `2026.12.0-dev.0` のリリース対象なら、以下のとおりです。

   ```powershell
   git tag -a v2026.12.0-dev.0 origin/main -m "TTB v2026.12.0-dev.0"
   git push origin refs/tags/v2026.12.0-dev.0
   ```

4. [Windows CI](.github/workflows/windows.yml) が成功すると、[GitHub Releases](https://github.com/zztkm/takumi-terminal-browser/releases) に自動生成のリリースノートと `ttb-windows-x64.zip` が公開されます。PR やブランチの push では公開しません。タグとパッケージバージョンの不一致や、上記の規則外の `v*` タグは CI が拒否します。

## 配布 ZIP をローカルで検証する

[ビルド手順](docs/build.md)のとおり公式 NuGet SDK を展開した後、リポジトリ直下の PowerShell で実行します。WebView2 Runtime がインストールされていれば、展開したホストでオフラインのホームページを描画するところまで検証できます。

```powershell
.\scripts\Build-Browser.ps1 -SdkRoot .\target\webview2-sdk -Package
$unpacked = Join-Path $env:TEMP "TTB release test $([Guid]::NewGuid())"
Expand-Archive -LiteralPath .\target\ttb-windows-x64.zip -DestinationPath $unpacked
$env:REX_BROWSER_TEST_HOST = Join-Path $unpacked 'ttb-webview2-host.exe'
try {
    cargo test --locked --offline --bin ttb webview2_navigation -- --ignored
} finally {
    Remove-Item Env:REX_BROWSER_TEST_HOST
}
```

ZIP には CLI と WebView2 ホスト、実行時に必要な SDK の DLL、README とライセンス文書が入ります。ソースビルド用の絶対パス設定 `ttb-webview2.paths`、WebView2 Runtime、ターミナル本体は含まれません。

`ttb self update` は GitHub Releases のアセットに付く SHA-256 ダイジェストと、ZIP 直下にある既定のファイル構成を検証します。ZIP の名前や構成を変更すると既存の更新コマンドで受け取れなくなるため、その場合は手動での更新手順も案内してください。CI と同じオフライン更新テストは、ZIP の作成後に以下で実行できます。

```powershell
powershell.exe -NoProfile -File .\tests\self-update.ps1 -Zip .\target\ttb-windows-x64.zip
```
