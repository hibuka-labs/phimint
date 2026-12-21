# scripts/swe_bucketb — SWE-bench 桶B 本地跑批 + 官方判分

`~/swe-envs/` 那 12 道本地环境（见 `~/swe-envs/READY.md`）的跑批与判分管线。
用法与结论见 `notes/swe-bench/bucketB-phimint-vs-hermes-20261220.md`。

| 文件 | 干什么 |
|---|---|
| `run_instance.sh <iid>` | 复位 repo → 跑 phimint headless（face-lite）→ 落 patch → 复位 |
| `judge_instance.sh <iid>` | 打 agent patch + 官方 test patch → 跑官方测试命令 → **官方 `get_eval_report` 判分** |
| `crosscheck.sh <iid>` | 用环境自带的 `run_test.sh` 独立复核（不依赖官方 parser） |
| `judge.py` | 官方 grading 的接线（swebench 5.0.2 的 `get_eval_report`） |
| `swe_parsers.py` | 把上游 parser/constants/grading 从 uv 缓存里按真名注册进来（绕开 docker/unidiff 依赖） |
| `env.sh` | 每道题的工具链环境（venv / nvm / JDK / cmake / ruby）——官方容器里这些都在 PATH 上 |
| `report.py` | 逐道表（读 `_phaseA.tsv` + 各题 verdict） |

## 依赖

- 官方 swebench 5.0.2 的 wheel 缓存：`~/.cache/uv/archive-v0/MGhxwoW5xV04o_HX`
- 带 `pyarrow` / `datasets` 的 python：默认 `~/venvs/claw/bin/python`（`PK_PYTHON` 可覆盖）
- `~/swe-envs/` 的 12 道本地环境（`run_test.sh` / `test_patch.diff` / `ENV.md`）

## 两个已踩过的坑（改脚本前先读 `notes/swe-bench/bucketB-phimint-vs-hermes-20261220.md` §1）

1. **别用 `eval` 跑 `&&` 链** —— xtrace 会多出一行含全部 `-Dtest=` 的命令，
   官方 maven parser 按「一行 trace 配一个 BUILD 结果」配对会整体错位一格 → 假 FAIL。
   本目录统一把命令写进脚本文件用 `bash -x` 跑。
2. **判分前剥 ANSI** —— 仓库自带 `tox.ini` 的 `--color yes` 让 pytest 输出带 ANSI，
   官方 pytest parser 认「行首是 PASSED/FAILED」→ 一条都认不出 → 假 FAIL。
   `judge.py` 自动剥，原始日志留档。

## 产物

全部落 `~/swe-envs/_logs/`：`<iid>.{json,stdout.log,patch,test.log,verdict.json,localtest.log}`、
`_phaseA.tsv`、`_table.json`。
