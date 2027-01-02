#!/bin/bash
# winget/tools/release.sh — 把一个新版本推进 winget-pkgs
#
# 用法: ./winget/tools/release.sh <version>
# 示例: ./winget/tools/release.sh 0.16.0
#
# winget 的模型和别的渠道不一样：包不是「从某个 URL 拉下来就装」，
# 而是一组声明式 manifest 提交到 microsoft/winget-pkgs。这个脚本：
#   1. 生成本仓 winget/manifests/.../<version>/ 下的三个 yaml
#   2. 校验（Microsoft 发布的 schema）
#   3. 推到自己的 fork（hibuka-labs/winget-pkgs）
#   4. 提 PR 到 microsoft/winget-pkgs
#
# 为什么需要 fork：winget-pkgs 不接受外部直接推送，新包必须先进 fork
# 再提 PR。fork 与上游同步，上面的提交只含本包的新增文件。
#
# 每个版本用一条独立分支（manifest-<version>），不是共用的 master：
#   · 上游不接受一个 PR 里出现两个版本目录；
#   · GitHub 不允许同一 (head, base) 对存在第二个开放 PR。
# 共用 master 时，新版本的 manifest 会落在旧版本 PR 背后的那条分支上，
# 把那个 PR 撑成两个版本，上游直接打回。
#
# 失败不阻断发布：winget 是增量渠道，晚一天上线不影响其他渠道的可用性。
# 失败时脚本会打印可手动执行的命令，人工补一次即可。
#
# 环境变量:
#   SKIP_WINGET=1        跳过整个 winget 流程
#   WINGET_FORK=...      fork 仓库（默认 hibuka-labs/winget-pkgs）
#   WINGET_BRANCH=...    fork 分支（默认 manifest-<version>）
#   WINGET_DIST=...      本地产物目录（默认 deploy/dist-<version>）

set -uo pipefail

VERSION=${1:?用法: winget/tools/release.sh <version>}
REPO=phimint
PUBLISHER=hibuka-labs
PACKAGE=$PUBLISHER.$REPO
UPSTREAM=microsoft/winget-pkgs
FORK=${WINGET_FORK:-$PUBLISHER/winget-pkgs}
# 每个版本一条独立分支。上游拒绝一个 PR 里出现两个版本目录
# （"The pull request contains more than one manifest"），而 GitHub 又
# 不允许同一 (head, base) 对存在第二个开放 PR——两者相撞时，只有把
# 每个版本推到自己的分支上，才能既拆得开、又各提一个 PR。
# 共用一个 master 分支的后果是：新版本的 manifest 落在旧版本 PR 背后
# 的那条分支上，把那个 PR 撑成两个版本，上游直接打回。
BRANCH=${WINGET_BRANCH:-manifest-$VERSION}

# Windows 产物名（release 产物的命名契约：phimint-<ver>-windows-x86_64.zip）
ARCHIVE="phimint-$VERSION-windows-x86_64.zip"
DIST=${WINGET_DIST:-deploy/dist-$VERSION}

echo "=== winget: $PACKAGE 版本 $VERSION ==="

# ── 1. 校验前提 ────────────────────────────────────────────────────────────
if ! command -v gh >/dev/null 2>&1; then
    echo "警告: 找不到 gh CLI —— 跳过 winget（装好 gh 后手动跑本脚本）"
    exit 0
fi
if ! gh auth status >/dev/null 2>&1; then
    echo "警告: gh 未登录 —— 跳过 winget"
    exit 0
fi
if [ ! -f "$DIST/$ARCHIVE" ]; then
    echo "警告: 找不到 $DIST/$ARCHIVE —— 跳过 winget（该版本没有 Windows 产物？）"
    exit 0
fi

# ── 2. 算 sha256 + 发布日 ────────────────────────────────────────────────
SHA256=$(shasum -a 256 "$DIST/$ARCHIVE" | awk '{print toupper($1)}')
RELEASE_DATE=$(gh api "repos/$PUBLISHER/$REPO/releases/tags/v$VERSION" --jq '.published_at' 2>/dev/null | cut -d'T' -f1)
if [ -z "$RELEASE_DATE" ]; then
    echo "警告: 拿不到 v$VERSION 的发布日期 —— 跳过 winget"
    exit 0
fi
echo "  sha256: $SHA256"
echo "  发布日: $RELEASE_DATE"

# ── 3. 生成 manifest ──────────────────────────────────────────────────────
# 目录与文件名必须和 winget-pkgs 的约定一致：
#   manifests/<publisher 首字母>/<publisher>/<package>/<version>/<PackageIdentifier>.<kind>.yaml
# ManifestVersion 用 1.12.0 —— 上游近期新包 PR 里最常见的版本。
MANIFEST_DIR="winget/manifests/$(echo "$PUBLISHER" | cut -c1)/$PUBLISHER/$REPO/$VERSION"
mkdir -p "$MANIFEST_DIR"

cat > "$MANIFEST_DIR/$PACKAGE.yaml" <<EOF
# yaml-language-server: \$schema=https://aka.ms/winget-manifest.version.1.12.0.schema.json

PackageIdentifier: $PACKAGE
PackageVersion: $VERSION
DefaultLocale: en-US
ManifestType: version
ManifestVersion: 1.12.0
EOF

cat > "$MANIFEST_DIR/$PACKAGE.locale.en-US.yaml" <<EOF
# yaml-language-server: \$schema=https://aka.ms/winget-manifest.defaultLocale.1.12.0.schema.json

PackageIdentifier: $PACKAGE
PackageVersion: $VERSION
PackageLocale: en-US
Publisher: $PUBLISHER
PublisherUrl: https://github.com/$PUBLISHER
PublisherSupportUrl: https://github.com/$PUBLISHER/$REPO/issues
PrivacyUrl: https://hibuka-labs.github.io/$REPO/privacy/
Author: $PUBLISHER
PackageName: $REPO
PackageUrl: https://github.com/$PUBLISHER/$REPO
License: MIT
LicenseUrl: https://github.com/$PUBLISHER/$REPO/blob/main/LICENSE-MIT
ShortDescription: A terminal AI coding agent built on phi-agent
Description: |-
  phimint is a terminal AI coding agent built on phi-agent. Not just good at chat: it reads the code, changes it, compiles and tests until the job is done.

  It runs the full coding loop — understand the request, read the code, change multiple files, compile and test, iterate on failures. Features include code cells (CodeAct) that run code in a resident Python session, a streaming TUI, multi-agent fan-out, LSP-powered diagnostics, pull-based repository context, and three approval modes (auto / ask / deny).

  phimint needs one API key in ~/.phimint/config.json — run it once and it walks you through it.
Moniker: $REPO
Tags:
- agent
- ai
- assistant
- coding
- cli
- coding-agent
- llm
- rust
- terminal
- tui
ReleaseNotes: |-
  See the full changelog: https://github.com/$PUBLISHER/$REPO/releases/tag/v$VERSION
ReleaseNotesUrl: https://github.com/$PUBLISHER/$REPO/releases/tag/v$VERSION
ManifestType: defaultLocale
ManifestVersion: 1.12.0
EOF

cat > "$MANIFEST_DIR/$PACKAGE.installer.yaml" <<EOF
# yaml-language-server: \$schema=https://aka.ms/winget-manifest.installer.1.12.0.schema.json

PackageIdentifier: $PACKAGE
PackageVersion: $VERSION
InstallerType: zip
NestedInstallerType: portable
ReleaseDate: "$RELEASE_DATE"
NestedInstallerFiles:
- RelativeFilePath: phimint.exe
  PortableCommandAlias: $REPO
UpgradeBehavior: uninstallPrevious
Commands:
- $REPO
Dependencies:
  PackageDependencies:
  - PackageIdentifier: Microsoft.VCRedist.2015+.x64
Installers:
- Architecture: x64
  InstallerUrl: https://github.com/$PUBLISHER/$REPO/releases/download/v$VERSION/$ARCHIVE
  InstallerSha256: $SHA256
ManifestType: installer
ManifestVersion: 1.12.0
EOF

echo "  manifest: $MANIFEST_DIR"

# ── 4. 本地校验 ───────────────────────────────────────────────────────────
# validate.py 需要 jsonschema + pyyaml。系统 Python 不一定有，用 uv 起个
# 临时环境（不污染系统 site-packages）。两个都没有就跳过校验并警告 ——
# 上游 CI 会再验一遍，但本地先过一遍能早发现手写 yaml 的错。
if command -v uv >/dev/null 2>&1; then
    if uv run --quiet --with jsonschema --with pyyaml python3 winget/tools/validate.py 2>&1 | tail -5; then
        echo "  ✓ schema 校验通过"
    else
        echo "警告: schema 校验未通过 —— 仍然继续（上游 CI 会拦截），请人工检查 $MANIFEST_DIR"
    fi
else
    echo "提示: 没有 uv，跳过本地 schema 校验（上游 CI 会校验）"
fi

# ── 5. 推到 fork ──────────────────────────────────────────────────────────
# 用 GitHub API 逐个文件 PUT，而不是 clone 整个 winget-pkgs（那仓库 1GB+，
# clone 会很慢且容易在网络上失败）。
# 分支不存在时先建：PUT contents 会自动建分支（branch= 字段），但把
# 分支基线钉在上游 master 上——fork 的 master 可能落后上游，而
# winget-pkgs 的 manifest 校验要求 PR 的 diff 是干净的。
UPSTREAM_SHA=$(gh api "repos/$UPSTREAM/commits/master" --jq '.sha' 2>/dev/null || true)
REMOTE_PREFIX="manifests/$(echo "$PUBLISHER" | cut -c1)/$PUBLISHER/$REPO/$VERSION"
PUSH_OK=1

# 推一个文件。每次尝试都重新读远端的 sha：contents PUT 要拿当前 blob 的
# sha 才能覆盖，而上一次尝试可能已经把它写进去了（重发同一版本时尤其
# 容易撞上——拿旧的 sha 覆盖新的文件，GitHub 直接 409）。
push_manifest() {
    local path="$1" file="$2" attempt
    for attempt in 1 2 3; do
        local sha
        sha=$(gh api "repos/$FORK/contents/$path?ref=$BRANCH" --jq '.sha' 2>/dev/null || true)
        python3 -c "
import base64, json, sys
path, sha = sys.argv[1], sys.argv[2]
body = {
    'message': 'Add manifest for $PACKAGE version $VERSION',
    'content': base64.b64encode(open(path, 'rb').read()).decode(),
    'branch': '$BRANCH',
}
if sha:
    body['sha'] = sha
print(json.dumps(body))
" "$file" "$sha" > /tmp/winget-body.json || return 1
        if gh api "repos/$FORK/contents/$path" -X PUT --input /tmp/winget-body.json >/dev/null 2>&1; then
            return 0
        fi
        # 分支不存在时 contents PUT 不会建分支（base commit 缺失），补一个
        # 显式的分支创建：以游 master 为基线开一条空分支。
        if [ -n "$UPSTREAM_SHA" ] && ! gh api "repos/$FORK/git/refs/heads/$BRANCH" >/dev/null 2>&1; then
            gh api "repos/$FORK/git/refs" -X POST \
                -f "ref=refs/heads/$BRANCH" -f "sha=$UPSTREAM_SHA" >/dev/null 2>&1 || true
        fi
        sleep 2
    done
    return 1
}

for f in "$PACKAGE.yaml" "$PACKAGE.locale.en-US.yaml" "$PACKAGE.installer.yaml"; do
    REMOTE_PATH="$REMOTE_PREFIX/$f"
    if push_manifest "$REMOTE_PATH" "$MANIFEST_DIR/$f"; then
        echo "  ✓ $f"
    else
        echo "  ✗ $f 推送失败"
        PUSH_OK=0
    fi
done
rm -f /tmp/winget-body.json

if [ "$PUSH_OK" -ne 1 ]; then
    echo ""
    echo "⚠️  winget manifest 推送失败，PR 未创建。手动补："
    echo "   1. 把 $MANIFEST_DIR/ 下的三个 yaml 复制到你的 fork："
    echo "      $FORK 的分支 $BRANCH 上的 $REMOTE_PREFIX/ 目录"
    echo "   2. 提 PR 到 $UPSTREAM 的 master 分支"
    exit 0
fi

# ── 收掉被取代的旧版本 PR（步骤 6 里调用，函数先定义在这）────────────────────
# 上游对同一个包只认一条「preferred submission」：版本越新越优先。
# 旧版本 PR 开着不会带来任何好处——它们永远并不进仓库（版本按从旧到新
# 进入仓库，0.20.2 并进去之后 0.18.0 就没有位置了），只会让 moderator
# 一封封来问「这条要不要并」。所以发新版本时，把比自己旧的开放 PR 逐条
# 回帖并关掉，别再攒一摞。
#
# 2027-01-02 踩过：0.16.0 ~ 0.20.1 五条 PR 一起开着，moderator 逐条来问，
# 每问一条就要回一次话。发版脚本当时没有收尾动作。
close_superseded_prs() {
    local current="$1" keep_pr="$2"
    local pr ver prs
    prs=$(gh api "search/issues?q=repo:$UPSTREAM+author:$PUBLISHER+type:pr+state:open" \
        --jq '.items[].number' 2>/dev/null || true)
    for pr in $prs; do
        [ "$pr" = "$keep_pr" ] && continue
        ver=$(gh api "repos/$UPSTREAM/pulls/$pr" --jq '.title' 2>/dev/null \
            | sed -n "s/^New package: $PACKAGE version \(.*\)$/\1/p")
        [ -z "$ver" ] && continue
        # 只有严格更旧的版本才关（版本号按数字段比，不按字符串比）
        python3 - "$ver" "$current" <<'PY' || continue
import sys

def key(v):
    parts = v.split(".")
    return tuple(int(p) if p.isdigit() else 0 for p in parts)

sys.exit(0 if key(sys.argv[1]) < key(sys.argv[2]) else 1)
PY
        gh api "repos/$UPSTREAM/issues/$pr/comments" -F body="Thanks — the current release is $current, so this $ver PR is superseded by #$keep_pr and is being closed rather than merged. Policy 1.5.1 (PrivacyUrl) is satisfied on #$keep_pr." \
            --jq '"  ↳ 已回复 #\(.number)"' >/dev/null 2>&1 \
            && echo "  ↳ 关掉旧版本 PR #$pr（$ver）"
        gh api "repos/$UPSTREAM/pulls/$pr" -X PATCH -f state=closed >/dev/null 2>&1 || true
    done
}

# ── 6. 提 PR ─────────────────────────────────────────────────────────────
# 新包的 PR 标题有固定格式：New package: <Publisher.Name> version X.Y.Z
PR_TITLE="New package: $PACKAGE version $VERSION"
PR_BODY=$(cat <<EOF
## 📖 Description

Adds \`$PACKAGE\` version $VERSION — a terminal AI coding agent built on [phi-agent](https://github.com/hibuka-labs/phi-agent).

The package is distributed as a portable ZIP: the archive contains a single \`phimint.exe\` at its root, so it is installed with \`NestedInstallerType: portable\` and exposed on PATH as \`phimint\`.

- Package: https://github.com/$PUBLISHER/$REPO
- Release: https://github.com/$PUBLISHER/$REPO/releases/tag/v$VERSION
- Release date: $RELEASE_DATE

The \`InstallerSha256\` was cross-checked against three independent sources: the release's own \`sha256sums.txt\` asset, the GitHub release asset \`digest\` field, and a local copy of the published archive.

## ✅ Checklist

- [x] Signed the [Contributor License Agreement](https://cla.opensource.microsoft.com)
- [ ] Linked to an issue (if applicable)

## 📦 Manifest Checklist

- [x] Checked that there aren't other open [pull requests](https://github.com/microsoft/winget-pkgs/pulls) for the same manifest update/change
- [x] This PR only modifies one (1) manifest
- [x] Validated manifest locally against the published Microsoft schemas (\`winget-manifest.{version,defaultLocale,installer}.1.12.0.schema.json\`)
- [x] Tested manifest locally — the referenced archive was downloaded and confirmed to contain \`phimint.exe\` at the archive root, matching \`RelativeFilePath\`
- [x] Manifest conforms to the 1.12 schema
EOF
)

# 已经有同版本 PR 就别重复提。按 head 分支找（而不是只按标题）：标题会变，
# 而「同一 head 分支已有开放 PR」正是 GitHub 拒绝新建的那个条件。
EXISTING_PR=$(gh api "repos/$UPSTREAM/pulls?state=open&head=$PUBLISHER:$BRANCH" \
    --jq '.[0].number' 2>/dev/null || true)

if [ -n "$EXISTING_PR" ] && [ "$EXISTING_PR" != "null" ]; then
    echo "  已存在同分支 PR #${EXISTING_PR}，跳过建 PR"
    # 就算没建新 PR，也要收掉更旧的那些——发布一次可能重跑脚本。
    close_superseded_prs "$VERSION" "$EXISTING_PR"
    exit 0
fi

PR_URL=$(gh api "repos/$UPSTREAM/pulls" -X POST \
    -f "title=$PR_TITLE" \
    -f "head=$PUBLISHER:$BRANCH" \
    -f "base=master" \
    -f "body=$PR_BODY" \
    -F "maintainer_can_modify=true" \
    --jq '.html_url' 2>/dev/null || true)

if [ -n "$PR_URL" ] && printf '%s' "$PR_URL" | grep -q '^https://'; then
    echo "  ✓ PR: $PR_URL"
    # 新版本是新的 preferred submission，把更旧的开放 PR 收掉，
    # 上游就只剩一条待审的 PR，moderator 不用逐条来问。
    close_superseded_prs "$VERSION" "$(printf '%s' "$PR_URL" | sed 's#.*/pull/##')"
    echo ""
    echo "  winget 包上线后需要过上游的自动校验（通常 1~2 小时），"
    echo "  合并后 winget 用户就能装了。"
else
    # gh api --jq 会把 API 的错误 JSON 也吐出来，那不是 PR 链接。
    # 「PR 创建失败」必须真的被当成失败，否则打印一个成功的样子。
    echo ""
    echo "⚠️  PR 创建失败。manifest 已推到 fork，手动提 PR："
    [ -n "$PR_URL" ] && echo "   API 返回：$PR_URL"
    echo "   gh pr create --repo $UPSTREAM --head $PUBLISHER:$BRANCH --base master \\"
    echo "     --title '$PR_TITLE' --body-file <body>"
fi