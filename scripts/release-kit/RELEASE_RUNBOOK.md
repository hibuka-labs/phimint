# RELEASE RUNBOOK — 发版运行手册（通用流程，每版照跑）

目标：发 phimint 新版本 + 家族链。**目标版本与本轮清单见 `deploy/version-matrix.md`**
（每版更新的真源，**禁止重新推导**）。
预算：技术段 **≤45 分钟**。卡一处 >15 分钟 → 停下报告，不硬磨。

## 命令流（顺序不可换）

**闸 GO 后零复核直跑：核实已被闸（事前）和链内回执（事后）覆盖，中间不做人工安检、
不重查闸已查过的内容（分支/CI/dep/凭据）。有疑虑的项写进进度文件，不挡发车。**

```bash
# ⓪ 读 version-matrix.md：本轮清单 + 各行「发布前」条款（首发仓/改名等一次性处置
#    都写在对应行里，逐条执行，勿自行探索）
# ① GO/NO-GO 闸（只读；NO-GO 就按 ✗ 逐条修到 GO）
bash scripts/release-kit/release-preflight.sh

# ② 家族链发布（剥壳→publish 单发重试→stripped 落库→push→回执；state.json 断点续传）
bash scripts/release-kit/family-publish.sh

# ③ phimint 本体（自有流程：剥 path、打 tag、多渠道）——版本号取矩阵本轮目标
./deploy/release.sh <version>

# ④ 发布后验收闸（发完≠发成）：crates.io 回执 + 全家族 CI 绿 + tag/Release 在位
bash scripts/release-kit/release-postflight.sh <version>

# ⑤ Codeup 镜像（buka/tools）——家族 21 个仓的 main + tags 推到阿里云 Codeup。
#    幂等：已存在的仓只补推差异，建仓/默认分支才需要 CODEUP_TOKEN。
#    日常升版走 SSH（git@buka:，与 phimint 同一个 key），不需要令牌。
bash scripts/sync-codeup.sh           # 推送
bash scripts/sync-codeup.sh --check   # 只读对账（发版前/后都可跑）
```

**两级完成口径**：闸的「核心发布完成」（回执/CI/tag）达标即可对外宣布发版；
「渠道收口」（镜像/安装面/winget/brew）允许异步隔日补齐——跨境长尾不拖发布判定。
要一票否决就加 `STRICT=1`。

收尾：`deploy/restore-local-dev.md`（恢复 [patch]，脚本化：`python3 -I deploy/restore-local-dev.py`）→
**镜像特例**：phimint 的 gitee/atomgit **不能直推**（中文首页 overlay 是重建的单提交，
直推 non-FF）——走 `python3 -I scripts/sync-cn.py`；codeup **可直推**，走
`bash scripts/sync-codeup.sh`（家族全量，含 tags）→
**winget 渠道**（`bash winget/tools/release.sh <version>`：manifest → 校验 → PR，已有 PR 自动跳过）→
进度文件 `deploy/history/release-<date>-phimint.md`
（世界现状/交接/每步起止时间记这里——下次复盘 45min 预算）。

## 硬规矩

- 长命令开工即后台，禁裸 `sleep` 轮询（见 RELEASE_SKILL 关键原则 8）
- **版本号以矩阵为准，中途不查线上**：crates.io 只出现在闸的批量对账（一次）和发布回执（每包一次）；
  发现矩阵与线上不一致 → 更新矩阵，不现场考古
- publish 三次失败 = 停下人工处置，不整链重跑（state.json 记进度，`--from CRATE` 续跑）
- 发布回执以 crates.io API 可见为准；push 以 `git ls-remote` 可见为准
- **发完 ≠ 发成**：postflight 三样（回执/CI/tag）全绿才收工；CI 红不要猜，`gh run view --log-failed` 看真因
- 矩阵说了算：版本号/发不发/前置条款与文档冲突时，以矩阵为准并把修正写回矩阵

## 代理（临时 ECS，可选）

`deploy/.env` 配 `RELEASE_PROXY=socks5h://127.0.0.1:2222` 即走代理（脚本 3 秒探活，
不通自动裸连，代理永不阻断发布）；不配就直连。**代理只给国外站（crates.io/GitHub）**，
国内站（Gitee/npm 镜像等）由 NO_PROXY 放行走直连。
隧道：`.env` 配 `RELEASE_PROXY_SSH=账号@IP` + `RELEASE_PROXY_SSH_PASS=密码`，
`bash scripts/release-kit/proxy-tunnel.sh` 起 / `--down` 收；密码只住 `.env`（本地不入库），
不配密码则走密钥。

## 症状 → 动作

| 症状 | 动作 |
|---|---|
| 闸 ✗「committed 带 overlay」 | note 级：发布链边发边剥，不挡发车 |
| 闸 ✗「专利按住项被推」 | **立即停下报告**——唯一不可自动处置项 |
| 闸 ✗「CI=failure」 | 剥壳落库后 CI 会重跑；先发链，红留观 |
| publish 报「version already exists」 | 该 crate 已发过 → 记进 state.json，跳过 |
| 网络超时/连接失败（代理是活的，会断会好） | **先换网络态重试一次**：配了代理就 `env -u ALL_PROXY <命令>` 裸连试，没配就起隧道再试；两种都不通才是真网络故障，停下报告 |
| winget PR 推不动（microsoft/winget-pkgs 在境外） | 起隧道后重跑 `winget/tools/release.sh`；它认已有 PR 会跳过，报「已有」即成功态 |
| 依赖解析 failed to select | 下家先发（拓扑序）；或剥壳剥掉了 workspace 内部 path——恢复 `path = "crates/…"` |
| 超预算 | 立即停下，报告已发清单 + 卡点，别恋战 |
