# ADR-0001：采用 Rune 作为 UI 框架

状态：已接受 · 日期：2026-12-22

## 背景

noter 需要一套 Rust 代码同时覆盖桌面（Windows/macOS/Linux）与 Web（wasm32 + WebGPU）。UI 框架选型是第一决策：候选为 Rune（anomalyco/rune，自研 GPU 渲染 + Taffy 布局）与其他 Rust UI 方案。Web 路线的可行性是最大风险点（见 design.md「落地前必须验证的风险」），选型前必须先做渲染冒烟验证。

## 决策

采用 Rune + rune-kit 作为唯一 UI 框架，渲染器按平台默认（Metal/wgpu/WebGPU）。

依据 2026-12-22 冒烟验证结论（`.verify/VERDICT.md`，浅克隆 commit `02cee232`）：

- 官方 `examples/web-hello` 以 wasm32-unknown-unknown 构建成功，浏览器中 WebGPU 真实渲染出完整可交互 UI，a11y 树同步暴露，console 无错误。
- 官方构建脚本链（cargo → wasm-bindgen → 静态站点）完整、有文档、可一键构建。
- 未验证项：WebGPU 不可用时的 CPU 回退路径、交互输入深测。

依赖方式：Rune 以本地 path 依赖引入（`.verify/rune` 浅克隆，锁定 commit `02cee232`），不追踪上游 dev 分支变动，保证构建可复现；待 Rune 发布稳定版本后再评估切换到版本化依赖。

## 后果

- 一套代码双端覆盖，Web 路线风险已实证排除。
- 锁定单一 commit，Rune 早期 API 变动不会静默破坏构建，但升级需手动换 commit 并回归验证。
- Windows 构建必须用 Git Bash 跑 `scripts/web-build.sh`（`bash` 默认解析到 WSL 会失败），cargo git 依赖需代理。
- wasm 产物约 25 MB raw / 9.7 MB gzip，生产前需评估 `--size` / `--split` 压缩体积。

## 备选方案

- **Tauri（Web 前端）**：桌面成熟但 Web 端等于纯 Web 应用，无法共享 Rust UI 代码。
- **egui / Dioxus / Slint**：分别受即时模式心智、CSR 运行时体积、DSL 绑定限制，均未做 wasm GPU 渲染冒烟验证，成熟度证据不足。
