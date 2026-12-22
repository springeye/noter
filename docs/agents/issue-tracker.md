# Issue tracker (GitHub Issues)

Issues are stored as GitHub Issues in the repo springeye/noter; all operations use the `gh` CLI.

## Conventions

- **Create an issue**: `gh issue create -R springeye/noter --title "..." --body "..."`. For a multi-line body, prefer writing it to a file first and using `--body-file`.
- **Read an issue**: `gh issue view <number> -R springeye/noter --json number,title,body,labels,comments`.
- **List issues**: `gh issue list -R springeye/noter --state open`, optionally filtered with `--label` / `--state`.
- **Comment**: `gh issue comment <number> -R springeye/noter --body "..."`
- **Labels**: `gh issue edit <number> -R springeye/noter --add-label "..."` / `--remove-label "..."`
- **Close**: first `gh issue comment` with the reason, then `gh issue close <number> -R springeye/noter`.

## Environment notes

- `gh` needs a proxy to reach GitHub: in pwsh, set `$env:HTTP_PROXY="http://127.0.0.1:7897"; $env:HTTPS_PROXY="http://127.0.0.1:7897"` before running gh commands.
- **"PRs as request surface" = off** (keep the default off; this project does not use PRs as a requirement intake).

## When a skill says "publish to the issue tracker"

Create a GitHub issue in springeye/noter.

## When a skill says "fetch the relevant ticket"

Read it with `gh issue view <number> -R springeye/noter`.
