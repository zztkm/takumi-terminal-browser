# 構造と再利用境界

```text
CLI → test pixels → graphics (raw validation, Base64, APC) → Wire → WriteFile(stdout)
                                                                     ↓
                                                    console host / ConPTY → Rex
                                                                     ↓
CLI ← query/size/ACK の照合 ← Parser ← 有界チャネル ← private pipe ← reader(stdin)
```

| ファイル | 責務 |
|---|---|
| `src/lib.rs`, `graphics.rs`, `base64.rs` | OS 非依存。RGB/RGBA/PNG の借用スライスから完全な APC ごとに callback。I/O エラーで直ちに停止 |
| `src/sixel.rs` | OS 非依存。境界を検査した RGB を減色し、RLE を使った単一の Sixel DCS を生成 |
| `src/response.rs` | byte ごとの増分状態機械。graphics の ID とメッセージ、DA1、3 種のサイズを型付きイベントにする |
| `src/ffi.rs` | Kernel32 の外部宣言、Win32 SDK の整数・構造体・共用体 |
| `src/console.rs` | 標準ハンドル、モードガード、ビューポート、部分書き込みループ、同期 read の安全なラッパー |
| `src/bench.rs` | ページ負荷試験。キャッシュした 2 枚を交互に転送、連続読者でキーと応答を分離、送受信計測・寸法の前後比較・任意の put 補正 |
| `src/bench/compare.rs` | 同じ画素列に対し全転送・差分矩形編集・面積による切替を比較。差分の元は直前に ACK 済みのフレーム。失敗は中断し未確認の画素を基準にしない |
| `src/bench/scroll.rs` | 30 Hz の絶対時刻で `put` のソース矩形を移動。静的キャッシュ・新規帯の補充・固定長リングを比較し、合成後の座標はプロセス外の観測器で読む |
| `src/input.rs` | reader 子プロセス、ストリーム/イベントの切替、有界な返信待ち |
| `src/main.rs`, `size.rs` | CLI、問い合わせと ID 照合、Win32 / VT / 設定値を区別したサイズ報告 |
| `src/display.rs`, `pattern.rs`, `fixtures/tiles.png` | 検証シナリオ、組み立て済みの小さい PNG と決定的な画素パターン |
| `src/diagnostics.rs` | ハンドル診断、送信と trace の分離。チャンクの途中ではログを出さない |

## エンコードと表示

画素型で raw の寸法を必須とし、掛け算を checked にしてバッファ長を事前に検証。ID/配置枠には非ゼロ整数を使う。3072 raw bytes は 3 の倍数なのでそれぞれを独立に Base64 化しても、全体をエンコードして 4096 文字ごとに割ったものと一致する。全画像分の Base64 バッファは保持しない。

Kitty の検証 CLI は実行ごとに新規の非ゼロ Image ID を選び、Placement 1 をその ID と対にする。任意 ID を削除する CLI は公開しない。乱数的な ID の衝突は理論上あり得るため、検証は専用ペインで行う。空行を先に確保し `C=1` で置いた画像によるカーソル移動を止め、put・update の比較に同じ起点を用いる。通常は q=2、ACK 試験は q=0 とし、対応する i と（ある場合は）p が一致した応答だけを判定に使う。部分編集の ACK は配置ではなく i とルートフレーム番号 r=1 で照合する。

## FFI と所有権

Windows SDK 10.0.26100.0 の `um/consoleapi.h`、`um/WinConTypes.h` 等を参照。呼び出し規約は `extern "system"`、BOOL=i32、DWORD=u32、WORD/WCHAR=u16、COORD は i16 の組。repr(C) で INPUT_RECORD=20 bytes（union offset 4）、KEY_EVENT の UnicodeChar offset 10、CONSOLE_SCREEN_BUFFER_INFO=22 bytes をコンパイル時に検査。レコードが返り、EventType=KEY_EVENT の時だけ union の key を読む。

GetStdHandle の戻りは借用。NULL と INVALID_HANDLE_VALUE を検査し CloseHandle しない。GetFileType をモード取得結果と併記し、単に char device だから console とは判定しない。GetConsoleMode できない pipe/disk は出力モードを設定しない。ReadFile/WriteFile は生きているスライス、DWORD、同期ハンドル、NULL OVERLAPPED を渡す。エラー時は直後の `io::Error::last_os_error()`（Windows の GetLastError）を API 名と共に記録する。unsafe は宣言と小さな呼出箇所に限定。

変更前にモードを保存しガードを用意する。設定失敗・後続 I/O エラー・通常 return・unwind では Drop が保存値を再設定する。復元失敗は stderr に報告する。Ctrl+C が OS の既定ハンドラでプロセス終了になる区間、Ctrl+Break、ウィンドウ閉鎖、TerminateProcess、abort、同じコンソールで他プロセスが同時にモード変更する場合には保証しない。終了ハンドラ中に Rust のロックや複雑な復旧処理を行う設計にはしていない。

## なぜ reader を分離するか

1. 親が raw モードを設定。単発 probe は問い合わせごと、bench は全フレームを通じて 1 回だけ、同じ EXE の内部 reader を **同じコンソールに**起動し、stdin を継承、stdout だけを private pipe にする。端末への要求をその後で送る。reader はモード変更をしない。
2. reader は ReadFile（コードページ依存だが対象は ASCII）、または ReadConsoleInputW のキーダウン文字を受信。後者は UnicodeChar の ASCII 射影と repeat であり、入力レコード構造そのもののバイトダンプではない。非 ASCII はセンチネル 0xff にする。
3. pipe を読むスレッド → 容量 1 の同期チャネル → 親の `recv_timeout`。単調な絶対期限なので小刻みなキー入力で待ち時間を延長しない。読取り 256 bytes、合計 16 KiB 到達時に打ち切り（最後の読取り 1 個分以内の超過）。パーサーの未完データは最大 1024 bytes。想定外の CSI、壊れた APC、通常入力を応答と混同しない。7-bit ESC 形式に限定。
4. 期待した応答・期限・異常終了のどれでも親が自分の reader だけを停止して reap し、入力モードを戻す。reader の pipe が閉じれば中継スレッドも終了する。長い負荷試験に対応するため、子は親の PID から SYNCHRONIZE 権限だけで得た OwnedHandle を WaitForSingleObject で監視し、親の終了・待機失敗・150 秒の上限で自身を終了する。親が強制終了しても入力読者が残り続けないための処置で、親のモードや画像を復旧するものではない。これは**入力期限**の設計であり出力先が停止した同期 WriteFile の期限ではない。

tracing は先頭のサンプルのみ（上限 192 行を目安）、完了サマリーは別に保持し転送後に stderr へ。送信画像の大量ダンプは行わない。ログに含める環境変数は端末関連の名前に限定。

## ターミナルブラウザ

```text
端末のキー・マウス → Rust CLI ⇄ 専用パイプ ⇄ C# ホスト → WebView2
                      ↓ キャプチャを Kitty / Sixel へ変換
                    端末のペイン
```

`src/browser/` は入力・寸法計測・更新のタイミングを管理し、`browser/WebHost.cs` は WebView2 の画面外ウィンドウ・ページ操作・キャプチャを担当します。端末への送信には検証コマンドと同じ画像エンコーダを使いますが、ベンチマークのフレーム生成やリング転送はブラウザには使いません。[描画更新の詳細と実画面検証](browser.md)を参照してください。
