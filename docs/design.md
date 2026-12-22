# noter 设计共识

## 定位

基于 anomalyco/rune（Rust UI 框架，自研 GPU 渲染 + Taffy 布局）的笔记+Todo 应用，一套 Rust 代码覆盖桌面（Windows/macOS/Linux）与 Web（wasm32 + WebGPU，旧浏览器回退 CPU 渲染）。项目代号 noter。

## 数据模型

- 纯 Markdown 文件，目录结构即多级目录
- Todo = Markdown 任务复选框（`- [ ]` / `- [x]`），全库聚合视图（comrak 任务列表 AST）
- 删除 = 软删除进 `.trash/` 目录，30 天自动清理

## 同步（自研 Server API，无 WebDAV/S3）

- 协议：文件级快照比对 + 服务器持久哈希元数据索引（PostgreSQL），请求只传变更清单
- 实时性：SSE 推送变更信号触发客户端比对拉取，内容不走推送
- 触发：编辑防抖自动上传 + SSE 信号 + 启动/窗口聚焦强制同步 + 手动按钮
- 冲突：保留两版 `xxx.conflict.md`，用户手动处理，绝不丢数据
- 离线：桌面本地文件副本；Web 端 IndexedDB 文件副本级离线
- 存储后端 trait：本地磁盘 / 内存 / IndexedDB 三个实现，同步引擎双端复用

## 服务端

- Rust (Axum + PostgreSQL + sqlx)；托管 + Docker Compose 自部署双形态
- 账号：邮箱+密码（argon2），JWT；Web 端 httpOnly+SameSite Cookie，桌面端 keyring crate 接系统凭据库
- 存储：文件存服务器磁盘，PG 只存账号+元数据（路径/哈希/mtime/大小）
- 同步引擎独立 crate，客户端与服务端共用比对/冲突逻辑

## AI 功能（M1）

- 内联：选中改写/续写/总结/翻译 + 斜杠命令；侧边栏对话（引用当前笔记/全库检索上下文）
- 提供方：BYOK 多提供商（OpenAI 兼容协议 + Anthropic + Ollama 本地），Key 存系统凭据库；官方托管代理 M2
- ACP（Agent Client Protocol）：noter 作为宿主接入外部 AI agent，进阶能力

## 插件系统（M2）

- WASM 沙箱（wasmtime/extism）；M1 只预留命令/面板扩展点
- 受限能力模型：manifest 声明式权限清单；UI 扩展点+内容读写+事件订阅；任意网络走宿主代理
- 主题插件是标准插件类型之一（见 Theming）

## 主题系统（Theming）

- 主题 = 设计 token 包；UI 全部消费语义 token，禁止硬编码颜色（M1 第一天按此实现）
- M1 内置：浅色/深色/跟随系统
- M2 主题插件：WASM 插件声明 token 覆盖表（无代码逻辑），需通过可访问性校验（对比度 4.5:1 等）
- 注：Rune 无浏览器 CSS，token 表是 Rust/WASM 侧数据结构，HTML 原型的 CSS 变量仅为设计阶段等价表达

## 技术选型清单

| 层 | 选择 |
|---|---|
| UI | Rune + rune-kit，渲染器按平台默认（Metal/wgpu/WebGPU） |
| Markdown 解析 | comrak（GFM 兼容） |
| 编辑器 | 源码+预览分屏（可切单栏）；WYSIWYG M2 |
| 全文搜索 | 客户端本地 Tantivy 索引（离线可搜，同步后增量重建），M1 含 |
| 网络 | reqwest + reqwest-eventsource；Web 经 wasm 兼容层 |
| 序列化 | serde / serde_json；文件哈希 blake3 |

## 设置页（M1 全套八组）

外观 / 编辑器 / 同步 / 账号 / AI / 插件（占位）/ 快捷键 / 关于

## UI 设计资产

- `design-system/noter/MASTER.md` — 设计规范（Minimalism & Swiss、暖墨 #78716C + 琥珀 #D97706、Inter、App Shell 三栏、密度档 7）
- design mockups `workspace.html`、`todos.html`、`login.html` — 可交互 HTML 原型（已评审通过）

## M1 边界总表

- **M1** = 多级目录 + Markdown 编辑器（分屏）+ Todo 聚合 + 账号 + 自研同步 API（含 SSE + 全文搜索 + AI 内联/对话 + 全套设置）+ 桌面/Web
- **M2** = iOS/Android、WYSIWYG、插件系统（WASM+主题插件）、官方托管 AI 代理、实时协作、变更游标协议、OAuth/魔法链接、Web 离线增强

## 落地前必须验证的风险

- Rune wasm/WebGPU 目标成熟度（Web 路线前提，第一件事做渲染冒烟验证）
- Rune 早期 API 变动风险
- 各 crate（comrak/Tantivy/keyring/reqwest-eventsource/blake3）版本与 wasm 兼容性未核实
