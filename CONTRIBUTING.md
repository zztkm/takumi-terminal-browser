# コントリビュート

バグ報告、ドキュメントの修正、プルリクエストを歓迎します。差分はなるべく小さくし、ブラウザの変更なら Kitty / Sixel のどちらに影響するかを書いてください。

## 変更を確認する

Windows x64 MSVC の Rust 環境で実行します。

```powershell
cargo fetch --locked  # 初回、および Cargo.lock が変わったときのみ
cargo fmt --all -- --check
cargo clippy --locked --offline --all-targets -- -D warnings
cargo test --locked --offline --all-targets
```

ブラウザを変更したら、[ソースからのビルド](docs/build.md)と [WebView2 のテスト](docs/browser.md#新しい端末を開かずにテストする)も確認してください。GitHub Actions は Rust の通常テストと、公式 SDK を使った配布 ZIP のビルド・展開検査を行います。公開手順は [RELEASING.md](RELEASING.md) を参照してください。WebView2 の実行テストや、Rex / Windows Terminal の実画面検証は CI には含まれません。

プロパティテストは通常テストに含まれます。Mutation Testing、Kani、Miri、Fuzz の実行は任意です。[検証結果と再現コマンド](docs/rust-verification.md)を参照してください。

Kitty の性能を変更したら、[エンコード・Rex 転送の前後比較](docs/kitty-benchmark.md) を参照してください。

## 不具合報告に添える情報

- Windows とターミナルのバージョン、使用した描画方式（Kitty / Sixel）。
- 起動コマンド、再現手順、期待した結果と実際の結果。可能なら同梱ホームでも再現するか。
- 表示や性能の問題ならペインの寸法と、必要に応じてスクリーンショットや `--trace-frames` の出力。

ログやスクリーンショットを共有する前に、入力した文字列・非公開の URL・個人情報を除いてください。SDK やビルド成果物はコミットしないでください。提出する変更はプロジェクトと同じ [MIT ライセンス](LICENSE) で提供してください。
