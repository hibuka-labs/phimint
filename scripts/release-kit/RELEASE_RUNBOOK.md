# RELEASE RUNBOOK — 发版运行手册（照此跑，勿考古）

目标：发 phimint **0.17.0** + 家族链（版本真源 `deploy/version-matrix.md`，**禁止重新推导**）。
预算：技术段 **≤45 分钟**。卡一处 >15 分钟 → 停下报告，不硬磨。

## 世界现状（2026-12-13 18:3x 交接）

- 8 仓已 push（bump + CHANGELOG + 测试全绿 587/389/45）；**未发布**任何 crate
- 5 仓 committed Cargo.toml 还带本地 overlay（CI 红的根因）——发布链会边发边剥，无需单独处理
- phimint 自己的 Cargo.toml 未提交改动（code-intel 0.3.0 / phi-tui 0.7.0 依赖下限）= **发版正主，禁 stash**
- codexec-js：本地 git 有历史 + 5 个未提交文件，**GitHub 仓未建**

## 命令流（三步，顺序不可换）

**闸 GO 后零复核直跑：核实已被闸（事前）和链内回执（事后）覆盖，中间不做人工安检、
不重查闸已查过的内容（分支/CI/dep/凭据）。有疑虑的项写进进度文件，不挡发车。**

```bash
# ① GO/NO-GO 闸（只读；NO-GO 就按 ✗ 逐条修到 GO）
bash scripts/release-kit/release-preflight.sh

# ② 前置：codexec-js 建仓（首发仓；下面四行是完整动作，勿再探索）
cd ../codexec-js && git add -A && git commit -m "codexec-js 0.1.0: QuickJS code-road backend" || true
gh repo create hibuka-labs/codexec-js --source . --public --push 2>/dev/null || git push -u origin master

# ③ 家族链发布（剥壳→publish 单发重试→stripped 落库→push→回执；state.json 断点续传）
bash scripts/release-kit/family-publish.sh

# ④ phimint 本体（自有流程：剥 path、打 tag、多渠道）
./deploy/release.sh 0.17.0
```

收尾：`deploy/restore-local-dev.md`（恢复 [patch]）→ 进度文件 `deploy/history/release-20261213-phimint.md`
（记每步起止时间——下次对 45min 预算复盘）。

代理：`deploy/.env` 配 `RELEASE_PROXY=socks5h://127.0.0.1:2222` 即走代理（脚本 3 秒探活，
不通自动裸连，代理永不阻断发布）；不配就直连。**代理只给国外站（crates.io/GitHub）**，
国内站（Gitee/npm 镜像等）由 NO_PROXY 放行走直连。
隧道（临时 ECS）：`.env` 配 `RELEASE_PROXY_SSH=账号@IP` + `RELEASE_PROXY_SSH_PASS=密码`，
`bash scripts/release-kit/proxy-tunnel.sh` 起 / `--down` 收；密码只住 `.env`（本地不入库），
不配密码则走密钥。

## 硬规矩

- 长命令开工即后台，禁裸 `sleep` 轮询（见 RELEASE_SKILL 关键原则 8）
- publish 三次失败 = 停下人工处置，不整链重跑（state.json 记着进度，`--from CRATE` 续跑）
- 发布回执以 crates.io API 可见为准；push 以 `git ls-remote` 可见为准

## 症状 → 动作

| 症状 | 动作 |
|---|---|
| 闸 ✗「committed 带 overlay」 | 该仓剥 `[patch.crates-io]` 段 + `path = "` 串，commit 后重跑闸 |
| 闸 ✗「CI=failure」 | `gh run view <id> -R hibuka-labs/<repo> --log-failed` 看真因；缓存未命中只影响时长不影响红 |
| publish 报「version already exists」 | 该 crate 已发过 → `mark_done` 进 state.json，跳过 |
| 网络超时/连接失败（代理是活的，会断会好） | **先换网络态重试一次**：配了代理就 `env -u ALL_PROXY <命令>` 裸连试，没配就在 `deploy/.env` 配 `RELEASE_PROXY` 试；两种都不通才是真网络故障，停下报告 |
| 依赖解析 failed to select | 下家先发（拓扑序）；或该仓剥壳剥掉了 workspace 内部 path——恢复 `path = "crates/…"` |
| 超预算 | 立即停下，报告已发清单 + 卡点，别恋战 |
