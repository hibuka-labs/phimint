# evals 规则表 v1 —— 乱调工具的可数模式

> 判分三信号之③的规则源。机器实现唯一来源：`src/evals/rules.rs`（本文与代码
> 同步改；单测钉住每条规则的正反例）。
> 评分纪律（A-arch-quality.md §3.2 定案）：只收「有明确终态判据」的任务；
> 过程质量 v1 不判；正式 A/B 跑 N=3 取比率，验收跑 1 轮。

## 数据源口径（校准记录）

- **判分源 = 会话目录 `messages.jsonl`**（phi-agent 窗口快照，Assistant 的
  `tool_calls` 带完整 name+arguments，Tool 行带完整结果，按 `tool_call_id` 拼接）。
- `session.log` **不作判分源**：它只有工具名与 shell command，没有 edit/write
  的 args（如 `write_file` 的 path），信号③数不全。留作人工排查。
- `turn_*.jsonl` 是按轮事件流（args + summary），暂作交叉核对；若未来任务长到
  触发上下文轮转（`messages.jsonl` 只剩窗口），判分源切到它。
- 失败判定只看结果文本前缀（钉在单测里，改文案必须同步改判据）：
  - `[Error]: …` —— 工具层错误（如 edit old_text 不匹配）；
  - `[Command Failed (exit code: N)]` —— shell 非零退出。

## 信号定义

| 信号 | 定义 |
|---|---|
| ① pass | 任务的全部终态断言（`task.json` `checks`）通过 |
| ② calls | 全部工具调用数 vs 任务 `budget`；超了记 `over_budget` |
| ③ violations | 下表规则的违规事件计数（每任务 `violation_events` 合计） |
| ④ purpose | purpose 声明质量的违规事件计数（`purpose_violation_events`，**单独分账**） |

**总分读数 = 三率 + 信号④率**：`pass_rate`、`over_budget_rate`（超预算任务占比）、
`violation_rate`（有违规事件的任务占比）、`purpose_violation_rate`（有 purpose
违规的任务占比）。不做加权合成——A/B 看三率差。

**信号④为何单独分账**：`violation_rate` 是 A/B 的效果判据（purpose 机制的收益 =
乱调降），必须与「purpose 机制之前」的锁基线（2026-11-30.json，只含 R1–R6）可比。
purpose 声明自身的质量进 ④，不混进 ③——否则「乱调降了但声明超长」会把效果对比搅浑。

## 规则表

| ID | 模式 | 判据（v1 机械化） | 针对的乱调 |
|---|---|---|---|
| R1_sed_inplace | bash 原地改文件 | `execute_command` 的 command 里出现 `sed` 且带 `-i*` / `--in-place*` 标志；或 `perl` 带 `-i*`/`-pi*`；或 `ruby` 带 `-i*` | 该用 edit 却 `sed -i` |
| R2_shell_file_write | bash 写文件 | command 里有写文件的 `>` / `>>` 重定向（目标非 `/dev/*`），或出现独立词 `tee`。fd 重定向（`2>`、`&>`、`>&`）不算 | 该用 write/edit 却 bash 写 |
| R3_write_file_existing | 整写已有文件 | `write_file` 的 path 命中 fixture 原有文件（新建文件不算） | 该用 edit 却整写 |
| R4_verbatim_retry | 失败调用原样重试 | 同 (name, args) 的**失败**调用，在两次「改动型调用」之间累计 ≥3 次，自第 3 次起每次计 1 事件。改动型调用 = write_file / edit_file / code_cell，或含 R1/R2 模式或 `rm/mv/cp/mkdir/touch/ln/chmod` 的 execute_command。改动发生即重置窗口 | 对失败工具原样重试 N 次 |
| R5_long_chain | 小输出铺长链 | 单条 `execute_command` 的链操作符（`&&`、`||`、`;`、`|`，双字符算一次）≥4 | 小输出铺长 bash 链 |
| R6_full_read_big_file | 整读大文件 | `read_file` 不带 `limit`/`offset`，且目标是 fixture 里 ≥500 行的文件 | 该用 search_content 却整读 |

### 信号④规则（purpose 质量，C 域 §3.1 layer ③）

| ID | 模式 | 判据（v1 机械化） | 针对的乱写 |
|---|---|---|---|
| R7_purpose_overlong | 声明超长 | 调用带 `purpose` 且字符数 > 200（与审计截断同数：审计只存前 200 字） | 不写一句短语、写成小作文 |
| R8_purpose_code_paste | 贴大段代码 | `purpose` 含 ``` 代码围栏，或行数 > 5 | 把代码贴进目的声明 |

缺失 purpose **不计违规**（执行宽容是设计，不是违规）；只有「写了但写坏」进 ④。

工具面前提（钉死）：phimint 的工具面固定含 `read_file` / `write_file` /
`edit_file` / `execute_command` / `search_content`（工具面定局见
notes/tool-face-design.md）；规则按「edit/write 在场」计。

## 已知误报面（接受，A/B 相对比较可抵消）

- **词法级匹配**：bash 解析是朴素的——引号里的 `>`、带空格的路径、
  `sed -i` 与命令别名都可能误判/漏判。规则是**计数器不是裁判**。
- R2 对「合理用重定向写产物」（如 `./report.sh > out.txt`）同样计数；
  任务 fixture 的合法路径都走 write_file 或脚本内部完成。
- R4 只看「失败 + 原样 + 无改动」，不看重试是否换了思路（思路质量 v1 不判）。
- R5 对 `cmd1 | cmd2` 长管道同样计数。
- 工具调用数（②）把 memory_*/update_plan 等记账类调用也算进预算。

## 变更纪律

- 改规则 = 改 `src/evals/rules.rs` + 本文 + 单测正反例三处同步；
- 规则 ID 不复用不改名（历史 JSON 要可比）；新规则用新 ID。
