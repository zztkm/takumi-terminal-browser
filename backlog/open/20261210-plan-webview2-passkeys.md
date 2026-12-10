# Plan: 画面外の WebView2 でパスキーが使えるか検証する

## Goal

TTB と同じホスト条件で Windows Hello とセキュリティキーの登録・認証・キャンセルがどこまで動くかを記録し、現行構成で対応できるかを判断する。一般のパスワード入力とは独立した検証とする。

## Steps

- [ ] Windows と WebView2 Runtime のバージョンを記録し、テスト用の HTTPS サイトと試験用の資格情報を用意する。
- [ ] 通常の表示ホストと [TTB の画面外ホスト](../../browser/WebHost.cs#L48)を比較し、認証 UI の表示とユーザー操作後の戻り先を確認する。
- [ ] Windows Hello と利用可能なセキュリティキーで、成功・キャンセル・再試行の観測結果を分けて記録する。
- [ ] 実験で動いた範囲、追加対応が必要な範囲、動かなかった環境を記録し、製品対応の RFC が必要か判断する。

## Notes

- [WebView2 での Windows Hello の公開報告](https://github.com/MicrosoftEdge/WebView2Feedback/issues/5663)は参考情報で、TTB での再現結果ではない。
- 実画面やネイティブ認証 UI の検証は [AGENTS.md](../../AGENTS.md) の Rex・OS フォーカス取扱いに従う。実アカウントを使う場合はユーザー自身の手動操作とする。

## Outcome

<!-- NOKORI_TODO: the one section written later, when `nokori close` moves
this file. It stays empty while the plan is open, this comment and all, and
the comment is deleted in the same edit that writes the section -- which is
the close, since `close` refuses a file whose outcome is still empty.

The sections above are written before the item moves: by the time `nokori
close` moves this file, they are written and their comments are gone.

Those sections may be rewritten as long as the item is open, as often as the
understanding changes. What they may not become is a description of work
already done.

Say which steps ran, which did not, and why the ones that did not were left
out. Name the change that carried the plan out, or the item that did, when
the work happened somewhere else.

To refer to another item, link it:
[20261114-bug-empty-input](../closed/20261114-bug-empty-input.md). Link only an item
that is already closed: never link one that is still open, not even as
background. The rule is about this section and not the file: a closed item
may not cite an open one, while an open item may cite either, so a section
above this one may link an open item. Run `nokori explain references` for the
paths and the rule.

An unchecked box in a closed plan means the step was decided against, not
forgotten: `close` does not refuse a plan with steps left, so this section is
where the decision is recorded. A plan that stops partway through and should
be picked up again is not closed -- it stays in `backlog/open/` with the
unchecked boxes showing where it stopped.

Once this section is written, treat the file as closed: do not
edit any part of it again, and append nothing later. If something turns up
later, leave the file as it is and open a new item that cites this one and
acts on it.

Delete this comment in the same edit that writes the section, and commit both
together with the move. -->
