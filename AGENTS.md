# noter Agent Instructions

## 项目
- 基于 anomalyco/rune 的笔记+Todo 应用；设计共识见 `docs/design.md`；UI 规范见 `design-system/noter/MASTER.md`；原型见 `design mockups/`（勿改动）
- `.verify/` 为 rune 浅克隆（本地 path 依赖，锁 commit 02cee232），已在 .gitignore，勿提交勿删

## Commands（pwsh，工作目录仓库根）
| Task | Command |
|------|---------|
| 全量检查 | `cargo check --workspace`（仅允许 .verify/rune 自身 warning） |
| 单元测试 | `cargo test -p noter-storage -p noter-sync-engine` |
| server 测试 | `cargo test -p noter-server`（需 noter-pg 容器运行） |
| 起 PG | `docker run -d --name noter-pg -p 127.0.0.1:15432:5432 postgres:16-alpine`（容器已存在则 `docker start noter-pg`） |
| server 冒烟 | `cargo run -p noter-server` 后 curl `http://127.0.0.1:18080/healthz`，验完必须杀进程 |
| wasm 构建 | Git Bash 内：设 HTTP_PROXY/HTTPS_PROXY=http://127.0.0.1:7897 后跑 `.verify/rune/scripts/web-build.sh noter-app --out target/web`（bash 默认解析到 WSL，必须显式 bash.exe/Git Bash） |

## 构建环境（勿改动，已配置好）
- cargo 镜像 rsproxy 已写入两处 config.toml（~/.cargo 与 $env:CARGO_HOME）；GitHub 走 7897 代理
- 并行编译：[build] jobs=24，profile codegen-units=16，勿回退
- wasm32-unknown-unknown target + wasm-bindgen-cli 0.2.130 已装

## Git 纪律
- 未经用户同意绝不 git push；本地提交由主会话统一执行，子代理不 commit
- 中文提交说明：write 工具写 UTF-8 文件后 `git commit -F <file>`；验证只做字节比对（`git cat-file commit HEAD` vs 文件），控制台中文显示乱码是码页问题不代表损坏
- 服务端/桌面进程用完即杀（Get-Process 核对），不留 GUI 窗口

## Key Conventions
- 同步冲突策略：保留两版 .conflict.md，绝不丢数据（crates/sync-engine 的 Action 语义勿破坏）
- 凭据/密码不硬编码：argon2 哈希、JWT secret 走环境变量
- 设计改动先查 docs/design.md，M1/M2 边界以其为准

## Agent skills

### Issue tracker
工单在 GitHub Issues（springeye/noter，gh CLI + 7897 代理）。 See `docs/agents/issue-tracker.md`.

### Triage labels
默认五标签（needs-triage / needs-info / ready-for-agent / ready-for-human / wontfix），标签名即角色名。 See `docs/agents/triage-labels.md`.

### Domain docs
single-context：根 `GLOSSARY.md` + `docs/adr/`。 See `docs/agents/domain.md`.
