# Save the code: commit it, and push it to Atom Cloud

An app's code is in git. Atom Cloud keeps a repository for each app: what is
pushed there is what the team sees and what a release is made of. Use the tools
`code`, `commit` and `push`, or plain git and `atom cloud`. Both do the same.

The person's own instructions come first. If they, or a file such as AGENTS.md
or CLAUDE.md, say to ask before a commit or a push, ask.

## When to commit

Commit each piece of work once it is whole: what was asked for is there, and
`check`, `test` and `prove` pass, as well as `ui_test` for a screen you changed.

- One commit for one matter. Do not wait for the end of a long task: commit each
  step that works by itself.
- Do not commit what does not compile, a test you left failing, or a half-made
  change, unless the person asks for that. Say what is missing in the message.
- Begin by calling `code`. When files changed that you did not touch, they are
  the person's: name your own in `files`, and leave theirs.
- A question answered, or a file only read, is nothing to commit.

## How to commit

- `commit` with a `message`: a short first line that says what the app does now
  that it did not before, as in "Let members cancel a booking". If the reason is not plain,
  add an empty line and a sentence on why.
- Look at how the last commits are written, and write yours like that.
- Migrations go with the change to the model that made them. So do the files
  that `check` and `ui_prepare` wrote.
- Never commit a secret. `commit` refuses files such as `.env` and `*.key`: add
  them to `.gitignore`. Passwords and tokens inside other files are for you to see.

## When to push

- `push` after you committed, if `code` shows a `remote` and a `cloud`: then
  the project is connected, and the person wants its code there. Several
  commits of one task can go together, at the end of it.
- Without a `remote`, only commit. Tell the person once that they can connect the project:
  in Studio under App, **Before a release**, or with `atom login` and `atom cloud connect`.
- Without a `cloud`, nobody is signed in. Only the person can do that, in their browser:
  with `atom login`, or in Studio.
- A push does not publish anything. Publishing is for the person.

## When it does not go through

- **The cloud has changes that are not here.** Somebody else pushed. Commit what
  you have, run `git pull --rebase <remote> <branch>`, run `check`, `test` and
  `prove` again, and push. When both sides changed the same lines, keep what both wanted.
  If they cannot both be true, ask the person.
- **You may read this app and not push to it.** The person's role in the
  workspace allows no more. Tell them.
- Never push with `--force`, and never change commits that were pushed: it takes away
  the work of others. If nothing else seems to help, stop and ask.
