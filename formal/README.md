# ブラウザのキー入力（Lean 4）

対象は Win32 が返した **キー押下 1 レコード**（UTF-16 code unit と repeat count）から、ブラウザが次の状態と操作を選ぶところまでです。[Keys.lean](Keys.lean) がモデル、[keys.rs](../src/browser/keys.rs) が実際の `browse` ループから呼ばれる Rust 実装です。

- 状態は通常、URL の下書き、WebView2 への直接入力、終了。Vim の有無は起動時に決まり、遷移中には変わりません。
- キー操作のモデルでは Vim の `i` が出した `BeginText` の応答を `ready` として受け取ります。クリックや Tab 後のフォーカス判定、直接入力中のフィールドの値やカーソル位置はこのモデルの範囲外です。`open:` は URL の**検証要求**で、ナビゲーション成功ではありません。
- `Ctrl+l` / `Ctrl+r` は、制御文字だけが届く場合をモデル化します。編集中に URL 入力を開くときの `blur+draft` は、フォームのフォーカスを外してからプロンプトを表示する要求です。
- コマンドは 1 レコードにつき最大 1 回。回数 0 は無操作です。URL の下書きは最大 4096 ASCII バイト。直接入力では文字のバッチは最大 1024 ASCII バイト、編集キーは最大 64 反復ずつ渡します。入力欄の総文字数は WebView2 が管理します。

## 性質と反例

`plain_trace` は「通常状態・Vim 無効から始め、任意の長さの印字可能 ASCII 列を与えても、状態は通常のまま、全操作は無視」をリスト帰納法で記述しています。`editing_q` は直接入力中の `q` が終了ではなく文字になること、`erase_repeat` は URL の下書きで Backspace / DEL が指定回数だけ末尾を削り、空を越えないことを扱います。フォーム側の Backspace は WebView2 に渡し、実際の削除結果はブラウザ統合テストで別途確認します。

## 照合方法

既存の Lean 4.19.0 でリポジトリのルートから実行します（依存は Lean 標準ライブラリのみ）。1 行目の Lean コマンドは定理の型検査とトレース再生の両方を行います。

```powershell
Push-Location formal
lean --run Keys.lean key-traces.txt
Pop-Location
cargo test --locked --offline --bin ttb browser::keys::tests
```

両側は同じ [key-traces.txt](key-traces.txt) を先頭から再生し、各イベントの操作・次の状態・下書き長、および確定時の文字列を期待値と比較します。Rust 側ではさらに通常状態・Vim 無効で全 65,536 code unit の単発入力を検査します。

**検証の境界:** Lean が検査するのはモデルの定理です。共通トレースは Rust とモデルの対応を確かめる有限のテストであり、Rust 実装全体の形式証明ではありません。Win32 の仮想キー・修飾キーは Rust の単体テストで別途検査します。モード切り替え時の I/O、URL 判定、WebView2 の動作、マウス・リサイズ・実画面はモデルの対象外です。
