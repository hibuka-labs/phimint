#!/usr/bin/env bash
# release-preflight.sh — 一次性 GO/NO-GO 闸。过了闸，发布链零复核直跑。
# 用法: bash release-preflight.sh          # 全家族
# 退出码: 0 = GO；1 = NO-GO（原因打印在最后）；2 = 用法/环境错
set -euo pipefail
WORKSPACE="${WORKSPACE:-$(cd "$(dirname "$0")/../.." && pwd)}"
MATRIX="$WORKSPACE/phimint/deploy/version-matrix.md"
FAIL=0; NOTES=()

say()  { printf '%s\n' "$*"; }
pass() { printf '  ✓ %s\n' "$*"; }
fail() { printf '  ✗ %s\n' "$*"; FAIL=1; }
note() { printf '  · %s\n' "$*"; NOTES+=("$*"); }

# 拓扑序（version-matrix H4 的机器可执行形态；改矩阵必须同步改这里）
CHAIN=(agent-types agent-base agent-works phi-kernel-tools phi-agent phi-agent-tui code-intel phi-tui codexec-js)

say "== 1. 矩阵在位 =="
[ -f "$MATRIX" ] && pass "version-matrix.md" || fail "version-matrix.md 缺失（W1 真源没了）"

say "== 2. 分支与工作区（每仓） =="
for r in "${CHAIN[@]}"; do
  d="$WORKSPACE/$r"
  [ "$r" = agent-types ] && d="$WORKSPACE/agent-base"   # workspace member
  [ -d "$d" ] || { fail "$r 目录不存在"; continue; }
  br=$(git -C "$d" branch --show-current 2>/dev/null || echo "?")
  [ "$br" = main ] || fail "$r 不在 main（${br}）"
  # 剥离态判定：committed 的 Cargo.toml 不得带 [patch.crates-io] / 外部 path
  if git -C "$d" show HEAD:Cargo.toml 2>/dev/null | grep -q '^\[patch\.crates-io\]\|path = "\.\.'; then
    note "$r committed Cargo.toml 带本地 overlay——发布链边发边剥（自动处置）"
  fi
  dirty=$( (git -C "$d" status --short | grep -v '^??' || true) | wc -l | tr -d ' ')
  [ "$dirty" = 0 ] && pass "$r clean@$br" || note "$r $dirty 个未提交改动（确认是发版正主，禁 stash 误伤）"
done

say "== 3. 专利闸（PATENT_HOLD 按 commit；push 即公开） =="
# 判据真源: version-matrix.md 专利闸表（本地文件，不入库——专利情报不进公网）。
if [ -f "$MATRIX" ]; then
  while read -r r sha; do
    [ -n "$r" ] || continue
    d="$WORKSPACE/$r"
    [ -d "$d" ] || continue
    if git -C "$d" merge-base --is-ancestor "$sha" origin/main 2>/dev/null; then
      fail "$r $sha 已进 origin —— 专利按住项被推了！立即停下报告"
    else
      pass "$r $sha 仍未推（按住中）"
    fi
  done < <(grep -oE '^\| [a-z-]+ \| [0-9a-f]{7,10} \|' "$MATRIX" | awk -F'|' '{print $2, $3}' || true)
else
  fail "version-matrix.md 缺失，专利闸无判据"
fi

say "== 4. CI 与门禁 =="
if command -v gh >/dev/null; then
  for r in "${CHAIN[@]}"; do
    [ "$r" = agent-types ] && continue
    [ "$r" = codexec-js ] && continue   # 首发仓无 CI 史
    c=$(gh run list -R "hibuka-labs/$r" --limit 1 --json conclusion --jq '.[0].conclusion' 2>/dev/null || echo "?")
    [ "$c" = success ] && pass "$r CI green" || note "$r CI=${c}（发布链剥壳落库后会重跑）"
  done
else
  note "gh 不可用，CI 检查跳过"
fi

say "== 5. 凭据 =="
if [ -s "$HOME/.cargo/credentials.toml" ] && grep -q "token" "$HOME/.cargo/credentials.toml" 2>/dev/null; then
  pass "cargo registry token 在位"
else
  fail "cargo 凭据缺失（cargo login）"
fi
if gh auth status >/dev/null 2>&1; then pass "gh 登录"; else fail "gh 未登录"; fi
# 代理（deploy/.env 的 RELEASE_PROXY；探活不通就裸连，不阻断）
PROXY_CFG="$WORKSPACE/phimint/deploy/.env"
if [ -f "$PROXY_CFG" ] && grep -q '^RELEASE_PROXY=' "$PROXY_CFG"; then
  P=$(grep '^RELEASE_PROXY=' "$PROXY_CFG" | tail -1 | cut -d= -f2-)
  if curl -s -m 3 -x "$P" -o /dev/null https://crates.io 2>/dev/null; then
    pass "代理可用（${P}）"
  else
    note "代理 $P 探活失败——按设计裸连继续"
  fi
else
  note "未配置 RELEASE_PROXY（deploy/.env）——直连"
fi

say ""
if [ "$FAIL" = 0 ]; then
  say "GO —— 闸通过。执行: bash scripts/release-kit/family-publish.sh（发布链零复核直跑）"
  exit 0
else
  say "NO-GO —— 修完上面 ✗ 再来（✗ 均为发布链可自动处置项时可直接跑链）。"
  exit 1
fi
