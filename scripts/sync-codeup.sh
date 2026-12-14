#!/usr/bin/env bash
# sync-codeup.sh — mirror the phi family's crates from GitHub to Codeup (阿里云).
#
# The family is one product (phimint) split across many crates. GitHub is the
# source of truth; Codeup is the China-side (Aliyun) mirror, alongside Gitee.
# A user behind the GFW can read the code and clone the dependency chain. This
# script creates the missing Codeup repos and re-syncs the ones that already
# exist.
#
# Usage:
#   scripts/sync-codeup.sh                       # sync every repo in the table
#   scripts/sync-codeup.sh phi-tui code-intel    # sync only these repos
#   scripts/sync-codeup.sh --dry-run             # report what would happen, push nothing
#   scripts/sync-codeup.sh --check               # verify Codeup matches GitHub, change nothing
#
# Env:
#   CODEUP_TOKEN   required to create repos. Read from deploy/.env or
#                  ~/.codeuptoken when unset.
#   CODEUP_ORG     target Codeup organization id (default: buka/tools's org)
#   CODEUP_NS_ID   target group's namespaceId (default: buka/tools)
#   CODEUP_NS_PATH group path, for the ssh URL (default: buka/tools)
#   CODEUP_SSH_HOST ssh host alias from ~/.ssh/config (default: buka)
#   GITHUB_ORG     source GitHub org (default: hibuka-labs)
#   WORKSPACE_DIR  where the sibling checkouts live (default: phimint's parent)
#
# Pushing goes over SSH (the same `buka` alias phimint already uses), so the
# token is only needed for repo creation and the default-branch fix-up.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
WORKSPACE_DIR="${WORKSPACE_DIR:-$(cd "$PROJECT_DIR/.." && pwd)}"
GITHUB_ORG="${GITHUB_ORG:-hibuka-labs}"
CODEUP_ORG="${CODEUP_ORG:-641c1ade467b1259b4792ea8}"
CODEUP_NS_ID="${CODEUP_NS_ID:-1755191}"
CODEUP_NS_PATH="${CODEUP_NS_PATH:-buka/tools}"
CODEUP_SSH_HOST="${CODEUP_SSH_HOST:-buka}"
CODEUP_API="https://openapi-rdc.aliyuncs.com/oapi/v1/codeup"

# The crates phimint depends on (its own crates — no third-party forks).
# The Codeup repo name always equals the GitHub repo name and the local
# checkout dir, except for the two legacy aliases in RENAMED.
REPOS=(
  agent-base
  agent-works
  code-intel
  codexec
  codexec-js
  llm-providers
  log-core
  phi-agent
  phi-agent-tui
  phi-canvas
  phi-cap
  phi-kernel-tools
  phi-ns
  phi-ns-browser
  phi-ns-desktop
  phi-ns-mobile
  phi-telemetry
  phi-tools
  phi-tui
  phi-wire
  phimint
)

# local checkout dir -> Codeup repo name, where they differ. These predate the
# family naming and must not be renamed (Codeup URLs are referenced elsewhere).
# A case statement, not an associative array: macOS ships bash 3.2, which has
# no `declare -A` — the whole script has to stay 3.2-compatible.
codeup_name() {
  case "$1" in
    llm-proxy) printf '%s' claude-proxy ;;
    ops-omni)  printf '%s' ops-copilot ;;
    *)         printf '%s' "$1" ;;
  esac
}

DRY_RUN=0
CHECK_ONLY=0
SELECTED=()
CHECK_FAIL=0

# ── output helpers ──────────────────────────────────────────────────────────
if [ -t 1 ]; then
  R=$'\033[31m'; G=$'\033[32m'; Y=$'\033[33m'; B=$'\033[34m'; D=$'\033[2m'; N=$'\033[0m'
else
  R=''; G=''; Y=''; B=''; D=''; N=''
fi
log()  { printf '%s\n' "$*"; }
step() { printf '%s▸%s %s\n' "$B" "$N" "$*"; }
ok()   { printf '%s✓%s %s\n' "$G" "$N" "$*"; }
warn() { printf '%s!%s %s\n' "$Y" "$N" "$*"; }
die()  { printf '%s✗%s %s\n' "$R" "$N" "$*" >&2; exit 1; }
skip() { printf '%s-%s %s\n' "$D" "$N" "$*"; }

# ── args ───────────────────────────────────────────────────────────────────
for arg in "$@"; do
  case "$arg" in
    --dry-run) DRY_RUN=1 ;;
    --check)   CHECK_ONLY=1 ;;
    -h|--help) sed -n '2,32p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) die "unknown flag: $arg" ;;
    *)  SELECTED+=("$arg") ;;
  esac
done

# ── token ───────────────────────────────────────────────────────────────────
# Needed only to CREATE a repo or set a new repo's default branch; pushing is
# SSH. deploy/.env is gitignored; ~/.codeuptoken is the operator's file.
# Extracted with python, not shell string surgery: the token file may be a bare
# token (~/.codeuptoken) or a KEY=value line (deploy/.env), and quoting that
# correctly through grep|cut|tr is where this kind of script usually breaks.
read_codeup_token() {
  python3 - "$@" <<'PY'
import os, sys
for path in sys.argv[1:]:
    if not os.path.isfile(path):
        continue
    try:
        lines = open(path, encoding="utf-8", errors="replace").read().splitlines()
    except OSError:
        continue
    for line in lines:
        line = line.strip()
        if line.startswith("CODEUP_TOKEN="):
            print(line.split("=", 1)[1].strip().strip("\"'"), end="")
            raise SystemExit
    # ~/.codeuptoken holds a bare token: no KEY= line at all, and nothing but
    # the token in the file. Anything else (deploy/.env) must not be guessed
    # at — picking its first line once handed us a GITEE_TOKEN as a Codeup one.
    if os.path.basename(path) == ".codeuptoken":
        for line in lines:
            line = line.strip()
            if line:
                print(line, end="")
                raise SystemExit
PY
}

if [ -z "${CODEUP_TOKEN:-}" ]; then
  CODEUP_TOKEN="$(read_codeup_token "$PROJECT_DIR/deploy/.env" "${HOME:-}/.codeuptoken" || true)"
fi
export CODEUP_TOKEN="${CODEUP_TOKEN:-}"

# The token is needed for TWO things only: creating a repo that does not exist,
# and setting a new repo's default branch. Day-to-day version bumps push over
# SSH (`git@buka:...`, the same key phimint uses) and need no token at all.
# So a missing token is not fatal here — it only downgrades what step 1/3 can do.
HAVE_TOKEN=0
[ -n "$CODEUP_TOKEN" ] && HAVE_TOKEN=1

codeup_api() {
  local method="$1" path="$2" body="${3:-}"
  local -a args=(-sS -m 30 -X "$method" "${CODEUP_API}${path}"
                 -H "x-yunxiao-token: ${CODEUP_TOKEN}"
                 -H "Content-Type: application/json")
  [ -n "$body" ] && args+=(-d "$body")
  curl "${args[@]}"
}

# ── repo helpers ───────────────────────────────────────────────────────────
# Dir name in the workspace, and the Codeup repo name, for one table entry.
dir_for()     { printf '%s' "$1"; }

ssh_url() { printf 'git@%s:%s/%s/%s.git' "$CODEUP_SSH_HOST" "$CODEUP_ORG" "$CODEUP_NS_PATH" "$1"; }
# A push/direct HTTP URL is not used: Codeup accepts SSH for the whole family.

# Does the repo answer over SSH? Once a repo exists, SSH is all that is needed
# to push into it — no token, exactly like phimint. An empty (freshly created)
# repo still answers, with no refs.
codeup_ssh_exists() {
  local url
  url="$(ssh_url "$1")"
  git ls-remote --heads "$url" >/dev/null 2>&1
}

# The repo's id in the Codeup organization, or empty when it does not exist.
# The listing is paginated and the group's own repos sort late, so walk every
# page — a first-page-only lookup reports existing repos as MISSING.
codeup_lookup_py='
import json, sys
ns_path, name = sys.argv[1], sys.argv[2]
try:
    repos = json.load(sys.stdin)
except Exception:
    raise SystemExit
if not isinstance(repos, list):
    raise SystemExit
for r in repos:
    if r.get("pathWithNamespace", "").endswith("/%s/%s" % (ns_path, name)):
        print(r["id"])
        raise SystemExit
print("__MORE__" if len(repos) >= 100 else "")
'

codeup_id() {
  local name="$1" page=1 payload out
  [ "$HAVE_TOKEN" = 1 ] || return 0   # no token: existence is settled over SSH below
  while [ "$page" -le 20 ]; do
    payload="$(codeup_api GET "/organizations/${CODEUP_ORG}/repositories?perPage=100&page=${page}")" || break
    out="$(printf '%s' "$payload" | python3 -c "$codeup_lookup_py" "$CODEUP_NS_PATH" "$name" 2>/dev/null)" || out=""
    case "$out" in
      __MORE__) page=$((page + 1)) ;;
      "") break ;;
      *) printf '%s' "$out"; return 0 ;;
    esac
  done
}

default_branch() {
  local dir="$1"
  local b
  b="$(git -C "$dir" symbolic-ref --quiet --short refs/remotes/origin/HEAD 2>/dev/null | sed 's|^origin/||')"
  [ -z "$b" ] && b="$(git -C "$dir" rev-parse --abbrev-ref HEAD)"
  printf '%s' "$b"
}

github_description() {
  local repo="$1"
  command -v gh >/dev/null 2>&1 || return 0
  gh api "repos/$GITHUB_ORG/$repo" --jq '.description // empty' 2>/dev/null || true
}

# ── per-repo steps ─────────────────────────────────────────────────────────
sync_repo() {
  local entry="$1"
  local dir="$WORKSPACE_DIR/$(dir_for "$entry")"
  local repo branch desc rid url
  repo="$(codeup_name "$entry")"
  url="$(ssh_url "$repo")"
  local full="$CODEUP_NS_PATH/$repo"

  if [ ! -d "$dir/.git" ]; then
    warn "$entry — no checkout at $dir, skipped"
    return 0
  fi

  branch="$(default_branch "$dir")"

  step "$full (branch: $branch)"

  # 1. does the repo exist? SSH answers this without a token; the API id is
  # only fetched when a token is available (step 3 needs it).
  local exists=0
  if codeup_ssh_exists "$repo"; then exists=1; fi
  rid=""
  [ "$HAVE_TOKEN" = 1 ] && rid="$(codeup_id "$repo")"

  if [ "$exists" = 1 ] || [ -n "$rid" ]; then
    exists=1
    if [ -n "$rid" ]; then skip "$full already exists (id=$rid)"; else skip "$full already exists"; fi
  elif [ "$CHECK_ONLY" -eq 1 ]; then
    warn "$full is MISSING on Codeup"
    CHECK_FAIL=1
  elif [ "$DRY_RUN" -eq 1 ]; then
    skip "[dry-run] would create $full"
  elif [ "$HAVE_TOKEN" = 0 ]; then
    die "$full does not exist on Codeup and CODEUP_TOKEN is unset — creating a repo needs the token (export CODEUP_TOKEN or put it in deploy/.env)."
  else
    desc="$(github_description "$repo")"
    local body resp
    body="$(python3 - "$repo" "$CODEUP_NS_ID" "$desc" <<'PY'
import json, sys
repo, ns_id, desc = sys.argv[1], sys.argv[2], sys.argv[3]
print(json.dumps({
    "name": repo,
    "path": repo,
    "description": desc or f"{repo} — part of the phi family, the crates behind phimint.",
    "visibility": "private",
    "namespaceId": int(ns_id),
}))
PY
)"
    resp="$(codeup_api POST "/organizations/${CODEUP_ORG}/repositories" "$body")"
    rid="$(printf '%s' "$resp" | python3 -c 'import sys,json;print(json.load(sys.stdin).get("id",""))' 2>/dev/null || true)"
    if [ -n "$rid" ]; then
      ok "created $full (id=$rid)"
    else
      die "could not create $full: $(printf '%s' "$resp" | head -c 300)"
    fi
  fi

  # 2. push the branch and every tag
  if [ "$CHECK_ONLY" -eq 1 ]; then
    local rbranch lhead rtags ltags
    lhead="$(git -C "$dir" rev-parse "$branch")"
    rbranch="$(git ls-remote --heads "$url" "refs/heads/$branch" 2>/dev/null | awk '{print $1}' | head -1)"
    # `^{}` lines are peeled tags (an annotated tag plus its commit); counting
    # them double-counts every annotated tag and reads as "mirror has MORE
    # tags than local". Count ref names only, skipping the peeled duplicates.
    rtags="$(git ls-remote --tags "$url" 2>/dev/null | awk '$2 ~ /refs\/tags\// && $2 !~ /\^\{\}$/' | wc -l | tr -d ' ')"
    ltags="$(git -C "$dir" tag | wc -l | tr -d ' ')"
    if [ "$rbranch" = "$lhead" ]; then
      ok "$full $branch is current"
    else
      warn "$full $branch differs (codeup ${rbranch:0:9} vs local ${lhead:0:9})"
      CHECK_FAIL=1
    fi
    if [ "$rtags" = "$ltags" ]; then
      ok "$full has all $ltags tags"
    else
      warn "$full has $rtags/$ltags tags"
      CHECK_FAIL=1
    fi
    return 0
  fi

  if [ "$DRY_RUN" -eq 1 ]; then
    skip "[dry-run] would push $branch + tags to $full"
    return 0
  fi

  # No --force: Codeup is a mirror, so a fast-forward is the only legal move.
  # A rejected push means the mirror carries commits origin does not — that is
  # a real divergence and needs a human, not an overwrite.
  if git -C "$dir" push --quiet "$url" "$branch:refs/heads/$branch"; then
    ok "pushed $branch"
  else
    die "failed to push $branch to $full (diverged, or no push access)"
  fi

  if git -C "$dir" push --quiet --tags "$url"; then
    ok "pushed tags"
  else
    warn "failed to push tags to $full — tags are not fatal for the mirror"
  fi

  # 3. make the shipped branch the default one. A freshly created Codeup repo
  # defaults to `master`, which does not exist here — the landing page and a
  # plain `git clone` would both come back empty.
  if [ -z "$rid" ]; then
    # No token: still verifiable over SSH — HEAD's symref names the default branch.
    local sym
    sym="$(git ls-remote --symref "$url" HEAD 2>/dev/null | awk '/^ref:/{print $2}' | sed 's|refs/heads/||')"
    if [ "$sym" = "$branch" ]; then
      skip "default branch already $branch"
    else
      warn "default branch is ${sym:-unset}, expected $branch — needs CODEUP_TOKEN to fix"
    fi
  elif [ -n "$rid" ]; then
    local cur
    cur="$(codeup_api GET "/organizations/${CODEUP_ORG}/repositories/${rid}" 2>/dev/null \
           | python3 -c 'import sys,json;print(json.load(sys.stdin).get("defaultBranch",""))' 2>/dev/null || true)"
    if [ "$cur" = "$branch" ]; then
      skip "default branch already $branch"
    else
      codeup_api PUT "/organizations/${CODEUP_ORG}/repositories/${rid}" \
        "{\"defaultBranch\":\"$(printf '%s' "$branch" | python3 -c 'import json,sys;print(json.dumps(sys.stdin.read()))' | tr -d '"')\"}" >/dev/null \
        && ok "default branch set to $branch" \
        || warn "could not set default branch to $branch"
    fi
  fi

  # 4. record the mirror as a remote so later pushes are one command
  if git -C "$dir" remote get-url codeup >/dev/null 2>&1; then
    git -C "$dir" remote set-url codeup "$url"
  else
    git -C "$dir" remote add codeup "$url"
  fi
}

# ── main ───────────────────────────────────────────────────────────────────
if [ "${#SELECTED[@]}" -gt 0 ]; then
  TARGETS=("${SELECTED[@]}")
else
  TARGETS=("${REPOS[@]}")
fi

log "Codeup group  : $CODEUP_NS_PATH (org $CODEUP_ORG, ns $CODEUP_NS_ID)"
log "GitHub source : $GITHUB_ORG"
log "Workspace     : $WORKSPACE_DIR"
log "Repos         : ${#TARGETS[@]}"
log ""

for entry in "${TARGETS[@]}"; do
  sync_repo "$entry"
done

log ""
if [ "$CHECK_ONLY" -eq 1 ]; then
  # Non-zero exit makes `--check` usable as a release gate, not just a report.
  if [ "$CHECK_FAIL" = 1 ]; then
    log "check finished — OUT OF SYNC (run scripts/sync-codeup.sh to fix)."
    exit 1
  fi
  log "check finished — all repos in sync."
elif [ "$DRY_RUN" -eq 1 ]; then
  log "dry run finished — nothing was created or pushed."
else
  log "sync finished."
fi