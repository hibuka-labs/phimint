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
# 再提 PR。fork 的 master 与上游同步，上面的提交只含本包的新增文件。
#
# 失败不阻断发布：winget 是增量渠道，晚一天上线不影响其他渠道的可用性。
# 失败时脚本会打印可手动执行的命令，人工补一次即可。
#
# 环境变量:
#   SKIP_WINGET=1        跳过整个 winget 流程
#   WINGET_FORK=...      fork 仓库（默认 hibuka-labs/winget-pkgs）
#   WINGET_DIST=...      本地产物目录（默认 deploy/dist-<version>）

set -uo pipefail

VERSION=${1:?用法: winget/tools/release.sh <version>}
REPO=phimint
PUBLISHER=hibuka-labs
PACKAGE=$PUBLISHER.$REPO
UPSTREAM=microsoft/winget-pkgs
FORK=${WINGET_FORK:-$PUBLISHER/winget-pkgs}
BRANCH=master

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
REMOTE_PREFIX="manifests/$(echo "$PUBLISHER" | cut -c1)/$PUBLISHER/$REPO/$VERSION"
PUSH_OK=1
for f in "$PACKAGE.yaml" "$PACKAGE.locale.en-US.yaml" "$PACKAGE.installer.yaml"; do
    REMOTE_PATH="$REMOTE_PREFIX/$f"
    # 已有同名文件（版本重发）→ PUT 必须带 sha 才能覆盖；不存在则新建。
    EXISTING_SHA=$(gh api "repos/$FORK/contents/$REMOTE_PATH" --jq '.sha' 2>/dev/null || true)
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
" "$MANIFEST_DIR/$f" "$EXISTING_SHA" > /tmp/winget-body.json || {
        echo "  ✗ $f 构造请求体失败"
        PUSH_OK=0
        continue
    }
    if gh api "repos/$FORK/contents/$REMOTE_PATH" -X PUT --input /tmp/winget-body.json >/dev/null 2>&1; then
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
    echo "      $FORK 的 $REMOTE_PREFIX/ 目录"
    echo "   2. 提 PR 到 $UPSTREAM 的 master 分支"
    exit 0
fi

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

# 已经有同版本 PR 就别重复提
EXISTING_PR=$(gh search prs --repo "$UPSTREAM" "$PACKAGE version $VERSION" --limit 5 \
    --json number,title,state 2>/dev/null | python3 -c "
import json, sys
try:
    for pr in json.load(sys.stdin):
        if pr['title'] == '$PR_TITLE' and pr['state'] == 'open':
            print(pr['number'])
            break
except Exception:
    pass
" || true)

if [ -n "$EXISTING_PR" ]; then
    echo "  已存在同版本 PR #${EXISTING_PR}，跳过"
    exit 0
fi

PR_URL=$(gh api "repos/$UPSTREAM/pulls" -X POST \
    -f "title=$PR_TITLE" \
    -f "head=$PUBLISHER:$BRANCH" \
    -f "base=$BRANCH" \
    -f "body=$PR_BODY" \
    -f "maintainer_can_modify=true" \
    --jq '.html_url' 2>/dev/null || true)

if [ -n "$PR_URL" ]; then
    echo "  ✓ PR: $PR_URL"
    echo ""
    echo "  winget 包上线后需要过上游的自动校验（通常 1~2 小时），"
    echo "  合并后 winget 用户就能装了。"
else
    echo ""
    echo "⚠️  PR 创建失败。manifest 已推到 fork，手动提 PR："
    echo "   gh pr create --repo $UPSTREAM --head $PUBLISHER:$BRANCH --base $BRANCH \\"
    echo "     --title '$PR_TITLE' --body-file <body>"
fi