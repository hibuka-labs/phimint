# Claw-SWE-Bench LSP 环境清单（E-e）

> E 域配套交付（`notes/competitor-improve/E-lsp.md` §2 E-e）。8 语言 LSP 服务器
> 安装表 + 版本 pin。**验收口径**：装齐后在 `code-intel` 仓跑
> `cargo test --test lsp_live_fixtures`，8 门全绿（含 5 新门）即环境合格——
> 测试对缺失服务器是显式 SKIP，跳过 ≠ 绿，逐门看输出。

## 1. 安装表（版本 pin = 2026-12-02 实测可用组合）

| 语言 | 服务器 | 版本 pin | 安装 | 工具链 |
|---|---|---|---|---|
| Rust | rust-analyzer | 1.100.0 | `rustup component add rust-analyzer` | cargo（rustup 工具链） |
| C++ | clangd | 21.x（Xcode CLT 自带即可） | `xcode-select --install` | clang |
| JS/TS | typescript-language-server | 5.3.0 | `npm i -g typescript-language-server` | **typescript@5.x（5.9.3）**，见坑 1 |
| Python | pylsp | 1.15.0 | `brew install python-lsp-server` | python3 |
| Java | jdtls | 1.63.0 | `brew install jdtls` | OpenJDK 27（wrapper 自带；勿用老 `$JAVA_HOME`，见坑 4） |
| Go | gopls | 0.24.0 | `brew install gopls` | go 1.24+ |
| Ruby | ruby-lsp | 0.26.11 | `brew install ruby-lsp` | 自带 ruby（勿用系统 2.6） |
| PHP | intelephense | 1.18.5 | `npm i -g intelephense` | 无需 php 二进制 |

npm 走国内镜像：`npm i -g --registry=https://registry.npmmirror.com …`；
brew 未命中 bottle 时 `brew install` 会慢，属预期。若 aliyun bottle 镜像 404
（实测缺 jdtls 依赖的 openjdk-27 瓶子），用 `HOMEBREW_BOTTLE_DOMAIN= brew
install jdtls` 清空镜像变量强走 ghcr。

## 2. 实测坑（每个都咬过，别踩第二遍）

1. **typescript 必须 5.x 且装在 workspace**。typescript@7 是新原生布局
   （无 `lib/tsserver.js`），TSLS 直接判「无有效 TypeScript 安装」拒握手；
   且 TSLS 只在**工作区 `node_modules/`** 里找 typescript（找不到就用它同级的
   全局副本），真实 TS 工程天然满足。fixture 用全局 symlink 供给。
2. **TSLS 按客户端 capability 发诊断**：握手不声明
   `textDocument.publishDiagnostics` 就永远静默不发。code-intel 已如实声明
   （`build_initialize_request`），有钉子测试。
3. **ruby-lsp 是纯 pull 诊断**（LSP 3.17 `textDocument/diagnostic`），从不
   `publishDiagnostics`（唯一 push 是 close 清空）。code-intel 补了 pull 通道，
   但**只对 ruby-lsp 启用**（`LspSpec::pull_diagnostics`）——给 push 型服务器发
   pull 不是无害的：jdtls 的 pull 响应会用不完整结果（只剩警告）冲掉 push 的
   语法错缓存，实测踩过。另：ruby-lsp **首跑**会给自己的 composed bundle 跑
   `bundle install`（要访问 rubygems）——评测镜像预热一次，否则握手 60s 超时。
   rubocop 不在 Gemfile 里则只有语法级诊断（语法错内置，Prism 报告）。
4. **jdtls 无项目导入 = loose-file 模式，只报语法错**（它自己亮牌：
   "non-project file, only syntax errors are reported"；fixture 钉的就是单行
   语法错）。类型错、跨文件解析、补全都依赖**项目导入**——后置不做
   （E-lsp.md §3.2 拍板），Java 题的语义检查请走 `mvn -q compile`。
   另：jdtls 的 launcher 优先用 `$JAVA_HOME` 选 JVM，**指向老 JDK 会让它的
   OSGi 栈当场崩**（实测 openjdk@21 崩、openjdk 27 好）——要么 unset
   （brew wrapper 自动选自家 openjdk），要么按本表指向新 JVM。fixture 对
   这种配置是显式 SKIP 并给处方。
5. **gopls 需要 go.mod**（fixture 自带）；pylsp 零配置可用（语法/未定义名）；
   intelephense 免费档诊断可用（语法错最稳）。
6. **jdtls 的持久工作区按 spawn cwd 的 basename 哈希**
   （`~/.cache/jdtls/jdtls-sha1(basename)`，jdtls.py 实测）：多轮/多工作区共用
   一个 cwd 会让 Eclipse 工作区串味——上一轮删掉的文件还在发「non-project」
   诊断、新文件反而没有。code-intel 已改为**在 workspace root 下启动服务器**
   （cwd=workspace root）规避；同一工作区跨会话的缓存残留是 jdtls 自身语义。

## 3. 验收脚本

```bash
cd code-intel
env -u JAVA_HOME cargo test --test lsp_live_fixtures -- --nocapture --test-threads=1
# 期望：8 个 ok、0 个 SKIP。SKIP 行会打印缺哪个服务器或哪条环境要求。
# （env -u JAVA_HOME 只为 jdtls：机器全局 JAVA_HOME 指老 JDK 时它起不来，
#   见坑 4；fixture 对该配置会显式 SKIP 并给处方。）
```

逐门语义：每个 fixture 先同步好文件、再改坏一行（同序号行）重新同步，
断言诊断落在坏行且汇总带 `file:line`——即「诊断自动进循环」的最小实景。
