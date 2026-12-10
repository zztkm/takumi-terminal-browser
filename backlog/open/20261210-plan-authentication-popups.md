# Plan: 別ウィンドウを使う認証の完了経路を検証する

## Goal

認証用の別ウィンドウを要求するサイトについて、TTB 内のタブでフローを完了し、元のページに安全に戻せるかを判断する。通常リンクを別タブで開けるだけで認証も成功するとはみなさない。

## Steps

- [ ] [今の新規ウィンドウ拒否](../../browser/WebHost.cs#L289)を起点に、別タブから元タブに完了を通知する動きを、二つのテスト用オリジンで再現して基準を作る。
- [ ] ユーザーが開始した認証要求だけを対象に、TTB 内の別タブで元ページとの連携・リダイレクト・終了を再現できるか確認する。
- [ ] キャンセル、元タブを閉じた場合、連続した無関係のポップアップ、許可しない遷移先を試す。
- [ ] [20261210-rfc-open-links-in-new-tabs](20261210-rfc-open-links-in-new-tabs.md) と共用できる部分、認証に固有の条件、未対応時の案内を記録し、必要なら製品対応の RFC を起こす。

## Notes

ポップアップの一括許可、外部プロトコルの一括許可、実アカウントの Cookie の持ち出しは検証範囲に含めない。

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
