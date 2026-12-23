# 项目开发规则

项目文档统一存放在 `docs/`；各类文档的职能与格式约束见 `docs/README.md`。

## 文档索引

按任务需要加载，不要一次性全读：

- `docs/README.md`：各类文档的职能、目录归属、格式约束与工作约定。写文档前加载。
- `README.md`：项目背景与功能基本介绍。默认不修改。
- `docs/development.md`：开发环境、本机工具链、常用命令、构建缓存、安装包构建、CI 与发布流程。涉及环境、构建、发布或 Windows Cargo 时加载。
- `docs/git-conventions.md`：分支、提交信息、提交前检查、版本标签、PR 与禁止事项。涉及 `commit`、`push`、`tag`、PR 时加载。
- `docs/design/`：设计规范与契约。`workstation-positioning.md` 产品定位判据；`architecture.md` 核心运行机制（默认不随版本修改）；`agent-integration.md` Agent 接入规范（与 `architecture.md` 冲突时以后者为准）；`agent-acp-contract.md` 交给 TomatoAgent 侧的 ACP 契约；`design-language.md` 设计语言。
- `docs/execution-plans/`：实施计划。开始任务前查看相关计划恢复上下文。
- `docs/development-logs/`：按日期归档的开发日志。查看最近记录恢复上下文。
- `docs/releases/`：版本发布说明，由 Release workflow 直接发布。
