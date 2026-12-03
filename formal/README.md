# ブラウザのキー入力（Lean 4）

対象は Win32 が返した **キー押下 1 レコード**（UTF-16 code unit と repeat count）から、ブラウザが次の状態と操作を選ぶところまでです。[Keys.lean](Keys.lean) がモデル、[keys.rs](../src/browser/keys.rs) が実際の `browse` ループから呼ばれる Rust 実装です。

- 状態は通常、URL の下書き、テキストの下書き、終了。Vim の有無は起動時に決まり、遷移中には変わりません。
- テキスト入力を開始できるかは WebView2 からの応答です。モデルはそれを `ready` として受け取り、Rust は `BeginText` を発行したときだけ応答を適用します。`open:` は URL の**検証要求**で、ナビゲーション成功ではありません。
- コマンドは 1 レコードにつき最大 1 回。下書きへの挿入・削除は repeat count を反映し、URL は 4096、テキストは 1024 ASCII バイトが上限です。回数 0 は無操作です。

## 性質と反例

`plain_trace` は「通常状態・Vim 無効から始め、任意の長さの印字可能 ASCII 列を与えても、状態は通常のまま、全操作は無視」をリスト帰納法で記述しています。`draft_q` は下書きの `q` が終了ではなく文字になること、`erase_repeat` は Backspace / DEL が指定回数だけ末尾を削り、空を越えないことを扱います。

実際の不一致：下書き `jqqq` に Backspace × 3 を **1 レコード**で渡すと、元の Rust は 1 回しか `pop` せず `jqq` を残しました。その失敗を共通トレースで再現し、修正後は `j` になります。

## 照合方法

既存の Lean 4.19.0 でリポジトリのルートから実行します（依存は Lean 標準ライブラリのみ）。1 行目の Lean コマンドは定理の型検査とトレース再生の両方を行います。

```powershell
Push-Location formal
lean --run Keys.lean key-traces.txt
Pop-Location
cargo test --locked --offline --bin kitty-probe browser::keys::tests
```

両側は同じ [key-traces.txt](key-traces.txt) を先頭から再生し、各イベントの操作・次の状態・下書き長、および確定時の文字列を期待値と比較します。Rust 側ではさらに通常状態・Vim 無効で全 65,536 code unit の単発入力を検査します。

**検証の境界:** Lean が検査するのはモデルの定理です。共通トレースは Rust とモデルの対応を確かめる有限のテストであり、Rust 実装全体の形式証明ではありません。Win32 イベントの生成、モード切り替え時の I/O、URL 判定、WebView2 の動作、マウス・リサイズ・実画面は対象外です。
