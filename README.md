# Takumi Terminal Browser (TTB)

Rex や Windows Terminal のペイン内で Web ページを開く、Windows 向けの実験的なブラウザです。HTML/CSS/JavaScript は WebView2 が処理し、Rust の CLI がページを画像としてターミナルに表示します。別のブラウザウィンドウを開かず、リンクのクリック、ホイールによるスクロール、簡単なフォーム入力ができます。

![Windows Terminal のペインに Sixel で表示した同梱ホームページ（改名前の開発版）](docs/images/browser-windows-terminal-sixel.png)

| ターミナル | 描画方式 | 起動オプション |
| --- | --- | --- |
| [Rex](https://www.superlogical.com/rex/) | Kitty Graphics | 既定。指定するなら `--graphics kitty` |
| Windows Terminal | Sixel（試験実装） | `--graphics sixel` が必要 |

端末は自動判定しません。確認済みバージョンや制限は [動作検証](docs/browser.md)を参照してください。

## 起動

Windows 11 x64、Rust MSVC、WebView2 SDK と Runtime が必要です。[ソースからのビルド手順](docs/build.md)で入手先とコマンドを案内しています。ビルド後、Rex または Windows Terminal の専用ペインで、リポジトリのルートから実行します。

```powershell
.\target\release\ttb.exe browse                   # Rex
.\target\release\ttb.exe browse --graphics sixel  # Windows Terminal
```

URL を省略すると、ネット接続不要の同梱ホームが開きます。別のページを開くには最後に HTTP(S) URL を渡します。

```powershell
.\target\release\ttb.exe browse https://example.org/
.\target\release\ttb.exe browse --graphics sixel https://example.org/
```

- 左クリックでリンクを開き、ホイールでスクロールします。`Tab` / `Shift+Tab` でフォーカスを移動し、`Enter` でリンクやボタンを押します。
- 通常モードではテキスト欄にフォーカスすると ASCII を直接入力でき、Backspace や矢印キーで編集できます。ページの描画は入力しなくても更新されます。
- `Ctrl+C` で終了します。Vim 風の単キー操作（`j/k` でスクロール、`o` で URL 入力、`q` で終了）は `--vim` を指定した場合だけ有効です。

[詳しい操作と描画方式ごとの制限](docs/browser.md) · オプション一覧: `ttb browse --help`

## 制限

一般的なブラウザの代替ではありません。Windows x64 が対象で、IME、認証、パスワード入力、ダウンロード、外部アプリ連携には対応していません。既存の Edge プロファイルは使いませんが、ネットワークを隔離する仕組みではありません。試験用のページ・入力に使ってください。

## 開発・検証

- [コントリビュートとテスト](CONTRIBUTING.md) · [Rust の検証結果と再現手順](docs/rust-verification.md)
- [構成と FFI の境界](docs/architecture.md)
- [Kitty Graphics / Sixel の検証コマンドと再現手順](docs/graphics-probes.md)（WebView2 不要）
- [部分更新と転送方式の比較](docs/rendering-decision.md) · [30 fps スクロールの実験](docs/scroll-30fps.md)（合成画像による試験で、ブラウザのフレームレートではありません）

## ライセンス

本プロジェクトは [MIT ライセンス](LICENSE) です。WebView2 SDK・Runtime やターミナル本体は同梱しておらず、それぞれの利用条件が適用されます。[外部依存について](THIRD_PARTY.md)
