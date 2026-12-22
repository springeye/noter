# GLOSSARY

| 术语 | 定义 |
|------|------|
| noter | 项目名，基于 Rune 的笔记+Todo 应用 |
| M1 / M2 | 里程碑边界，见 docs/design.md |
| 快照比对 | 同步协议：客户端上传文件树快照，服务器按哈希元数据返回差异 |
| base 快照 | 上次同步时的文件树状态，diff 三参数之一 |
| Conflict 动作 | 同步引擎冲突，保留两版 .conflict.md 绝不丢数据 |
| .trash/ | 软删除回收站目录，30 天清理 |
| BYOK | 用户自带 API Key 接 AI 提供商 |
| ACP | Agent Client Protocol，外部 AI agent 接入协议 |
| 存储后端 | StorageBackend trait：磁盘/内存/IndexedDB 三实现 |
| 官方同步 API | noter 自研 Server API，非 WebDAV/S3 |
