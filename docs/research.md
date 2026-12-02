# 技術調査

## Windows: 端末とコンソールを分ける

**資料:** [Console Functions](https://learn.microsoft.com/en-us/windows/console/console-functions)、[SetConsoleMode](https://learn.microsoft.com/en-us/windows/console/setconsolemode)、[VT sequences](https://learn.microsoft.com/en-us/windows/console/console-virtual-terminal-sequences)、[Pseudoconsoles](https://learn.microsoft.com/en-us/windows/console/pseudoconsoles)。

コンソールアプリは標準ハンドルに書き、入力バッファから読む。ConPTY のホストが扱う UTF-8 ストリームはこのアプリの標準ハンドルそのものではない。サーバ側が変換・解釈・応答できるため、コンソール API の成功を Rex レンダラーの成功と解釈できない。本アプリは既存ペインのクライアントであり CreatePseudoConsole は使わない。ストリームのコマンドと payload はすべて ASCII に限定しコードページを変更しない。

出力の ENABLE_PROCESSED_OUTPUT と ENABLE_VIRTUAL_TERMINAL_PROCESSING、入力の ENABLE_VIRTUAL_TERMINAL_INPUT は別のモード。行編集・エコー・processed input を外すことと「VT 入力を有効にする」ことも別である。Microsoft が記載するコンソール自身の CSI query 応答に関する記述を、任意の端末から返ってくる APC へ一般化しない。

[ReadConsoleInputW](https://learn.microsoft.com/en-us/windows/console/readconsoleinput) はレコードを最低 1 個得るまで待つ。入力ハンドルが signaled でも、それが resize や key-up だけなら、次の文字ストリーム read が完了する保証はない。単に WaitForSingleObject の後で無期限の ReadFile を呼ぶ方法は採らなかった。

## APC の往路と復路

参照した [microsoft/terminal](https://github.com/microsoft/terminal) の main スナップショットは `bcf957a1cda0ea733f6bd784d21e5b4cea0383b5`。**インストール済みバイナリと同一とは仮定していない。**

- [stateMachine.cpp](https://github.com/microsoft/terminal/blob/bcf957a1cda0ea733f6bd784d21e5b4cea0383b5/src/terminal/parser/stateMachine.cpp): SOS/PM/APC の本体をローカルの状態機械が ignore する経路がある。ただし [WriteCharsVT](https://github.com/microsoft/terminal/blob/bcf957a1cda0ea733f6bd784d21e5b4cea0383b5/src/host/_stream.cpp) はローカル処理の後、VT writer があるとき入力文字列の区間を writer へも渡す。**ローカルで描かないことと ConPTY 出力から消すことは同じではない**。改行変換・シーケンス注入などはあり、任意バイナリの透過パイプではない。
- 復路は入力側の解釈が別。[InputStateMachineEngine.cpp](https://github.com/microsoft/terminal/blob/bcf957a1cda0ea733f6bd784d21e5b4cea0383b5/src/terminal/parser/InputStateMachineEngine.cpp) に VT input に応じて dispatch を分ける処理がある。[#20952](https://github.com/microsoft/terminal/issues/20952) は VT bit を付けない raw mode で APC が落ち、終端のバックスラッシュだけ残る例を報告。[#20953](https://github.com/microsoft/terminal/pull/20953) は入力側で ST に達した未処理文字列を forward する変更（調査時 main にマージ済み）。手元のホストにこの修正が出荷済みである証拠ではない。
- [#8389](https://github.com/microsoft/terminal/issues/8389) は Windows Terminal 自身の graphics サポート要望。[#20872](https://github.com/microsoft/terminal/pull/20872) は conhost/Terminal で解析・描画・返信する提案で、調査時 open / 未マージ。Rex を使うにはその PR が必須、と結論する根拠にはならない。
- **今回の観測:** 同じ Rex ペインで VT bit だけを変えたとき、ReadFile とイベント入力の**両方**で結果が反転した。ON は完全な APC、OFF は DA1 と単独のバックスラッシュ。入力パーサーの前で既に内容が違う。Rex → OpenConsole 間の実バイトや各プロセスでの内部 dispatch は計測しておらず、どこが ACK を生成しどこで何バイト落としたかまでは断定しない。

## Rex とサイズ

[Rex](https://www.superlogical.com/rex/)、[公式ドキュメント](https://www.superlogical.com/rex/docs)、[リリース情報の参照元（公式 Community MCP）](https://www.superlogical.com/rex/docs/beta/community-mcp)。公式 changelog 検索で Mac preview.19 の Kitty graphics 対応、Server preview.5 の画像処理・direct chunks への変換、Server preview.15 の pixel size に関する変更を確認した。これらは Windows クライアント＋特定版 OpenConsole での往復の証明ではない。Windows 版への結論には [GUI の実測](verification.md)を使った。

[XTWINOPS](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html): CSI 14 t → 4;height;width t、16 t → 6;height;width t、18 t → 8;rows;cols t（各々 CSI に続く）。公開値は幅×高さに並べ直す。Win32 の srWindow は両端を含むため列数は Right − Left + 1。スクロールバッファ全体の幅・高さで代用しない。

[AdaptDispatch::WindowManipulation](https://github.com/microsoft/terminal/blob/bcf957a1cda0ea733f6bd784d21e5b4cea0383b5/src/terminal/adapter/adaptDispatch.cpp) には Sixel 用の仮想セルサイズで答える実装もある。GetConsoleWindow の HWND やコンソールフォントから GUI の描画ピクセル数を推定する方法は採らなかった。今回は Rex の所有クライアントが報告したセル寸法と、画像が移動した実ピクセル数が整合した。常に物理ピクセルが返るという仕様ではない。

## Kitty Graphics

[Graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/) の direct transfer、querying support、placements、deleting images を採用。[Keyboard protocol](https://sw.kovidgoyal.net/kitty/keyboard-protocol/) はキーイベントの拡張で、graphics 応答を得るためのネゴシエーションではない。今回は有効化しない。

- 7-bit APC = ESC `_G` keys `;` payload ST。ST は ESC とバックスラッシュ。RGB=24、RGBA=32 は密な行データと s/v が必要。PNG=100 はファイル全体。
- `t=d` の **Base64 後の payload** はチャンクごとに最大 4096 bytes（ヘッダ・ST は含まない）。最終以外は 4 の倍数。画像全体の転送では先頭だけ転送属性を持ち、継続は m と任意の q のみ。`a=f` によるフレーム編集では継続チャンクにも `a=f` が必要。転送の途中に別画像を挟まない。
- `a=t` は保存のみ、`T` は転送＋表示、`p` は既存画像を置く。同じ i/p の put は古い配置を置換。同じ i のデータ再転送で旧配置は失われるため、差し替えには新しい配置も同時に指定。
- `a=d,d=i,i=...,p=...` は配置を外しデータを保持。`d=I,i=...` は同 ID のデータも解放。無条件削除は送らない。
- `a=q` の後で Primary DA を送るのは仕様の検出手順。ただし Windows の中間層が CSI のみに応答し得るので、DA のみなら本ツールの判定は「応答経路が未確認」。実表示の否定ではない。
- [CryptBinaryToStringA](https://learn.microsoft.com/en-us/windows/win32/api/wincrypt/nf-wincrypt-cryptbinarytostringa) + CRYPT_STRING_BASE64 / NOCRLF も選択肢。今回は 3 bytes → 4 文字の小さい純 Rust 実装にして追加の FFI・NUL・改行・出力長処理を不要にし、RFC 4648 ベクトルと境界をオフラインでテストした。

## 残る疑問

他 OS ビルド、Rex/サーバの更新前後、Windows Terminal 本体、resize・DPI 変更中の値、ConPTY の書き込み境界が異なる場合までは今回の結果を外挿できない。実ブラウザのフレームサイズ・更新頻度での帯域や遅延も未測定。次は同じ probe を使って条件を一つずつ変える。
