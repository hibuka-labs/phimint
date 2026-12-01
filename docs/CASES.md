# phimint 应用案例

> 本文记录 phimint 的真实使用案例。所有数字与事实均可在对应证据指针处
> 核验；未发生的不写，外部案例到来后补充到第 3 节。

## 1. 核心案例：用于 phi 家族与 phimint 自身的开发

**使用方**：phimint 团队自研自用（dogfooding）——phimint 是团队的日常
开发工具，phi 家族与 phimint 自身的开发全程由 AI 编码 agent 驱动完成，
phimint 即其中的主力工具之一。

**场景**：一个跨 20 个 crate 的多仓 Rust 项目群（phi-agent 运行时、
phi-tui 组件库、code-intel 语言智能、phi-kernel-tools 内核工具、
agent-base / agent-works 内核与多 agent、phi-canvas、phi-tools、
phi-ns 能力包、phi-telemetry / log-core 可观测等），加 phimint 产品壳
本体（118 个 Rust 源文件）。

**用 phimint 做的工作类型**：

| 工作类型 | 说明 |
|---|---|
| 功能开发 | 会话恢复（/resume）、任务面板、模型路由（/model）、技能系统、设计画布等 |
| 跨仓重构 | TUI 组件从产品下沉为 phi-tui / phi-agent-tui 独立 crate（跨 5 仓的接口重排） |
| 发版链 | 多仓发版、crates.io 发布、三源产物同步、自更新校验 |
| bug 根因诊断 | 崩溃报告聚类定位（如 wasmtime macOS 竞态）、API 病理形态辨识、TTY 状态污染排查 |
| 测试与门禁 | 回归棘轮（测试数基线）、覆盖率基建、无终端 PTY 端到端自测 |

**效果与规模事实**（均可核验）：

- phi 家族核心 crate 全部独立发版至 crates.io：phi-agent 0.25.0、
  phi-tui 0.5.0、phi-kernel-tools 0.17.0、phi-agent-tui 0.6.0、
  code-intel 0.1.3、agent-base 0.16.1、phi-canvas 0.1.2、phi-tools 0.11.0、
  phi-telemetry 0.10.0、log-core 0.1.5 …
- phimint 本体：2026-08 以来 312 次提交、18 个正式版本（0.1.0 → 0.15.0，
  首发 2026-10-07，最近一次发版 2026-11-27），发版节奏约每周 2~3 个。
- 三源发版：每个版本的产物同步上传 GitHub、Gitee、AtomGit 三个代码托管
  平台（v0.15.0 起 AtomGit 为正式发版渠道）。
- 5 种安装渠道：brew、npm、cargo、scoop、curl 一行命令（winget 清单已
  备好），内置 `phimint update` 自更新（sha256 校验后自替换）。
- 质量闭环：`cargo fmt / clippy / test` 门禁 + CI 同口径，改动未过门禁
  不合入。

**证据指针**：

- [CHANGELOG.md](../CHANGELOG.md) — 18 个正式版本的逐版变更
- git 仓库 tag 与提交历史 — 312 次提交（2026-08 起）
- [crates.io 上的 phi-agent](https://crates.io/crates/phi-agent) 等家族 crate
- [AtomGit 仓库与 Releases](https://atomgit.com/hibuka-labs/phimint)
- [docs/ARCHITECTURE.md](ARCHITECTURE.md) — 被开发系统自身的架构文档

**对「可持续维护能力」的佐证**：近 3 个月持续高频提交（312 次）、
18 个版本的稳定发版节奏、CHANGELOG 逐版留痕、版本语义公开
（[versioning-policy.md](versioning-policy.md)）。

## 2. 案例小结

单人组织、跨 20 crate 的项目群，日常开发即 phimint 的真实使用现场：
它读代码、改代码、编译、跑测试、定位根因、走发版链——这些不是演示
脚本，而是本仓库提交历史里可逐条对照的实际工作。

## 3. 外部团队案例（模板，待补充）

> 外部团队开始使用后，按下述结构补充真实素材；没有素材前不写。

### 案例 N：〈团队/项目名〉

- **使用者**：〈团队/项目，一句话背景〉
- **场景**：〈在什么开发场景下使用 phimint〉
- **解决的问题**：〈之前卡在哪，现在怎么解决〉
- **效果**：〈可核验的事实/数据〉
- **证据**：〈链接或记录〉

## 4. 参与贡献

欢迎开发者试用并在 [Issues](https://atomgit.com/hibuka-labs/phimint/issues)
反馈；贡献流程见 [CONTRIBUTING.md](../CONTRIBUTING.md)。上手可以从标记
`good first issue` 的任务开始，也欢迎直接认领感兴趣的方向。