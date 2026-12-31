# phimint 架构说明

> 本文面向贡献者与审核者，讲清 phimint 怎么分层、各组件职责边界、一条请求
> 怎么流经系统。安装与上手见 [README](../README.md)，完整命令参考见
> [USAGE.md](USAGE.md)，版本语义见 [versioning-policy.md](versioning-policy.md)。

## 1. 设计原则：产品壳 + 家族库

phimint 的架构原则是 **「phimint 只做产品壳」**。重活全部下沉到 phi 家族
独立库（每个库有自己的仓库、独立发版到 crates.io），phimint 通过纯版本依赖
组合它们：

- **产品归产品，库归库**：机制（编排、工具、组件、协议）进库；措辞、
  默认值、品牌、系统提示词等产品决策留在 phimint。
- **高内聚低耦合**：每个 crate 只回答三个问题——它做什么、对外接口是什么、
  它依赖谁。产品 2/3/N 个都只是消费者，不进库的设计输入。
- **单一真源**：同一能力不在两处各写一份；库提供机制与默认值，产品只覆写
  自己关心的数字（如记忆条目上限）。

## 2. 分层总览

```
┌────────────────────────────────────────────────────────────┐
│  phimint 产品壳（本仓库）                                     │
│  config / TUI 接线 / 审批交互 / 更新器 / banner / 系统提示词     │
├────────────────────────────────────────────────────────────┤
│  phi-agent-tui  产品壳框架（app/render/handlers + 接线词汇）    │
│  phi-tui        聊天式 TUI 组件（transcript/markdown/composer）│
├────────────────────────────────────────────────────────────┤
│  phi-agent      agent 运行时（编排/会话/流式/工具门面/插件）     │
│  ├─ phi-kernel-tools  内核工具（文件/shell/上下文轮转）          │
│  ├─ code-intel        语言智能（LSP/repo map/ripgrep）         │
│  └─ agent-base/agent-works  运行时内核与多 agent 工具箱         │
├────────────────────────────────────────────────────────────┤
│  phi-canvas / phi-tools / phi-ns*   能力包（画布/浏览器/设备）   │
│  phi-telemetry / log-core           可观测（指标/tracing 落盘） │
│  llm-trait / llm-unified            模型接入层（任意模型）       │
└────────────────────────────────────────────────────────────┘
```

## 3. crate 职责表

版本号取自本仓库 `Cargo.toml`（发版时对齐 crates.io）：

| crate | 版本 | 职责 | phimint 侧对应 |
|---|---|---|---|
| phi-agent | 0.26.0 | agent 运行时：编排、会话、流式、工具门面、skill/memory/multi-agent/plugin-wasm | `src/agent/`（装配层） |
| phi-agent-tui | 0.7.0 | 产品壳框架：app/render/handlers/run 与 ShellSpec 接线词汇 | `src/main.rs` 接线 |
| phi-tui | 0.6.0 | 聊天式 TUI 组件：行/转录/流式/markdown/补全 | `src/shell/`（消息与输入） |
| phi-kernel-tools | 0.17.1 | 内核工具：文件、shell、上下文轮转（notes/history/handoff） | `src/shell/context_rotation.rs` |
| code-intel | 0.2.0 | 语言智能：LSP 管理、语言判定、repo map、ripgrep、diagnostics | `src/tools/`（Tool 壳） |
| agent-base | 0.16.2 | 运行时内核契约（guard 判定类型等） | `src/model/lite_pin.rs` |
| agent-works | 0.17.1 | 多 agent 工具箱（子代任务、fan-in 路由） | `src/agent/subagents.rs` |
| phi-canvas | 0.1.3 | 设计画布：本地 HTTP 服务、画布工具、点击事件 | `src/shell/canvas_host.rs` |
| phi-tools | 0.11.1 | 浏览器自动化（22 个 CDP 工具） | `src/tools/browser.rs` |
| phi-ns / phi-ns-desktop | 0.1.1 | 能力包命名空间（sidecar 传输、desk.* 设备能力） | `src/desk/` |
| llm-trait / llm-unified | 0.3.0 / 0.3.2 | 模型接入：provider 抽象、端点预设目录、失败分类 | `src/model/` |
| phi-telemetry | 0.10.0 | 会话指标（session_metrics.json） | 可观测接线 |
| log-core | 0.1.5 | tracing 落盘（session.log 的 LogCoreLayer） | 可观测接线 |

## 4. 一条请求的数据流

```
用户输入（TUI composer）
  → phi-agent-tui run 循环
  → phi-agent agent loop
       ├─ 系统提示词组装（phimint 的产品措辞 + skill/memory 注入）
       ├─ LLM 流式调用（llm-trait provider，模型由 /model 路由器选择）
       ├─ 工具调用 → 工具门面分发
       │     ├─ 内核工具（文件/shell/上下文）→ phi-kernel-tools
       │     ├─ 代码智能（repo map/ripgrep/diagnostics）→ code-intel 核心
       │     └─ 能力包（browser/canvas/desk）→ phi-tools / phi-canvas / phi-ns*
       ├─ 审批门：写操作经 ApprovalHandler（Shift+Tab 实时切换审批档位）
       ├─ VerifyGate 中间件：核验台账（verify_ledger），宣称「已验证」要出证据
       └─ 结果回注上下文（超预算触发上下文轮转：压缩/notes/history/handoff）
  → phi-tui 流式渲染（markdown/宽字符换行/复制）
```

要点：

- **装配在 `src/agent/build.rs`**：一个 `AgentBuilder` 把工具、中间件、
  审批、记忆上限、模型路由全部装好；测试可走无引擎的精简装配。
- **CodeAct 引擎**（代码单元执行，`code-exec` 特性）：编译期开关，
  `--no-default-features` 可整体裁掉；运行时另有开关分层控制。
- **上下文轮转**是内核机制：轮转边界、种子、handoff 由 phi-kernel-tools
  提供，phimint 只定产品数字（token 预算、条目上限）。

## 5. 关键机制

- **会话与持久化**：会话以 JSONL 落盘（`~/.phimint`），`/resume` 恢复；
  每轮事件 JSONL 与 session.log（tracing）双轨留痕，指标进
  session_metrics.json。
- **审批与安全**：工具按危险度分档（只读/写/网络/子进程），审批档位可
  会话内实时切换；配置密钥不落盘。
- **插件**：一套插件三形态（wasm / script / MCP）。WIT + Component Model 只定
  wasm 的进程内调用门（`phi:tool` 的 `executor.invoke`）；MCP 走进程外
  JSON-RPC、script 走子进程，均不经这层。三形态统一的是清单、命名空间、
  能力声明与审批台账；`plugin-wasm` 由 phi-agent 承载，产品只做注册与措辞。
- **自更新**：manifest 拉取 + semver 比对 + sha256 校验后自替换
  （tar.gz / zip 双布局）；发版三源（GitHub / Gitee / AtomGit）同步。

## 6. 跨仓本地开发

`Cargo.toml` 提交的是纯版本依赖。本地联调时在末尾追加不提交的
`[patch.crates-io]`，把兄弟仓（`../phi-agent`、`../phi-tui` 等）接进来：

```toml
# LOCAL DEV ONLY — DO NOT COMMIT
[patch.crates-io]
phi-agent = { path = "../phi-agent" }
```

发版脚本会剥离该段从 crates.io 解析；发版后全家统一恢复本地态。

图中无依赖边的行会报 `"patch not used"`（如 phi-ns-browser / phi-ns-mobile
今日仅是 dev-dep）——预期噪音，行要留：删行后将来依赖边落地会无声走 crates.io。

## 7. 质量门禁

`cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`
为改动合入前置条件，CI 同口径。单文件不超 1000 行（含测试），按职责拆分。