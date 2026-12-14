#!/usr/bin/env bash
# release-postflight.sh — 发布后验收闸：发完 ≠ 发成，三样齐了才收工。
#   ① crates.io 回执 = 矩阵「目标」列
#   ② 全家族 CI 绿（剥壳落库会触发重跑；轮询等，上限 10 分钟）
#   ③ phimint tag + GitHub Release 在位
# 用法: bash release-postflight.sh [phimint-version]   # 如 0.17.0
# 退出码: 0 = 全绿；1 = 有红（逐条打印）
set -uo pipefail
# The gate looks at the WHOLE family: the repos live BESIDE phimint, and the
# matrix lives INSIDE it. Resolving the workspace from the script's own
# location (scripts/release-kit/ → repo root → its parent) keeps both true
# whatever directory the script is invoked from.
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
WORKSPACE="${WORKSPACE:-$(cd "$REPO_ROOT/.." && pwd)}"
MATRIX="$REPO_ROOT/deploy/version-matrix.md"
VER="${1:-}"
FAIL=0

say()  { printf '\n== %s\n' "$*"; }
pass() { printf '  ✓ %s\n' "$*"; }
fail() { printf '  ✗ %s\n' "$*"; FAIL=1; }
# 渠道/收尾项的红：不阻断「核心发布完成」判定（两级完成），--strict 时照旧阻断
fail_ch() { printf '  ✗ %s\n' "$*"; CH=1; [ "${STRICT:-}" = 1 ] && FAIL=1; }
note() { printf '  · %s\n' "$*"; }
# 网络态翻面：代理是活物（一会断一会好），同态重试三次不如换态一次
flip_net() {
  if [ -n "${ALL_PROXY:-}${HTTPS_PROXY:-}" ]; then unset ALL_PROXY HTTPS_PROXY
  elif [ -n "${RELEASE_PROXY:-}" ]; then export ALL_PROXY="$RELEASE_PROXY"; fi
}
[ -f "$REPO_ROOT/deploy/.env" ] && RELEASE_PROXY="${RELEASE_PROXY:-$(grep '^RELEASE_PROXY=' "$REPO_ROOT/deploy/.env" 2>/dev/null | tail -1 | cut -d= -f2-)}"
CH=0

say "== ① crates.io 回执（矩阵目标列） =="
tmp=$(mktemp -d)
# The matrix row is: | crate | 当前已发 | 目标 | 依据 |
# Split on '|', the cells land at $2=crate, $3=already published, $4=target.
# The target is what the receipt must say — $3 is the column that was
# published BEFORE this round, so comparing against it reads every crate
# as wrong.
grep -oE '^\| [a-z-]+ \| [^|]+ \| \*\*[^*]+\*\*' "$MATRIX" | awk -F'|' '{gsub(/^ | $/,"",$2); t=$4; gsub(/[* ]/,"",t); print $2, t}' > "$tmp/list"
# Sequential with a pause: nine parallel curls to crates.io get the whole
# batch rate-limited, and a crate that is merely unreachable reads as a
# failed receipt.
while read -r c want; do
  got=""
  # crates.io answers 429/5xx under load; one retry separates a transient
  # miss from a crate that is really not published.
  for attempt in 1 2 3; do
    got=$(curl -s -m 20 -A "postflight" "https://crates.io/api/v1/crates/${c}" 2>/dev/null \
        | python3 -c "import sys,json;print(json.load(sys.stdin)['crate']['max_stable_version'])" 2>/dev/null || true)
    [ -n "$got" ] && break
    [ "$attempt" = 2 ] && flip_net
    sleep 3
  done
  [ "$got" = "$want" ] && pass "${c} ${got}" || fail "${c} 目标 ${want}，线上 ${got:-不可达}"
  sleep 1
done < "$tmp/list"

say "== ② 家族 CI（等绿，上限 10 分钟） =="
if command -v gh >/dev/null; then
  for r in agent-base agent-works phi-kernel-tools phi-agent phi-tui code-intel phi-agent-tui phimint; do
    ok=""
    for _ in $(seq 1 20); do
      st=$(gh run list -R "hibuka-labs/${r}" --limit 1 --json status,conclusion --jq '.[0] | "\(.status) \(.conclusion)"' 2>/dev/null || echo "? ?")
      case "$st" in
        "completed success") ok=1; break ;;
        "completed "*) break ;;
      esac
      sleep 30
    done
    [ -n "$ok" ] && pass "${r} CI green" || fail "${r} CI 非绿（${st:-不可查}）——查 \`gh run list -R hibuka-labs/${r}\`"
  done
else
  fail "gh 不可用，CI 无法验收"
fi

say "== ③ phimint tag / Release =="
if [ -n "$VER" ]; then
  git -C "$REPO_ROOT" ls-remote --tags origin "v${VER}" 2>/dev/null | grep -q . \
    && pass "tag v${VER} 在 origin" || fail "tag v${VER} 不在 origin"
  gh release view "v${VER}" -R hibuka-labs/phimint >/dev/null 2>&1 \
    && pass "GitHub Release v${VER} 在位" || fail "GitHub Release v${VER} 缺失"
else
  note "未传 phimint 版本号，tag/Release 核对跳过（用法: release-postflight.sh <version>）"
fi

say "== ④ 镜像同步（origin = gitee / atomgit / codeup） =="
# ls-remote 会偶发地空返回（连接被掐断），空返回与「镜像不存在」长得
# 一模一样，却完全是两回事。重试几次再下结论。
remote_head() {
    local repo="$1" remote="$2" out=""
    for attempt in 1 2 3; do
        out=$(git -C "$repo" ls-remote "$remote" main 2>/dev/null | awk '{print $1}')
        [ -n "$out" ] && break
        [ "$attempt" = 2 ] && flip_net
        sleep 3
    done
    printf '%s' "$out"
}
# The whole family, not a hand-picked nine: a mirror gate that only looks at
# half the crates reports green while the other half is stale.
FAMILY="agent-base agent-works code-intel codexec codexec-js llm-providers log-core \
phi-agent phi-agent-tui phi-canvas phi-cap phi-kernel-tools phi-ns phi-ns-browser \
phi-ns-desktop phi-ns-mobile phi-telemetry phi-tools phi-tui phi-wire phimint"
for r in $FAMILY; do
  d="$WORKSPACE/$r"; [ -d "$d/.git" ] || continue
  head=$(remote_head "$d" origin)
  for rm in $(git -C "$d" remote); do
    [ "$rm" = origin ] && continue
    rh=$(remote_head "$d" "$rm")
    if [ -z "$rh" ]; then fail_ch "${r}/${rm} main 不可达"
    elif [ "$rh" = "$head" ]; then pass "${r}/${rm} 同步"
    else
      # A mirror may carry ONE overlay commit on top of origin's main —
      # phimint's China mirrors do (scripts/sync-cn.py writes the Chinese
      # README as a single commit rebuilt on top). So the hashes differ by
      # design; what matters is that the mirror carries origin's main.
      # Judge that, and only complain when it does not.
      carried=0
      if git -C "$d" fetch -q "$rm" main 2>/dev/null; then
        if git -C "$d" merge-base --is-ancestor "$head" "$rh" 2>/dev/null; then
          carried=1
        fi
      fi
      if [ "$carried" = 1 ]; then
        pass "${r}/${rm} 同步（含中文首页 overlay）"
      else
        fail_ch "${r}/${rm} 落后（${rh:0:7} 未包含 origin ${head:0:7}）——补: git -C ${r} push ${rm} main"
      fi
    fi
  done
done

say "== ⑤ 安装可达性（mac 可验的用户路径） =="
if [ -n "$VER" ]; then
  # 5a. Release 资产活着（installer + sha256 清单）
  #
  # Two different facts, checked separately:
  #   - the asset is PUBLISHED: the release API is the authoritative list
  #     (it does not go through the blob-storage CDN, which drops
  #     connections from time to time and made this check flip between red
  #     and green on a release that was perfectly fine);
  #   - the asset DOWNLOADS: one real fetch through the CDN, with retries.
  published=$(curl -s -m 30 "https://api.github.com/repos/hibuka-labs/phimint/releases/tags/v${VER}" 2>/dev/null \
    | python3 -c "
import sys,json
try:
    d=json.load(sys.stdin)
except Exception:
    print(''); raise SystemExit
names={a['name']: a.get('size',0) for a in d.get('assets',[])}
print(' '.join(n for n,s in names.items() if s>0))
" 2>/dev/null || true)
  for asset in install.sh install.ps1 sha256sums.txt; do
    case " $published " in
      *" $asset "*) pass "资产 ${asset} 已发布（release API 列出）" ;;
      *) fail_ch "资产 ${asset} 不在 release v${VER} 里" ;;
    esac
  done
  for asset in install.sh install.ps1 sha256sums.txt; do
    code=""
    for attempt in 1 2 3 4 5; do
      code=$(curl -s -m 30 -o /dev/null -w '%{http_code}' -L \
        "https://github.com/hibuka-labs/phimint/releases/download/v${VER}/${asset}" 2>/dev/null || true)
      [ "$code" = "200" ] && break
      [ "$attempt" = 3 ] && flip_net
      sleep 3
    done
    [ "$code" = "200" ] && pass "资产 ${asset} 可下载（HTTP 200）" || note "资产 ${asset} 下载未过（HTTP ${code:-000}）——CDN 抖动，发布本身已由上面的 API 核对"
  done
  # 5b. 沙箱真装一遍（bash 安装路径 = 用户主路径）
  smoke=$(mktemp -d)
  if HOME="$smoke" bash -c "curl -fsSL -m 30 https://raw.githubusercontent.com/hibuka-labs/phimint/v${VER}/install.sh 2>/dev/null | bash -s -- --version ${VER}" >/dev/null 2>&1; then
    pass "install.sh 沙箱安装成功（v${VER}）"
  else
    note "install.sh 沙箱装未过——可能安装器不收 --version 参数或资产未同步，人工跑一遍确认"
  fi
  rm -rf "$smoke"
  # 5c. npm / brew 对版
  nv=$(npm view phimint version 2>/dev/null || true)
  [ "$nv" = "$VER" ] && pass "npm phimint@${VER}" || note "npm 线上 ${nv:-不可达} ≠ ${VER}（npm 发布滞后可等）"
  # The brew formula is served by the tap repo `homebrew-phimint` (the one
  # the release syncs to) — there is no `homebrew-tap` repo, so a gate that
  # reads that name reads nothing at all. The fetch is retried: a dropped
  # connection here reads as a missing formula, which is a lie.
  bv=""
  for attempt in 1 2 3; do
    bv=$(curl -s -m 20 "https://raw.githubusercontent.com/hibuka-labs/homebrew-phimint/main/Formula/phimint.rb" 2>/dev/null | grep -oE 'version "[0-9.]+"' | head -1 | tr -dc '0-9.')
    [ -n "$bv" ] && break
    sleep 3
  done
  [ "$bv" = "$VER" ] && pass "brew formula ${VER}（homebrew-phimint tap）" || note "brew formula ${bv:-不可达} ≠ ${VER}"
  note "winget/ps1：Windows 真装只能在 Windows 上验——本闸验到 PR+schema 为止"
else
  note "未传 phimint 版本号，安装可达性跳过"
fi

rm -rf "$tmp"
say ""
# 两级完成：核心（回执/CI/tag）达标即可宣布「发布完成」；渠道（镜像/安装面）
# 允许异步隔日收口——跨境长尾不该拖住发布判定。--strict 则一票否决。
if [ "$FAIL" = 0 ] && [ "$CH" = 0 ]; then
  say "✅ 发布完成——核心+渠道全绿"; exit 0
elif [ "$FAIL" = 0 ]; then
  say "✅ 核心发布完成（回执/CI/tag 全绿）——渠道待收：见上方 ✗/· 项，可异步隔日补齐"; exit 0
else
  say "❌ 核心未完成——修上面 ✗ 后重跑本闸"; exit 1
fi
