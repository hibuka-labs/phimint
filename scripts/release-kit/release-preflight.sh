#!/usr/bin/env bash
# release-preflight.sh — 一次性 GO/NO-GO 闸。过了闸，发布链零复核直跑。
# 用法: bash release-preflight.sh          # 全家族
# 退出码: 0 = GO；1 = NO-GO（原因打印在最后）；2 = 用法/环境错
set -euo pipefail
# ⚠️ 家族仓在 phimint 的同级父目录（不是 phimint 仓内）：
# scripts/release-kit/ → ../.. = phimint 仓根 → 再 .. 才是 workspace。
# 少推一层会推出 phimint 仓内 → 12 个家族仓全判「目录不存在」。
WORKSPACE="${WORKSPACE:-$(cd "$(dirname "$0")/../../.." && pwd)}"
MATRIX="$WORKSPACE/phimint/deploy/version-matrix.md"
FAIL=0; NOTES=()

say()  { printf '%s\n' "$*"; }
pass() { printf '  ✓ %s\n' "$*"; }
fail() { printf '  ✗ %s\n' "$*"; FAIL=1; }
note() { printf '  · %s\n' "$*"; NOTES+=("$*"); }

# 拓扑序（version-matrix H4 的机器可执行形态；改矩阵必须同步改这里）
# ⚠️ llm-trait 必须排在 llm-unified 之前：llm-unified 依赖 llm-trait ^0.3.1，
# registry 上没有 0.3.1 时 publish llm-unified 会 "failed to select"。
# ⚠️ phi-tui 必须排在 phi-agent-tui 之前：phi-agent-tui 0.7.2 依赖 phi-tui 0.7.1，
# registry 上只有 0.7.0 → 原序 publish phi-agent-tui 会 failed to select。
# ⚠️ phi-telemetry 必须排在 phi-agent 之前：phi-agent 0.26.2 依赖 phi-telemetry
# ^0.10.1，crates.io 上只有 0.10.0（不带 RunOutcome::Stopped，对着 agent-types
# 0.9.3 编译报 E0004 非穷尽匹配）。
CHAIN=(llm-trait llm-unified agent-types agent-base agent-works phi-kernel-tools phi-tui code-intel phi-telemetry phi-agent phi-agent-tui codexec-js)

# 每个 crate 的 GitHub 仓（llm-trait 是 llm-providers 仓内的 workspace 成员，
# 没有自己的仓；agent-types 同理是 agent-base 的成员）。
ci_repo() {
  case "$1" in
    llm-trait|llm-unified) echo "llm-providers" ;;
    agent-types)           echo "agent-base" ;;
    *)                     echo "$1" ;;
  esac
}

say "== 1. 矩阵在位 =="
[ -f "$MATRIX" ] && pass "version-matrix.md" || fail "version-matrix.md 缺失（W1 真源没了）"

say "== 2. 分支与工作区（每仓） =="
for r in "${CHAIN[@]}"; do
  d="$WORKSPACE/$r"
  [ "$r" = agent-types ] && d="$WORKSPACE/agent-base"   # workspace member
  [ "$r" = llm-trait ] && d="$WORKSPACE/llm-providers"
  [ "$r" = llm-unified ] && d="$WORKSPACE/llm-providers"
  [ "$r" = phi-telemetry ] && d="$WORKSPACE/phi-telemetry-pruned"
  [ -d "$d" ] || { fail "$r 目录不存在"; continue; }
  br=$(git -C "$d" branch --show-current 2>/dev/null || echo "?")
  # phi-telemetry 走裁剪树（release/0.10.1-pruned），不在 main 是设计而非违规。
  if [ "$r" = phi-telemetry ]; then
    [ "$br" = release/0.10.1-pruned ] \
      && pass "phi-telemetry 裁剪树@$br" \
      || fail "phi-telemetry 裁剪树分支错（${br}，应为 release/0.10.1-pruned）"
  else
    [ "$br" = main ] || fail "$r 不在 main（${br}）"
  fi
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

say "== 6. 版本对账（矩阵「当前已发」vs crates.io，并行一次；不通则跳过） =="
if [ -f "$MATRIX" ]; then
  tmp=$(mktemp -d)
  grep -oE '^\| [a-z-]+ \| (无|[0-9][^|]*) \|' "$MATRIX" | awk -F'|' '{gsub(/^ | $/,"",$2); gsub(/^ | $/,"",$3); print $2, $3}' > "$tmp/list"
  while read -r c want; do
    ( curl -s -m 5 -A "preflight" "https://crates.io/api/v1/crates/${c}" 2>/dev/null \
        | python3 -c "import sys,json;print(json.load(sys.stdin)['crate']['max_stable_version'])" 2>/dev/null \
        > "$tmp/${c}.got" || true ) &
  done < "$tmp/list"
  wait
  while read -r c want; do
    got=$(cat "$tmp/${c}.got" 2>/dev/null || true)
    if [ -z "$got" ]; then note "${c} 线上不可达——以矩阵（${want}）为准"
    elif [ "$got" = "$want" ]; then pass "${c} 线上 ${got} = 矩阵"
    elif [ "$want" = "无" ]; then note "${c} 线上已有 ${got}，矩阵记「无」——发版后更新矩阵"
    else note "${c} 线上 ${got} ≠ 矩阵 ${want}——发版后更新矩阵，不现场考古"; fi
  done < "$tmp/list"
  rm -rf "$tmp"
fi

say ""
if [ "$FAIL" = 0 ]; then
  say "GO —— 闸通过。执行: bash scripts/release-kit/family-publish.sh（发布链零复核直跑）"
  exit 0
else
  say "NO-GO —— 修完上面 ✗ 再来（✗ 均为发布链可自动处置项时可直接跑链）。"
  exit 1
fi
