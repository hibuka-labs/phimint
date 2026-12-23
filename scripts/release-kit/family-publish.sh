#!/usr/bin/env bash
# family-publish.sh — 家族发布链：剥 overlay → publish（单发重试）→ stripped 落库 → push。
# 拓扑序硬编码（H4），下家等上家落到 registry 才动。
# 用法: bash family-publish.sh [--from CRATE]   # 断点续传：state.json 自动跳过已发
# 前置: release-preflight.sh 打出 GO。
set -uo pipefail
# ⚠️ 家族仓在 phimint 的同级父目录（不是 phimint 仓内）：
# scripts/release-kit/ → ../.. = phimint 仓根 → 再 .. 才是 workspace。
# 少推一层会推出 phimint 仓内 → 12 个家族仓全判「目录不存在」。
WORKSPACE="${WORKSPACE:-$(cd "$(dirname "$0")/../../.." && pwd)}"
KIT="$(cd "$(dirname "$0")" && pwd)"
STATE="$KIT/state.json"
# 拓扑序（真源 deploy/version-matrix.md H4 的机器可执行形态）。
# ⚠️ 矩阵 H4 原序把 phi-tui 排在 phi-agent-tui 之后，但 phi-agent-tui 0.7.1 依赖
# `phi-tui 0.7.0`（registry 上只有 0.6.0）→ 按原序 publish phi-agent-tui 会
# "failed to select a version"。实际序：phi-tui 必须前置。
# ⚠️ llm-trait 必须在 llm-unified 之前：cargo 打包 llm-unified 时会把
# `llm-trait` 路径依赖改写成 registry 依赖并重新解析——实测 llm-trait 0.3.1
# 未上线时 `cargo package -p llm-unified` 直接报
# "failed to select a version for the requirement `llm-trait = ^0.3.1`"。
# ⚠️ phi-telemetry 必须在 phi-agent 之前：phi-agent 0.26.2 钉 phi-telemetry
# ^0.10.1，registry 上只有 0.10.0（不带 RunOutcome::Stopped，对 agent-types
# 0.9.3 编译报 E0004）。
# ⚠️ phi-tui 必须在 phi-agent-tui 之前：phi-agent-tui 0.7.2 钉 phi-tui 0.7.1，
# registry 上只有 0.7.0。
# 改动矩阵必须同步改这里 + release-preflight.sh 的 CHAIN。
CHAIN=(llm-trait llm-unified agent-types agent-base agent-works phi-kernel-tools phi-tui code-intel phi-telemetry phi-agent phi-agent-tui codexec-js)

FROM=""
if [ "${1:-}" = "--from" ]; then FROM="${2:-}"; fi

say() { printf '\n== %s\n' "$*"; }

# 代理（deploy/.env 的 RELEASE_PROXY）：探活通就用，不通裸连——代理永不阻断发布。
# 只给国外站点用：NO_PROXY 放行国内（gitee 镜像、npm 镜像等）走直连。
NO_PROXY="${NO_PROXY:-localhost,127.0.0.1,.cn,gitee.com,.gitee.io,npmmirror.com,aliyuncs.com,taobao.org,oschina.net}"
export NO_PROXY
if [ -z "${ALL_PROXY:-}${HTTPS_PROXY:-}" ] && [ -f "$WORKSPACE/phimint/deploy/.env" ]; then
  P=$(grep '^RELEASE_PROXY=' "$WORKSPACE/phimint/deploy/.env" 2>/dev/null | tail -1 | cut -d= -f2- || true)
  if [ -n "$P" ] && curl -s -m 3 -x "$P" -o /dev/null https://crates.io 2>/dev/null; then
    export ALL_PROXY="$P"; echo "proxy: $P"
  else
    echo "proxy: 不可用或未配置——裸连"
  fi
fi
done_already() { [ -f "$STATE" ] && grep -q "\"$1\"" "$STATE" 2>/dev/null; }
mark_done()    { echo "\"$1\"" >> "$STATE"; }

crate_dir() {
  case "$1" in
    agent-types)                 echo "$WORKSPACE/agent-base" ;;          # workspace member
    llm-trait|llm-unified)       echo "$WORKSPACE/llm-providers" ;;     # 同仓两 crate
    phi-telemetry)               echo "$WORKSPACE/phi-telemetry-pruned" ;;  # 裁剪树（只 publish）
    *)                           echo "$WORKSPACE/$1" ;;
  esac
}

# 发哪个 package（workspace 成员要 -p 指名）
# llm-trait / llm-unified 是 llm-providers 仓内两个 crate：
#   llm-trait  是子目录成员 → -p llm-trait
#   llm-unified 是仓根 package → -p llm-unified（显式指名，别靠默认）
# agent-types 同理是 agent-base 仓内成员。
crate_pkg_flag() {
  case "$1" in
    agent-types) echo "-p agent-types" ;;
    llm-trait)   echo "-p llm-trait" ;;
    llm-unified) echo "-p llm-unified" ;;
    *)           echo "" ;;
  esac
}

# 待发版本号——从 manifest 读，不手抄（手抄版本号是发错包的头号原因）
crate_version() {
  local crate="$1" dir="$2" f
  case "$crate" in
    agent-types) f="$dir/crates/agent-types/Cargo.toml" ;;
    llm-trait)   f="$dir/llm-trait/Cargo.toml" ;;
    *)           f="$dir/Cargo.toml" ;;
  esac
  python3 - "$f" <<'PY'
import re, sys
s = open(sys.argv[1]).read()
m = re.search(r'^\[package\](.*?)^\[', s, re.S | re.M)
blk = m.group(1) if m else s
v = re.search(r'^version\s*=\s*"([^"]+)"', blk, re.M)
print(v.group(1) if v else "")
PY
}

# 等 registry 索引真的看得见这个版本再走下一步。
# ⚠️ 必须查稀疏索引（index.crates.io），不是 crates.io API：cargo 打包时把
# path 依赖改写成 registry 依赖并按索引重解析——上家版本没进索引，下家打包
# 报的是 "failed to select a version for the requirement ..."，看着像依赖写错，
# 其实是索引还没跟上。
# ⚠️ cargo 有本地索引缓存（~/.cargo/registry/index/*/.cache），索引可见后
# cargo 还要过一遍自己的 HTTP 缓存校验，所以可见后再多等 15s。
wait_visible() {
  local crate="$1" want="$2" path got="" i
  case ${#crate} in
    1) path="1/$crate" ;;
    2) path="2/$crate" ;;
    3) path="3/${crate:0:1}/$crate" ;;
    *) path="${crate:0:2}/${crate:2:2}/$crate" ;;
  esac
  for i in 1 2 3 4 5 6 7 8 9 10 11 12; do
    got=$(curl -s -m 25 "https://index.crates.io/$path" 2>/dev/null \
      | python3 -c "
import sys, json
vs = [json.loads(l)['vers'] for l in sys.stdin if l.strip()]
print(vs[-1] if vs else '')" 2>/dev/null || true)
    if [ "$got" = "$want" ]; then
      echo "  index visible: ${crate} ${got}（等 cargo 本地缓存刷新 15s）"
      sleep 15
      return 0
    fi
    echo "  等索引: ${crate} 目标=${want} 当前=${got:-?} ($i/12)"
    sleep 10
  done
  echo "  ✗ ${crate} ${want} 120s 内未进索引（最新 ${got:-?}）——用 --from ${crate} 续跑"
  return 1
}

# 剥 llm-providers 根 manifest 里的仓内 path（`path = "llm-trait"`）。
# 仓内 path 与仓外 path（../）性质不同：strip_manifest 只处理后者。
# 家族形态要求 committed 形态是 registry-only（见 llm-providers/Cargo.toml 注释）。
strip_in_repo_path() {
  python3 - "$1" <<'PY'
import re, sys
p = sys.argv[1]
s = open(p).read()
s2 = re.sub(r',\s*path = "llm-trait"', '', s)
if s2 != s:
    open(p, 'w').write(s2)
    print(f'  stripped in-repo path: {p}')
PY
}

# 剥本地 overlay：删 [patch.crates-io] 段 + 去掉 deps 里的仓外 path = "..."
# ⚠️ 只剥仓外路径（`../` 开头）：workspace 内部成员的 path（如 agent-base 的
# `crates/agent-types`）必须留下——剥掉后 agent-types 既不在工作区解析得到、
# 也不在 crates.io（0.9.2 本轮才发）→ 依赖解析 failed to select。
# 仓外 path 剥掉后 cargo publish 在打包时自动转成 version 依赖。
strip_manifest() {
  python3 - "$1" <<'PY'
import re, sys
p = sys.argv[1]
s = open(p).read()
s = re.sub(r'\n\[patch\.crates-io\][^\[]*', '\n', s)       # 删 patch 段
s = re.sub(r',\s*path = "\.\.[^"]*"', '', s)                 # 仓外 path → { version }
open(p, 'w').write(s)
print(f'  stripped {p}')
PY
}

publish_one() {
  local crate="$1" dir; dir="$(crate_dir "$crate")"
  local pkg; pkg="$(crate_pkg_flag "$crate")"
  local want; want="$(crate_version "$crate" "$dir")"
  # ⚠️ bash 3.2 (macOS 自带) 在 `set -u` 下展开空数组报 "unbound variable" →
  # 直接把发布链打断。条件式展开（${arr[@]+...}）是 3.2 的安全写法。
  local pkg_arg=()
  [ -n "$pkg" ] && pkg_arg=($pkg)
  local pkg_expand=()
  [ ${#pkg_arg[@]} -gt 0 ] && pkg_expand=("${pkg_arg[@]}")
  say "publish $crate $want"
  if [ -z "$want" ]; then
    echo "  ✗ 读不到 $crate 的版本号（manifest 路径不对？）——停下人工处置"; exit 1
  fi
  # ① 发 llm-unified 前先剥仓内 path（`path = "llm-trait"`）：
  #    cargo 打包成员 crate 时会把 path 依赖改写成 registry 依赖并重解析，
  #    仓内 path 若留着，打出来的 .orig 带 path、tarball 会带嵌套目录——
  #    已发布的 0.3.2 形态是 `llm-trait = { version = "0.3.0" }`（无 path）。
  [ "$crate" = llm-unified ] && strip_in_repo_path "$dir/Cargo.toml"
  # ② publish：cargo publish 拒绝脏工作区（"files in the working directory
  #    contain changes that were not yet committed"）。本仓的脏改动正是本地
  #    overlay 的剥壳态（发布链边发边剥）——--allow-dirty 兜底锁文件等残余改动。
  #    agent-types / llm-trait 是 workspace 成员，cargo publish -p 要求整个
  #    workspace 可解析——--allow-dirty 同样覆盖。
  local i
  for i in 1 2 3; do
    if ( cd "$dir" && CARGO_HTTP_TIMEOUT=600 cargo publish ${pkg_expand[@]+"${pkg_expand[@]}"} --no-verify --allow-dirty ); then
      break
    else
      echo "  retry $i/3（10s 后，翻网络态）"; sleep 10
      if [ -n "${P:-}" ]; then
        if [ -n "${ALL_PROXY:-}" ]; then unset ALL_PROXY HTTPS_PROXY; echo "  net: 裸连再试"
        else export ALL_PROXY="$P"; echo "  net: 代理 $P 再试"; fi
      fi
      if [ "$i" = 3 ]; then echo "  ✗ $crate publish 三次失败（已试过两种网络态）——停下人工处置"; exit 1; fi
    fi
  done
  # ③ 等 registry 索引可见：下家打包要按索引重解析依赖，上家没进索引就会
  #    "failed to select a version"（看着像依赖写错，其实是索引滞后）。
  wait_visible "$crate" "$want" || exit 1
  # ④ 后剥壳落库：committed 形态全剥离（家族惯例，CI 才不炸）+ 刷新 lock
  strip_manifest "$dir/Cargo.toml"
  ( cd "$dir" && cargo update -q 2>/dev/null || true
    git add Cargo.toml Cargo.lock
    case "$crate" in
      agent-types) git add crates/agent-types/Cargo.toml ;;
      llm-trait)   git add llm-trait/Cargo.toml ;;
    esac
    git commit -q -m "chore(release): the lock follows $crate published

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
Co-authored-by: Codex <codex@openai.com>
Co-authored-by: Cursor <cursoragent@cursor.com>"
    # phi-telemetry 裁剪树：只 publish 不 push（专利仓 main 仍按住）
    if [ "$crate" = phi-telemetry ]; then
      echo "  裁剪树：本地 commit 完成，按矩阵不 push（专利仓 main 仍按住）"
    else
      for rm in $(git remote); do
        git push -q "$rm" main 2>/dev/null && echo "  pushed → $rm" \
          || echo "  ⚠ $rm 推送失败——镜像待补（收尾重试）"
      done
    fi )
  # 回执核验（crates.io 可见才算数）
  sleep 5
  curl -s -A "release-check" "https://crates.io/api/v1/crates/$crate" \
    | python3 -c "import sys,json; d=json.load(sys.stdin); print('  receipt:', d['crate']['max_stable_version'])"
  mark_done "$crate"
}

# ---- 主流程 ----
started=0
[ -z "$FROM" ] && started=1
for c in "${CHAIN[@]}"; do
  [ "$c" = "$FROM" ] && started=1
  [ "$started" = 1 ] || continue
  done_already "$c" && { echo "skip ${c}（state: 已发）"; continue; }
  publish_one "$c"
done
say "全链完成 —— 回本地开发态：跑 phimint/deploy/restore-local-dev.md 清单（恢复 [patch]）"
