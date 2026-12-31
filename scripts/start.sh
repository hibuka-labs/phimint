#!/bin/sh
# start.sh — run phimint with every terminal byte recorded.
#
# 用法：sh scripts/start.sh        （照常用 phimint，别的什么都不用记）
#
# 乱掉取证流程（老三样）：
#   1. 屏幕/输入框乱掉 -> 截图发给 Claude
#   2. 按 Ctrl+L 恢复
#   3. 正常退出 phimint，说一声
#
# 每个写到终端的字节都会录进日志（含所有插队的“第二支笔”），
# 文件路径在启动时和退出时都会打印；最近一次固定软链到
# ~/.phimint/tty-capture-latest.log。

set -eu

PHIMINT_BIN="${PHIMINT_BIN:-$(command -v phimint 2>/dev/null || echo "$HOME/.local/bin/phimint")}"
LOG_DIR="$HOME/.phimint"
STAMP="$(date +%Y%m%d-%H%M%S)"
LOG="$LOG_DIR/tty-capture-$STAMP.log"

if [ ! -x "$PHIMINT_BIN" ]; then
    echo "start.sh: phimint not found ($PHIMINT_BIN)" >&2
    exit 1
fi

mkdir -p "$LOG_DIR"
ln -sf "$LOG" "$LOG_DIR/tty-capture-latest.log"

echo "phimint      : $PHIMINT_BIN"
echo "tty capture  : $LOG"
echo "latest link  : $LOG_DIR/tty-capture-latest.log"
echo "（乱掉时：截图 + Ctrl+L，然后正常退出 phimint）"
echo

# macOS/BSD script: every byte the terminal receives lands in the log file.
script -q "$LOG" "$PHIMINT_BIN" "$@"

echo
echo "tty capture saved: $LOG"
