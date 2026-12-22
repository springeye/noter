# Issue tracker（GitHub Issues 工单跟踪器）

工单以 GitHub Issues 存放于仓库 springeye/noter，所有操作用 `gh` CLI。

## Conventions

- **创建工单**: `gh issue create -R springeye/noter --title "..." --body "..."`。多行 body 建议先写入文件再用 `--body-file`。
- **读工单**: `gh issue view <number> -R springeye/noter --json number,title,body,labels,comments`。
- **列工单**: `gh issue list -R springeye/noter --state open`，可按需加 `--label` / `--state` 过滤。
- **评论**: `gh issue comment <number> -R springeye/noter --body "..."`
- **标签**: `gh issue edit <number> -R springeye/noter --add-label "..."` / `--remove-label "..."`
- **关闭**: 先 `gh issue comment` 说明原因，再 `gh issue close <number> -R springeye/noter`。

## 环境注意

- `gh` 访问 GitHub 需代理：pwsh 中先设置 `$env:HTTP_PROXY="http://127.0.0.1:7897"; $env:HTTPS_PROXY="http://127.0.0.1:7897"` 再执行 gh 命令。
- **"PRs as request surface" = off**（保持默认关，本项目不用 PR 作为需求入口）。

## When a skill says "publish to the issue tracker"

在 springeye/noter 创建一个 GitHub issue。

## When a skill says "fetch the relevant ticket"

用 `gh issue view <number> -R springeye/noter` 读取。
