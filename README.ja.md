# Takumi Terminal Browser (TTB)

[English](README.md)

Rex や Windows Terminal のペイン内で Web ページを開く、Windows 向けの実験的なブラウザです。

![Windows Terminal のペインに Sixel で表示した同梱ホームページ（改名前の開発版）](docs/images/browser-windows-terminal-sixel.png)

| 動作確認済みターミナル | 描画方式 | 起動オプション |
| --- | --- | --- |
| [Rex](https://www.superlogical.com/rex/) | Kitty Graphics | 既定。指定するなら `--graphics kitty` |
| Windows Terminal | Sixel（試験実装） | `--graphics sixel` が必要 |

## インストール

Windows 11 x64 で [GitHub Releases](https://github.com/zztkm/takumi-terminal-browser/releases) の **Assets** から `ttb-windows-x64.zip` をダウンロードします。ZIP 全体を専用フォルダーに展開し、`ttb.exe` のあるフォルダーをユーザーの `PATH` に追加してください。[Microsoft Edge WebView2 Evergreen Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) が未導入の場合は、別途インストールしてください。Rust や WebView2 SDK のインストールは不要です。

## 起動

`PATH` を変更したら Rex または Windows Terminal を再起動してください。以降は任意のディレクトリから実行できます。

```powershell
ttb browse                   # Rex
ttb browse --graphics sixel  # Windows Terminal
```

URL を省略すると、ネット接続不要の同梱ホームが開きます。別のページを開くには最後に HTTP(S) またはローカルファイルの URL を渡します。

```powershell
ttb browse https://example.org/
ttb browse --graphics sixel https://example.org/
ttb browse "file:///C:/dev/my-crate/target/doc/my_crate/index.html"
```

ローカルファイルはドライブ文字付きの `file:` URL を使い、空白や日本語はパーセントエンコードします。UNC URL・ディレクトリ一覧・Web ページからローカルファイルへの遷移には対応しません。

- 左クリックでリンクを開き、ホイールでスクロールします。`Tab` / `Shift+Tab` でフォーカスを移動し、`Enter` でリンクやボタンを押します。
- 通常モードではテキスト欄にフォーカスすると ASCII を直接入力でき、Backspace や矢印キーで編集できます。ページの描画は入力しなくても更新されます。
- 上部の URL 欄をクリックすると現在の URL を全選択して編集できます。`Enter` で移動、`Esc` で取り消します。左の `↻` で再読み込み、右の `+` で同じペイン内にタブを追加します。タブ名で切り替え、選択中の `×` で閉じます。キーでは `Ctrl+T` / `Ctrl+(Shift+)Tab` / `Ctrl+W` も使えます。
- `Ctrl+l` / `Alt+d` / `F6` で URL 入力、`Alt+←` / `Alt+→` で戻る / 進む、`F5` / `Ctrl+r` で再読み込みします。
- `Ctrl+C` で終了します。Vim 風の単キー操作（`j/k` でスクロール、`o` で URL 入力、`q` で終了）は `--vim` を指定した場合だけ有効です。

[詳しい操作と描画方式ごとの制限](docs/browser.md) · オプション一覧: `ttb browse --help`

## 更新

GitHub Releases の ZIP からインストールした場合は、起動中の TTB ブラウザを閉じて、次のコマンドを実行します。

```powershell
ttb self update --check
ttb self update
ttb --version
```

`--check` は更新の有無を表示するだけで、ZIP のダウンロードやファイルの変更は行いません。正式版は正式版のみ、開発版はプレリリースも更新対象にします。通常起動時は更新を確認しません。

旧版の `ttb self update` は先頭に `v` がないタグを検出できません。`v` 付きの旧版から新形式に移行する際は、最初の一度だけ新しい配布 ZIP を手動で入れ替えてください。新しい自動更新機能は両方のタグ形式に対応します。

更新にはインターネット接続と展開先への書き込み権限が必要です。GitHub が提供する SHA-256 と新しい EXE のバージョンを確認してから、CLI、WebView2 ホスト、SDK DLL、同梱文書をまとめて差し替えます。元に戻すときは TTB を閉じ、更新時に表示されたバックアップフォルダーからファイル一式を戻してください。

## 制限

一般的なブラウザの代替ではありません。Windows x64 が対象で、IME、認証、パスワード入力、ダウンロード、外部アプリ連携には対応していません。既存の Edge プロファイルは使いませんが、ネットワークを隔離する仕組みではありません。試験用のページ・入力に使ってください。

## 開発・検証

- [ソースからのビルド手順](docs/build.md) · [コントリビュートとテスト](CONTRIBUTING.md) · [Rust の検証結果と再現手順](docs/rust-verification.md)
- [構成と FFI の境界](docs/architecture.md)
- [Kitty Graphics / Sixel の検証コマンドと再現手順](docs/graphics-probes.md)（WebView2 不要）
- [部分更新と転送方式の比較](docs/rendering-decision.md) · [30 fps スクロールの実験](docs/scroll-30fps.md)（合成画像による試験で、ブラウザのフレームレートではありません）

## ライセンス

本プロジェクトは [MIT ライセンス](LICENSE) です。配布 ZIP に含まれる WebView2 SDK の DLL には Microsoft のライセンスが適用されます。Runtime やターミナル本体は同梱していません。[外部依存について](THIRD_PARTY.md)
