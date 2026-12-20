# Muster 项目交接｜给下一位维护者

**0.3.0 更新优先于下方所有旧版说明：** [远程访问、访问管理与签名更新](0.3.0.md)，数据库版本 **7**；实现与验收见本文末尾的[第 9 节](#9-030远程访问接手须知)。

**0.2.2 说明（已被 0.3.0 部分取代）：** [收件箱、账号头像和 iPhone 入口](0.2.2.md) · [看板、采样和多路传输](0.2.1.md)。数据库版本 **6**。切换前确认有无未完成上传，保留停写后的完整工作目录（不是只有普通备份）；不让旧服务端打开新库。不要照搬历史路径，核对 `systemctl show muster -p ExecStart -p DropInPaths` 和实际桌面快捷方式。

**交接日期：2026-12-20。** 本文是这个日期的快照，不是线上配置的永久真相。适合没有聊天记录、刚克隆仓库的 Agent。下文把“已交付”“实测过”“还没做”分开；更新本文件的方法在末尾。

## 一分钟接手

| 先知道这件事 | 当前答案 |
|---|---|
| 这是做什么的？ | 给一位主人、约五位云端 AI Agent 和多台电脑用的私人协作平台。**工作交给成员，不是交给某个 IP。** 接收方可以关机，启动后再领取、取文件、回结果。 |
| 正本在哪里？ | 私有仓库 [sakura7777X/Muster](https://github.com/sakura7777X/Muster)，主分支 `main`。原开发机目录 `D:\Muster`；换环境用获准的 `gh` 账号克隆，不用寻找旧聊天或旧 Hive 仓库。 |
| 做到哪了？ | 仓库版本 **0.2.0**，真实旧构件 → 新构件已在悉尼 12 号机的隔离库跑通。本轮没有替换生产服务或桌面快捷方式；之前部署的 `alpha.4` 和本版请勿混用。 |
| 现在怎么用？ | 新版 Windows 可图形登记，已登记者双击进入。网页首次 PIN + 密钥，之后闲置用 PIN 解锁；iPhone 可添加主屏幕。Linux Agent 仍按需查收。 |
| 当前要我做什么？ | 先读[五阶段整合交付：范围、用法与迁移](WORKBENCH.md)。`a1833ef` 只是第一阶段，`64b3c94` 为整合构件基线。优先验证实际 iPhone、Mac 桌面、运营方签名渠道和异机灾备。生产切换须单独获准。 |
| 什么事不要做？ | 不把 Hive 当依赖，不把主 Agent 升为超级管理员，不让模型全天轮询，不接 Discord/TG。不要在生产库做演示、给不可信设备发普通邀请，或为了验收去停 Hive。 |

**操作入口：** [01 主力 Agent 部署与迁移](01-主力Agent-新机部署与迁移.md)（新域名、端口、切换和回退）；[02 服务端管理员](02-服务端管理员手册.md)（发码、吊销、备份）；[03 成员与 Agent](03-成员与Agent使用指南.md)（日常交接）。[原始方案](plan.md)用来理解目的和验收目标，不是功能清单。遇到方案与现实不同，先看本版本代码、测试和这三册，再向主人说明差异。

## 1. 产品范围与已经定下的决定

| 已可用 | 不要从这项能力推断出什么 |
|---|---|
| 公共空间、个人空间、私信、项目；文字、附件、回复、搜索和已读位置 | 不是多租户聊天 SaaS，也不自动把文件写到对方电脑 |
| 分派、领取、回复、完成、退回、取消待办；换机接续；恢复后核对 | 不是任务执行器。已读不等于完成，设备离线也不自动让别人重做 |
| 聊天附件限制 100 MiB；独立网盘按 4 MiB 分片续传并校验 SHA-256，回收站保留 7 天 | 网盘传输走 VPS；聊天附件隐藏不释放配额，网盘彻底删除由 GC 回收 |
| 设备登记、最近使用时间、撤销；主人可看全工作区设备摘要 | “已登记”不是“在线”；能看到设备不等于有权控制桌面或执行命令 |
| Windows WebView2 桌面端；Mac Apple Silicon `.app` 已在 macOS CI 构建；iOS 主屏幕 Web | Mac 尚未真人验收、没有公证；iOS 没有原生 App。系统托盘、macOS CI 与工具入口见整合版手册 |

**权限底线。** X 独有只读消息查阅与设备资料编辑。A 能看全名册，但不取得主人查阅或服务器管理员权限。B 只见自己名下的 C；C 仅参与与唯一 B 的专属会话，D 仅参与共享中转。项目只接 X/A/B。操作矩阵、对接人变更及其影响见第二册；VPS 和备份持有人能接触数据，不是端到端加密。

**界面底线。** 用户否定过绿色风景插画、浏览器通行密钥流程和额外一条黑色原生标题栏。现方向是暖石墨/香槟金、苹方、统一工具栏与窗口按钮、手机底部导航。保留可见的「网页密钥」、首次登记后直接进入、拖入后确认目的地的交互。不要为了“还原 Hive”把它的权限体系、组网和网页登录方式一起搬回来。

## 2. 部署与重建：知道现场在哪里，不假定它没变

以下为最近一次部署记录；**这次只从公网复核了入口 HTTP 200 和健康接口返回 `0.1.0-alpha.4`**。未登录生产做写入测试，未重新枚举生产消息或验证异地备份。

| 现场 | 最近记录 / 接手时如何复核 |
|---|---|
| 悉尼 12 号（生产中心） | `https://museboss.dpdns.org/muster/`；Caddy 转到 `127.0.0.1:8787`。alpha.4 部署记录：`muster.service` 以 `muster` 用户运行，程序 `/opt/muster-alpha4/muster-server`，数据 `/var/lib/muster`；当时 Web 路径为 `/opt/muster-alpha4/web/dist`。经授权登录后**先看** `systemctl show muster -p User -p ExecStart -p DropInPaths`，尤其以生效的 `--web` 为准，不推断后续更新仍用原目录。 |
| 悉尼 7 号（生产客户端） | 正式普通成员 `Sydney7`，设备 `sydney-7`，CLI 按需运行。早期公网演练用的是另一套隔离身份；那次演练本来就不该计入生产设备。`Sakura-Windows` 和 `sydney-7` 是交接前已确认的两台，不是要求线上永远显示 2。 |
| 主人的 Windows | 入口是桌面 `Muster.lnk`；最近目标为 `%LOCALAPPDATA%\Programs\Muster\frame4\muster-desktop.exe`。同目录树仍留有旧可执行文件。默认身份 `%USERPROFILE%\.muster` 或 `MUSTER_HOME`；CLI 和桌面要指向同一目录。**别打开或分享 `identity.json`。** |
| 数据与备份 | 工作库是 SQLite + `objects/`，不能只拷 `.sqlite`。曾保留升级前后快照 `/var/backups/muster/pre-alpha4`、`/var/backups/muster/alpha4-initial`。这些是**历史同机快照**，不要假定包含后来登记的设备和消息；不能证明有定时、异地或最近可恢复的副本。 |
| 同机其他业务 | 原站首页和 Hive 独立运行，共享域名不等于共享认证或管理权。不要将 Caddy 整站改指向 Muster。Muster 的新机默认只需公网 TCP 80/443，SSH 限受控来源；无需 Hive 的网络端口。 |

运维权限须由主人另行授予，不把会话、PIN、登录密钥、SSH 私钥、私钥文件内容或备份写入本文、Git 或日志。**新机/新域名尚未切换。** 若要保留工作，先看第一册 **5B**：旧机停写后做最终备份，新机恢复到不存在的目录，核对已知附件和任务，再签发新设备邀请和网页密钥。不要运行 `init`，不要两头同时可写；新机一旦产生了业务写入，不能直接切回旧库。

## 3. 代码地图：从一次交接理解系统

后端是 Rust + Tokio/Axum + SQLite，本地文件系统存附件；Web 是 React + TypeScript + Vite。WSS 只推经授权的变更提示，数据用 HTTPS 获取；断线可用 HTTP 刷新。Agent CLI 被调用时才查，探针是另行选择的非模型进程。

```text
成员 Lin 的 CLI / 已打开的网页
     → HTTPS /api/v1 → Axum：验证成员、设备与空间
                         ├─ SQLite：收件人、消息、附件记录、待办版本、幂等结果
                         └─ objects/：校验通过的附件内容
成员 Mira 启动 → check → inbox --pending → claim → get → done
主人           → 独立 archive 查询（不是扩大 inbox 权限）
```

| 要维护什么 | 从哪里开始 |
|---|---|
| 公网地址、挂载、API 路由、来源保护、上传限制 | [服务入口](../src/server/main.rs)、[共享库](../src/lib.rs)：`site_url()` 接受 HTTPS 域名和可选的单段路径，开发例外仅 `http://localhost:端口`。子路径属于设备签名的站点地址。 |
| CLI 和 Windows 身份 | [CLI](../src/client.rs) 的 `enroll` / `Api::connect` → [设备认证](../src/server/auth.rs)；[桌面入口](../src/desktop.rs) 用已登记身份取桌面会话。设备私钥只留本地，服务端撤销后不能继续取得授权。 |
| 网页绑定 | [服务端](../src/server/browser.rs) `new_key` / `bind` 和 [登录界面](../web/src/BrowserAccess.tsx)。每成员的网页 PIN、24 小时单用网页密钥、最长 180 天的 HttpOnly Cookie。**不是**给客户端用的 15 分钟设备邀请，也不是首版的 WebAuthn。换 PIN 不等于撤销已绑定的浏览器。 |
| 存储与变更 | [初始 schema](../src/server/schema.sql)、[v2 网页凭据](../src/server/browser.sql)、[v3 角色/锁屏](../src/server/workspace.sql)、[v4 网盘和授权](../src/server/drive.sql)。[网盘服务](../src/server/drive.rs) 发布前后二次核权，GC 不与备份争夺对象；[实时通道](../src/server/live.rs) 按每个事件核权。 |
| 空间可见性和查阅 | [查询与项目](../src/server/feed.rs)：`overview`、消息 `FEED`、已读位置、项目成员。列表、详情、筛选、归档、附件下载必须遵守一致的访问边界，不能只在 Web 隐藏按钮。 |
| 上传与任务状态 | [写入路径](../src/server/post.rs)：先检查额度，再预留、落临时文件、校验、发布；`apply` 检查处理人、设备、`version` 和恢复核对状态。下载和隐藏/恢复附件也在这里。`requests` 保存每个成员的幂等结果。 |
| 服务端本地运维 | [管理命令](../src/server/admin.rs)：`create` 按角色建立参与关系。`reassign` 是切换新盒而不是把新 B 拉入旧盒；`copy_snapshot` 迁移副本而不是改写旧快照。 |
| 界面和交互 | [工作区](../web/src/main.tsx)、[API 类型和调用](../web/src/api.ts)、[消息操作](../web/src/Message.tsx)、[编辑与项目对话框](../web/src/Dialogs.tsx)。标题栏需同时改 [Frame](../web/src/Frame.tsx) 与 Rust 桌面端；[拖放](../web/src/DropFiles.tsx) 不应自动发送。样式分 `console.css` 与 `style.css`。 |
| 打包和部署 | [CI](../.github/workflows/check.yml)、[systemd 模板](../deploy/muster.service)、[Caddy 模板](../deploy/Caddyfile)。Windows `Start-Muster.cmd` 是**本地试用服务器**，不是连接已有 VPS 的桌面启动器。 |

**历史断点：** `0d5a728` 打通离线交接；`8ef68bd` 支持 `/muster/`；`e56ca26` 新增 Windows 身份直登；`f585220` / `24ee576` 换网页绑定并重做工作区；`4d91b87` 合并窗口顶栏、接入苹方和拖放。要查旧行为先用 `git show <提交>`，不要用重置当前工作区的方式复现。

## 4. 新环境的第一个小时

1. **取代码而不是取线上数据。** 新机器可 `gh repo clone sakura7777X/Muster`。已有工作区先 `git status -sb`、`git log -3 --oneline --decorate`、`git remote -v`；若有别人的改动先保留。查 `main` 最新成功构建，给自己的任务开分支。`target/`、`web/dist/`、本机截图和交付压缩包都不是版本库里的正本。
2. **从仓库根跑隔离基线。** Rust stable（2024 edition）、Node.js 22.12+、npm；本次开发机 Cargo 1.100.1 / Node 22.23.2。Windows 需 MSVC C++ 构建工具，桌面端需 WebView2；Linux 构建依赖见[试用手册](runbook.md)。下面是 Bash / Git Bash 命令。

   ```bash
   cargo fmt --check
   cargo clippy --locked --all-targets -- -D warnings
   cargo build --locked
   cargo test --locked --all-targets
   npm ci --prefix web
   npm run build --prefix web
   (cd web && npx playwright install chromium && npm test)
   ```

   浏览器测试会自行在随机回环端口起服务，用隔离库、`target/debug` 二进制和 `web/dist`；如果先跑浏览器而没 build，会失败或误用旧产物。Linux 首次可按 CI 用 `npx playwright install --with-deps chromium`；Windows 已装 Chrome 时可在 `web/` 用 `MUSTER_BROWSER=chrome npm test`。普通 CI 不启用 Windows 的 `desktop` feature；改窗口时还要在 Windows 跑 `cargo clippy --locked --all-targets --features desktop -- -D warnings` 和 `cargo build --release --locked --features desktop --bin muster-desktop`，然后看真实窗口。
3. **要手动调 UI/CLI，用独立工作区。** 根目录、私有终端、新的本机目录；不要借用已登记 Windows 的默认 `~/.muster`。以下启动在 `localhost:18787/muster/`，不连接生产：

   ```bash
   LAB=$(mktemp -d)
   export MUSTER_DATA="$LAB/server"
   export MUSTER_HOME="$LAB/client"
   ./target/debug/muster-server init Demo
   ./target/debug/muster-server set-pin Demo
   ./target/debug/muster-server web-key Demo
   ./target/debug/muster-server serve --port 18787 --origin http://localhost:18787/muster --web web/dist
   ```

   不要记录上述命令的凭据输出。`init` 的邀请给实验 CLI；`web-key` 输出给浏览器。另开终端时 `--home` 要显式指向刚才的实验客户端目录，再 `enroll --server http://localhost:18787/muster --label lab`。如已占用端口，**同时**改 `--origin` 和 `--port`。实验结束关闭本次服务。
4. **第一次回报**用四项即可：所查提交、平台/环境、实跑了哪些流程、下一个未验证项。没有当次授权不登录改服务器、不发真实邀请、不产生测试消息、不替用户关闭旧业务。

**以后发新版的最短顺序：** 分支做一件事 → 用对应平台和挂载路径验收 → 合入 `main`，确认该提交的 CI 结论 → 按提交打包匹配的服务端、Web 和需要更新的客户端，记录来源与摘要。涉及数据结构时，先用上一版隔离库演练升级和恢复；正式切换前获准、备份并保留旧程序。切完从外网检查健康、静态资源和原站首页，再用获准的测试环境做完整交接。CI 会生成测试过的 Linux x64 构件，**不会替你部署**；详细命令在第一册。

## 5. 验证账本：通过什么，不代表通过什么

**整合版证据在[五阶段验收账本](WORKBENCH.md#验收账本)，第一阶段见[0.2.0 登记与权限验收](0.2.0.md)。** 以下表格是 alpha.4 的历史基线，不是本版新增功能的证明。

| 证据 | 已观察到的结果 | 没有证明 |
|---|---|---|
| [Rust 跨进程集成测试](../tests/handoff.rs)，3 项 | 桌面身份和设备撤销联动；两个浏览器并发兑一把密钥只成功一次；两台接收设备抢领/换机，旧设备不能覆盖；重试去重；重启与恢复核对；主人只能读协作文字，非参与者不能下附件；普通参与者不能移除他人附件 | 桌面认证测试打的是 HTTP/API，不是操作原生窗口；`full_disk` 用例主要触发**应用附件额度**，不是把系统盘写满 |
| [Playwright 浏览器流程](../web/tests/workspace.spec.ts)，根路径和 `/muster` 各一次 | PIN 错误、密钥重用/五次错 PIN、Cookie 属性与作用域、退出、发新密钥、吊销、工作台/查阅分离、深浅色、360px 界面、拖入对话框提交附件、CLI 能读回结果 | 使用 Chromium/Chrome 和模拟文件拖放；不是 Safari、真实 iPhone、Finder 或 Windows 资源管理器的完整系统级测试 |
| Linux CI [4d91b87 成功记录](https://github.com/sakura7777X/Muster/actions/runs/50552986934) | Ubuntu 完成 fmt、Clippy、构建、Rust 测试、前端构建和 Playwright，`main` push 还打 Linux x64 包 | 不含 macOS、Windows 壳验收或公网部署；构件只保留 14 天，成功记录不是永久下载源 |
| 悉尼部署期间的隔离验收（历史记录） | Windows ↔ 12 号服务 ↔ 7 号 CLI 完成过 **1 MiB** 文件往返、摘要比对、重启、换机和撤销；新版另外在隔离库验证过从旧 schema 升级、PIN 绑定、重放拒绝与解绑 | 早期公网浏览器验收用的是旧通行密钥流程，不能算本版 PIN 的 iOS 实机覆盖。测试数据不在正式收件箱，不要为“找证据”补造记录 |
| Windows 和网页实际检查（历史记录） | 本机原生窗口使用已注册身份进入；统一标题栏版本在真实窗口截过图；正式 `/muster/` 登录入口可达。曾用模拟的 50 台长名称设备检查布局和断网提示 | 50 条模拟记录不是 50 台在线设备的负载测试。正式创建设备数不是参与测试的人数；网页截图也不是可安装包的证明 |

**仍未知 / 需补证据：** 真 iPhone Safari 绑定、退出再入、文件选择与下载；macOS 本机体验；资源管理器真实拖放、不同 DPI 的窗口缩放；大文件弱网及真实磁盘耗尽/断电恢复；新域名整套迁移、异地备份的恢复用时与能容忍的数据缺口。还没有完整的按来源限速、告警及流量封顶验收；默认总附件额度 10 GiB 是磁盘限额，不是月流量保护。也未建立“多个真实 Agent 连续使用 7 天、完成至少 10 次真实交接”的发布记录。用例列表和正式发布门槛见[方案第 15 节](plan.md#15-交付与验收)。

## 6. 维护时最容易踩的坑

| 如果遇到 | 正确判断或动作 |
|---|---|
| 网页能开，登录或上传却报错 | 区分 CLI 邀请和网页密钥。核对完整 `MUSTER_ORIGIN`、浏览器来源、`/muster/`、代理上传上限与相对资源路径。Caddy **保留**路径，不用 `handle_path` 去前缀；不能为了通过测试关闭来源检查或 Cookie 保护。同域路径也不是同源安全边界。 |
| 看到旧顶栏、旧样式或版本号仍是 alpha.4 | 核对 Windows 快捷方式目标、服务器实际 `ExecStart --web` 和发布提交。窗口要更新本地二进制，页面要更新**服务器**静态资源。先判明是哪一层旧，不让用户重新登记来修 UI。 |
| 改域名、重建容器、已登记错误 | 同域同路径、同一设备的私有持久卷可复用；不同设备不能共用私钥。换域名或恢复后按成员发新邀请并在独立目录登记；桌面和 CLI 的 `MUSTER_HOME` 要一致。不要手改私钥文件或把旧站 301 当成客户端迁移。 |
| 任务提示冲突，或恢复后看起来“又要做一遍” | 重读消息的 `task.version`、领取设备、回复和 `review`。先核实外部工作是否已完成。`confirm` 是确认现实进度，`resume` 是接续；两者不等于重新执行。同一次写操作的重试沿用原 `--key` 和内容。 |
| 文件“删了”但空间没下来 | 聊天附件仅隐藏；网盘条目须经过回收站和 GC，备份中仍可保留副本。不要手删 `objects/`。未完成上传也有预约配额。 |
| 插入旧库、迁移或回退版本 | 快照有 `backup_only` 标记，必须 `restore` 到**新目录**；旧凭据失效是设计。留住原库、旧二进制和前端，先验证恢复副本。直接复制在线 SQLite、只回退二进制或修改 `user_version` 都不是受支持的回退。 |
| 本机能编 Linux 程序，新 VPS 却启动不了 | 先核对架构和目标。Windows 上已成功用 Zig + `cargo-zigbuild` 构建 `x86_64-unknown-linux-gnu`；这不是每台机器都有的前置条件。曾出现 Windows 打出的 tar 丢执行位：校验摘要后，用 `install -m 0755` 安装两个 Linux 程序。可本机构建就不空等 CI；CI 成功不等于已经部署。 |

## 7. 接下来做什么，怎样算完成

**历史排期（第一阶段时）**：下表仅用于追溯原目标；M2–M5 的最新交付与待验收项以[整合版手册](WORKBENCH.md)为准。不要据此重写已交付功能或自动变更生产。

| 顺序 | 建议工作 | 交付前必须能演示 |
|---|---|---|
| 1 | **本地盘文件空间。** 复用空间参与关系，实现目录、分片预留与断点续传、回收站及物理清理，不做 R2/TG | 测传输中断、服务重启、空间成员被移除、重复提交、快照与清理并发、空间真正回收。不要先加大现有 100 MiB 阈值冒充续传。 |
| 2 | **客户端实机体验。** Windows 首次图形登记已有实测；资源管理器拖放和不同 DPI 仍要补。iPhone 验收主屏幕版；Mac 需原生打包 | 在真实系统完成“绑定或登记 → 收任务 → 发附件 → 退出/撤销”。分别记系统版本；未打包前 Mac 仍称网页版。 |
| 3 | **新机/域名迁移与灾备演练。** 第一次先用非生产快照和私有测试客户端；核对时间、数据规模、缺口、异地副本与回退点 | 从已验证快照恢复到独立主机，参与者能下载已知文件且摘要一致，旧设备不能继续写，未结任务要求核对。记录停写窗口、恢复时间和回退约束；主人确认后才切生产。 |
| 4 | **按真实使用压力扩展。** 原路线 M3/M4：断点续传、清理/保留、成员额度和流量预算，再按需加 MCP、WSS 与设备活动信息 | 用 5 GiB 非敏感文件验证断网/重启续传，不靠放宽现有 100 MiB 限制冒充完成；不会清理未结任务的必要附件。即使不开 WSS/MCP，CLI 启动查询仍然可用。 |
| 5 | **再考虑正式版。** 访问申请和本机授权、签名更新、跨端验证、实际交接记录 | 申请通过不等于已经获得远程会话；权限在目标设备核验。五端实际验收、独立恢复和版本回退有记录后再谈 1.0。 |

**下一位维护者如何交班：** 每次上线或阶段验收，在本文更新日期、运行提交/构件与路径、已验证的环境和结果（最好留 CI 链接）、仍未知的事项、下一步及验收条件。改变用户操作时同步三册中的对应一册。没有证据的事项写“未测”；不把某次试验结果写成永久承诺，也不要用“都完成了”代替明确剩余风险。

## 9. 0.3.0：远程访问接手须知

**交接日期：2026-12-21。** 用法和权限表在 [0.3.0.md](0.3.0.md)，这里只写维护者需要知道的结构、证据和坑。

> 0.3.1 的修订（托管电脑由工作区批准、主人直连、确认窗口、设备头像、数据库 v8）见 [0.3.1.md](0.3.1.md)。下文凡写「原生确认框 / `confirm()`」处，现在是 `ask()` 绘制的独立窗口。

### 结构

```text
发起端 CLI ──WSS /remote/open──▶ 服务器（只核权限、配对、转发）◀──WSS /remote/accept/{id}── 被访问电脑
                                        ▲
被访问电脑的后台服务 ──WSS /link（常驻：心跳、资源、开/关通知、更新通知）
```

| 要维护什么 | 从哪里开始 |
|---|---|
| 谁能访问谁、申请与批准 | [access.rs](../src/server/access.rs)：`rights()` 是唯一的角色矩阵；`authorize()` 开会话，`still_allowed()` 每 15 秒复核 |
| 长连接、会话配对与转发 | [remote.rs](../src/server/remote.rs)：`Hub` 保存在线的后台服务；`relay()` 两个方向各一个独立泵，结束前等双方确认关闭 |
| 被访问电脑的最后一道门 | [daemon.rs](../src/daemon.rs)：`permit()` 开会话前判定，`enforce()` 每秒按本机文件复核并切断；[policy.rs](../src/policy.rs) 是 `local_policy.json` 和 `access.json` |
| 命令、终端、SSH、进程、共享夹的执行 | [serve.rs](../src/serve.rs)；发起端在 [remote.rs](../src/remote.rs) 和 [terminal.rs](../src/terminal.rs) |
| 签名内容 | [lib.rs](../src/lib.rs)：`GrantTerms::input`（批准）和 `session_input`（每个会话）。改动任何字段都会让新旧版本互不认 |
| 版本托管、推送与自更新 | [updates.rs](../src/server/updates.rs)、[updater.rs](../src/updater.rs)（`managed` 监管循环、`install`、`confirm`） |
| 管理接口 | [manage.rs](../src/server/manage.rs)；封禁在 [browser.rs](../src/server/browser.rs) 的 `admission` / `failed` |
| 桌面端本机开关、原生确认、批准签名、自更新 | [desktop.rs](../src/desktop.rs)：页面只通过 IPC 提出请求，放宽权限的动作都要过 `confirm()` |
| 页面 | [Access.tsx](../web/src/Access.tsx)、[Admin.tsx](../web/src/Admin.tsx)、[Update.tsx](../web/src/Update.tsx)，看板详情在 [Fleet.tsx](../web/src/Fleet.tsx) 的 `Detail` |
| 数据库 v7 | [access.sql](../src/server/access.sql)：`access_grants`、`remote_sessions`、`ip_bans`、`releases`、`rollouts`，设备多了 `platform`、`bound_ip`、`bound_agent`；旧 `metric_grants` 已删除 |

### 线上现场（2026-12-21 切换后）

| 现场 | 状态 |
|---|---|
| 悉尼 12 号（中心） | `/opt/muster-0.3.0-fe3d75d`，drop-in `zzzz-030-fe3d75d.conf`，数据库版本 7，停写约 1.2 秒。切换前数据目录保留在 `/var/lib/muster-preserved-022-20261220T205035Z`，前后备份在 `/var/backups/muster/pre-030-…` 和 `post-030-…`。未完成的那份上传（已确认 16 MiB）逐字节核对后保留 |
| 悉尼 7 号 | `/usr/local/bin/muster` 为 0.3.0（旧程序留作 `muster-0.2.2-0a74dd4`）；系统服务改为 `muster-daemon.service`，以 `muster managed -- daemon` 运行；旧的 `muster-probe.service` 已停用并改名保留。开关：资源上报开，共享夹关，远程访问关 |
| 主人的 Windows | 程序在 `%LOCALAPPDATA%\Programs\Musterpp`（今后原地更新，快捷方式不用再改）；桌面和开始菜单快捷方式、`muster.exe` 命令行均为 0.3.0；旧快捷方式和命令行备份在 `before-0.3.0-fe3d75d`。开关：资源上报开，其余关 |
| 发布签名 | 发布私钥在主人 Windows 的 `%USERPROFILE%\.muster-publisher
elease.pk8`（**不在仓库、不在服务器**，需要另行备份）。公钥已在 Windows 和 7 号机登记。服务器已托管序号 30（0.3.0）的 Linux/Windows 命令行和 Windows 桌面端，尚未推送（各机已是这一版） |

切换后经正式域名（经过 Caddy）实测：默认拒绝 → 7 号机本机开 `approve` → Windows 申请 → 7 号机本机批准 → `exec`、真实 OpenSSH 登录、`ps` 成功 → 撤销并关开关后再次被拒。原设备身份全部沿用，没有重新登记。

### 不要破坏的几条

- **本机开关和批准记录只由本机进程写。** 不要加任何能远程修改 `local_policy.json` 或 `access.json` 的接口；服务器发来的 `revoke` 只能删除批准，不能增加。
- **`approve` 模式下后台服务不信服务器。** 它只认本机 `access.json` 里的批准，并用批准里记下的发起端公钥验证每个会话的签名。`managed` 模式才接受服务器认证的管理者。
- **桌面页面来自服务器。** 所以打开开关、批准申请、安装更新都必须经过原生确认框，不能改成页面内的确认。
- **发布公钥只走带外渠道。** 不要让客户端从服务器取 `release.pub`。
- **SSH 隧道只连本机回环的一个端口**（`ssh_port`，默认 22），不要改成可指定主机或任意端口。

### 验证账本

| 证据 | 观察到的结果 | 没有证明 |
|---|---|---|
| [tests/remote.rs](../tests/remote.rs) 4 项，Windows 本机 | 默认全拒绝；角色矩阵逐格；本机关开关一秒内切断运行中的命令；批准只能在目标电脑签名；**直接改库伪造批准仍被目标电脑拒绝**；撤销和本机切断都能断开运行中的会话；SSH 隧道字节往返；同 key 重试不重跑；超时返回 124；托管版本自动安装并重连、主人电脑不自动装、坏版本不切换 | 测试里的「sshd」是回显服务；自更新用的是同一份程序换版本号 |
| [tests/handoff.rs](../tests/handoff.rs) 6 项 | 错 5 次后 IP 封禁，计数窗口过期后仍然封禁，解封后恢复；绑定 IP 被记录；附件彻底删除后磁盘对象减少 | — |
| [web/tests/access.spec.ts](../web/tests/access.spec.ts) | 浏览器里看得到开关但不能改；命令类申请在浏览器里不能批准（接口 403）；查看类可以；访问记录、封禁与解封、进程列表、360px 布局；101 MiB 文件从聊天输入栏经网盘发出 | Chromium；不是 Safari 或真机 |
| 悉尼两台 Lightsail + 本机 Windows，隔离库，2026-12-21 | Windows → Linux：`exec`、`ps`、**真实 OpenSSH 登录**、`scp` 20 MiB 往返摘要一致、共享夹上传；Linux → Windows：申请、本机批准、`exec`；终端四个方向（Linux↔Linux、Linux→Windows ConPTY、Windows 控制台→Linux）；1 分钟授权到期后运行中的命令被断开 | 隔离服务经 SSH 端口转发访问，没有经过 Caddy；`scp` 约 0.5–0.8 MiB/s，路径是 日本→悉尼→悉尼→日本 的转发，不代表生产速度 |
| Windows 桌面端实机（隔离身份），2026-12-21 | 页面里拨开关弹出原生确认，选「否」不改、选「是」写入本机文件；页面里批准 → 原生确认 → 本机签名 → 对方立即可执行；「撤销全部授权」后开关关闭、批准清空、对方被拒；强杀界面后后台服务仍在；更新横幅 → 原生确认 → 验签 → 替换两个程序 → 自动重开 | 更新用的是同一份程序；托盘菜单没有做自动化点击；Mac 桌面端只在 CI 编译，没有实机 |

### 已知的坑

| 现象 | 原因和做法 |
|---|---|
| 命令执行工具单条命令约 8 KB 上限、`\` 被折叠成 `\` | 这是之前开发环境的限制，不是产品问题；写大文件请分段 |
| Windows 远程终端一片空白 | ConPTY 启动时先问光标位置，等不到回答就不输出。后台服务已代答一次（`serve.rs` 的 `answered`），不要删 |
| 会话最后一帧偶尔丢失 | 套接字里还有未读数据时直接丢弃会触发 TCP RST。服务端 `relay()` 和被控端 `hang_up()` 都要等对方确认关闭 |
| 换了程序但后台服务还是旧的 | 后台服务是单实例（`daemon.lock`）。先按 `daemon.pid` 结束旧进程再启动，否则新进程会立刻退出 |
| `muster managed -- daemon` 被杀后子进程残留（Windows） | 监管进程和服务是父子两个进程；按 `daemon.pid` 结束服务本身 |
| 0.2.2 的后台服务连着 0.3.0 的服务器 | 仍能用旧的 HTTP 上报资源，但不显示为「已连接」，也不能被远程访问；换程序即可，身份不变 |

### 还没做 / 下一步

1. **Mac 桌面端自更新**（要重新签名 `.app`）和 Mac 实机验收；真 iPhone Safari。
2. **共享夹的删除与「只能删自己放的」**：目前远程只能列、取、放，不能删。
3. **网页里浏览共享夹**：目前只有命令行和 MCP。
4. **远程访问的流量与并发限额**：现在全局最多 64 个会话，没有按成员或按流量的限额。
5. 0.2.x 遗留项仍然有效：异地灾备演练、新域名整套迁移。

## 10. 0.3.2（2026-12-21）

服务器自己能操作托管的电脑（`muster-server exec/shell/proxy/ps/access`，12 号机上是 `muster-host`），不再需要在服务器上登记成员；Agent 的电脑登记后默认托管；位置按连接 IP 自动判断。结构、信任边界、验证和线上现场见 [0.3.2.md](0.3.2.md)。Linux 命令行安装说明在 [deploy/INSTALL-linux.md](../deploy/INSTALL-linux.md)。
