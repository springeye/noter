# Domain docs 布局与消费规则

## 布局
- **single-context**：单一上下文，不分域拆分。
- 根目录 `GLOSSARY.md`：领域术语表。
- `docs/adr/ADR-nnn-*.md`：架构决策记录，编号递增。

## 消费规则
- 涉及领域术语时，先读根 `GLOSSARY.md`。
- 架构决策先查 `docs/adr/`。
- 写新 ADR：用下一个递增编号的新文件（`ADR-<nnn>-<slug>.md`），不修改旧 ADR。
- 术语首次定义写入 `GLOSSARY.md`，不在代码注释里重复定义。
