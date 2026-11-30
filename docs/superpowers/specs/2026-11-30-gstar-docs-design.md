# G-Star 毕业晋升文档补齐 — 设计（2026-11-30，已获用户批准）

## 目标

满足 G-Star 毕业认证的三块文档要求：架构说明、应用案例、官网/README 露出
AtomGit 仓库地址。用户当前为孵化项目（组织项目，组织 1 人，适用
「组织成员 <50 人」档）。

## 交付物

| 交付物 | 位置 | 语言 | 说明 |
|---|---|---|---|
| 架构说明 | `docs/ARCHITECTURE.md` | 中文 | 沿用 `docs/versioning-policy.md` 中文先例；G-Star 审核直接可读 |
| 应用案例 | `docs/CASES.md` | 中文 | 核心案例=自研自用（用户拍板）；外部案例留模板占位，后续补充 |
| AtomGit 链接 | `docs/index.html`、`docs/zh/index.html` 页脚；`README.md`、`README.atomgit.md` 文档区 | — | 英文官网页脚 0 处 AtomGit 是唯一缺口；中文页页脚补 AtomGit 仓库链接（正文已有一处）；双 README 加两份新文档的链接 |

## 内容约束（硬规矩）

- **只写可验证事实**：版本号取自 Cargo.toml、提交/发版数取自 git 与
  CHANGELOG、渠道信息取自 CHANGELOG 0.15.0 条目。不编造效率百分比、
  不编造外部用户、不夸大。
- 应用案例的证据指针指向真实记录（CHANGELOG、git tag、crates.io、发版渠道）。
- 外部团队案例模板只搭结构（谁/场景/问题/效果），不填虚构内容。

## 架构说明大纲

1. 分层总览（ASCII 图）：产品壳 → 运行时 → 内核工具/语言智能 → TUI/多 agent/可观测
2. crate 职责表：名称、版本（Cargo.toml 实测）、职责、边界
3. 一条请求的数据流：输入 → agent loop（build.rs 装配 AgentBuilder + VerifyGate 中间件）→ 工具门面 → 结果回注 → TUI 渲染
4. 关键机制：会话与上下文轮转、审批门、CodeAct 引擎（code-exec 特性编译期开关）、插件（wasm/script/mcp 三形态）、自更新
5. 跨仓本地开发：`[patch.crates-io]` 兄弟仓约定

## 应用案例大纲

1. 核心案例：用 phimint 开发 phi 家族 20 个 crate 与 phimint 自身
   - 工作类型：功能开发 / 跨仓重构 / 发版链 / bug 根因诊断 / 测试门禁
   - 规模事实：118 个 Rust 源文件、近 3 个月 245 次提交、18 个正式版本、
     三源发版（GitHub/Gitee/AtomGit）、5 种安装渠道
   - 证据：CHANGELOG、git log/tag、crates.io 版本、AtomGit 仓库
2. 外部案例模板（占位）

## 链接改动明细

- `docs/index.html` 页脚 Resources 栏：GitHub 后插入 AtomGit 链接（现为空行位置）
- `docs/zh/index.html` 页脚资源栏：Gitee（zh-only）后插入 AtomGit（zh-only，同属性模式）
- `README.md` / `README.atomgit.md`：文档区加 `[架构说明](docs/ARCHITECTURE.md)` 与 `[应用案例](docs/CASES.md)` 相对链接

## 验收

- 新文档中的每个版本号/数字与来源一致（Cargo.toml / git / CHANGELOG）
- 四个文件的链接语法正确、相对路径存在
- 不改任何 Rust 代码，质量门禁不受影响

## 不做

- 英文版架构文档（YAGNI，后续需要再补）
- 官网正文大改、虚构外部案例、效率百分比类宣传数字