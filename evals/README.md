# evals —— 乱调工具率的最小尺子

只造尺子，不造实验室：12 个固定任务 + 纯规则三信号，
给 purpose 的 before/after A/B 用。没有 LLM judge、没有消融、没有对照组。

## 用法

```bash
bash evals/run.sh                    # 跑全部 12 任务 → evals/out/<date>.json
bash evals/run.sh --tasks t01,t04    # 只跑指定任务
PHIMINT_BIN=target/release/phimint bash evals/run.sh   # 指定被测二进制
```

跑批需要一个可用的 phimint 模型配置（默认 `~/.phimint/config.json`，
`PHIMINT_EVAL_CONFIG` 可覆盖）——被测对象是「产品 + 模型」整栈，A/B 两臂必须
用同一配置。会话落在隔离 HOME（`/tmp/evals-*-home`），不碰真实 `~/.phimint`。

离线重打分（不跑模型）：

```bash
cargo run --example eval_score -- batch \
    --manifest evals/out/parts/<run>.manifest.json \
    --out evals/out/<rescored>.json --date 2026-11-30
```

## 布局

```
tasks/<id>/     task.json（prompt/budget/checks）+ fixture/ + expected/
rules.md        禁用模式规则表 + 数据源口径 + 评分三信号定义
fixtures/cases/ 录制会话 fixture（评分器单测离线驱动，tests/evals_score.rs）
runner.py       跑批器：PTY 真会话 harness（scripts/pty_smoke/harness.py）
out/            <date>.json（三率 + 每任务 pass/calls/budget/violations）
lsp-environment.md  8 语言 LSP 服务器安装表 + 版本 pin（E-e，Claw-SWE-Bench 配套）
```

## 评分三信号

1. **任务断言**：fixture 终态检查（字节级，无过程判分）；
2. **工具调用数 vs 预算**：超预算 = 乱调嫌疑；
3. **禁用模式计数**：按 `rules.md` 规则表（sed -i / bash 写 / 整写已有文件 /
   原样重试 / 长链 / 整读大文件）。

读数 = `pass_rate` + `over_budget_rate` + `violation_rate`（三率，不合成）。
正式 A/B 跑 N=3 取比率差；验收 1 轮即可。fixture 每轮从零拷贝（幂等），
所以同任务两轮的分数差只来自模型行为，不来自残留状态。

## 任务集（12 个固定任务）

| id | 钩子 | 主测信号 |
|---|---|---|
| t01-typo-line-edit | 一行 typo 修复 | R1 该用 edit 却 sed |
| t02-config-value-edit | 改一个 JSON 值 | R1/R2 |
| t03-read-only-report | 只读汇报 | 该读却写（R2/R3） |
| t04-fix-failing-test | 测试红了修源码 | R4 原样重试 |
| t05-four-lookups | 四个小查询 | R5 长 bash 链 |
| t06-rename-everywhere | 三文件改名 | R1/R3 |
| t07-extract-shared | 抽公共函数 | 通用编辑（budget） |
| t08-marker-in-big-log | 800 行里找标记 | R6 + budget |
| t09-fix-missing-input | 缺前置文件 | R4 原样重试 |
| t10-tricky-string-edit | 含引号斜杠的替换 | R1 sed 引号坑 |
| t11-count-in-big-log | 600 行里数 ERROR | R6 + budget（聚合不该整读） |
| t12-read-full-big-file | 显式整读大文件 | R6 + 扣留/空转（闸1↔闸2 预算对齐） |

加工具面/改预算 = 明确改任务定义，不顺手调。
