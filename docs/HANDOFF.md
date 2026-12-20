# Muster 项目交接｜给下一位维护者

**交接日期：2026-12-20。** 本文是这个日期的快照，不是线上配置的永久真相。适合没有聊天记录、刚克隆仓库的 Agent。下文把“已交付”“实测过”“还没做”分开；更新本文件的方法在末尾。

## 一分钟接手

| 先知道这件事 | 当前答案 |
|---|---|
| 这是做什么的？ | 给一位主人、约五位云端 AI Agent 和多台电脑用的私人协作平台。**工作交给成员，不是交给某个 IP。** 接收方可以关机，启动后再领取、取文件、回结果。 |
| 正本在哪里？ | 私有仓库 [sakura7777X/Muster](https://github.com/sakura7777X/Muster)，主分支 `main`。原开发机目录 `D:\Muster`；换环境用获准的 `gh` 账号克隆，不用寻找旧聊天或旧 Hive 仓库。 |
| 做到哪了？ | `0.1.0-alpha.4`，已部署并可用，**不是 1.0**。本次盘点前代码基线 `4d91b87`，三册操作手册基线 `9093315`。不能只按 `alpha.4` 辨认前端构建。 |
| 现在怎么用？ | Windows 双击 Muster；手机和 Mac 用网页；Linux/Windows Agent 用 CLI。网页首次用成员预设 PIN + 一次性密钥；未登记的新桌面电脑目前先用 CLI 登记。 |
| 当前要我做什么？ | 主人本轮说“先这样”，**没有待执行的生产变更**。接手先跑隔离测试。若收到新 IP/域名，走迁移手册；若主人恢复功能开发，优先考虑下述 C 受限成员。 |
| 什么事不要做？ | 不把 Hive 当依赖，不把主 Agent 升为超级管理员，不让模型全天轮询，不接 Discord/TG。不要在生产库做演示、给不可信设备发普通邀请，或为了验收去停 Hive。 |

**操作入口：** [01 主力 Agent 部署与迁移](01-主力Agent-新机部署与迁移.md)（新域名、端口、切换和回退）；[02 服务端管理员](02-服务端管理员手册.md)（发码、吊销、备份）；[03 成员与 Agent](03-成员与Agent使用指南.md)（日常交接）。[原始方案](plan.md)用来理解目的和验收目标，不是功能清单。遇到方案与现实不同，先看本版本代码、测试和这三册，再向主人说明差异。

## 1. 产品范围与已经定下的决定

| 已可用 | 不要从这项能力推断出什么 |
|---|---|
| 公共空间、个人空间、私信、项目；文字、附件、回复、搜索和已读位置 | 不是多租户聊天 SaaS，也不自动把文件写到对方电脑 |
| 分派、领取、回复、完成、退回、取消待办；换机接续；恢复后核对 | 不是任务执行器。已读不等于完成，设备离线也不自动让别人重做 |
| 服务端保存文件，CLI 上传/下载校验摘要，桌面和网页可拖入单个附件，确认后才发 | 单附件最多 **100 MiB**，没有断点续传；移除是隐藏，可恢复，不释放空间 |
| 设备登记、最近使用时间、撤销；主人可看全工作区设备摘要 | “已登记”不是“在线”；能看到设备不等于有权控制桌面或执行命令 |
| Windows 独立窗口 + 本机身份直登；同一套响应式 Web 支持深浅色 | Windows 是 Rust + Tao/Wry + WebView2，不是 Chrome 快捷方式，也不是方案里设想的 Tauri。没有 macOS 安装包或原生 iOS App |

**权限底线。** 目前只有唯一主人和普通成员。主 Agent 在应用里就是普通成员；VPS 本地运维是另一种信任关系，不是客户端角色。主人有独立只读「消息查阅」：可看协作文字（含他人的私信和项目），不能借此下载附件、看别人的个人空间、替人领取或改已读。普通项目创建者管理自己的项目；加入后能读全部项目历史，移出后不能继续拉取。**未实现 C 隔离**，不能用“不给它加入项目”假装已隔离。VPS 和备份持有人能接触数据，不是端到端加密。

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

后端是 Rust + Tokio/Axum + SQLite，本地文件系统存附件；Web 是 React + TypeScript + Vite，编译后由同一个服务提供。当前是 HTTPS 请求，不依赖 WSS：可见的普通工作页约每 15 秒刷新，查阅页不做定时刷新；Agent CLI 则只在被调用时查一次。两者都不是后台唤醒模型。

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
| 存储与变更 | [初始 schema](../src/server/schema.sql)、[v2 增量](../src/server/browser.sql)、[数据库层](../src/server/db.rs)。`open` 迁移到 `user_version=2`；SQLite WAL，`Db::run` 用短事务；不要在数据库事务内等待网络/流式上传。新增 schema 要同时考虑旧库迁移、恢复及回退。 |
| 空间可见性和查阅 | [查询与项目](../src/server/feed.rs)：`overview`、消息 `FEED`、已读位置、项目成员。列表、详情、筛选、归档、附件下载必须遵守一致的访问边界，不能只在 Web 隐藏按钮。 |
| 上传与任务状态 | [写入路径](../src/server/post.rs)：先检查额度，再预留、落临时文件、校验、发布；`apply` 检查处理人、设备、`version` 和恢复核对状态。下载和隐藏/恢复附件也在这里。`requests` 保存每个成员的幂等结果。 |
| 服务端本地运维 | [管理命令](../src/server/admin.rs)：`create` 目前会创建个人空间、加入公共空间并创建与同伴的私信；`copy_snapshot` 备份/恢复时处理凭据和待办。这是设计 C 和升级时首先要看的地方。 |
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

**本次交接复跑（2026-12-20）：** Windows 本机，隔离数据库；`cargo test --locked --test handoff` 通过 3/3，Chrome 的 Playwright 通过 2/2（`/` 和 `/muster/`）。线上只读检查与本地测试是两类证据，不把线上能打开等同于整套验收。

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
| 附件“删了”但空间没下来 | 应用只隐藏附件，备份仍包括它；没有自动清理器或续传。不要手删 `objects/`。先分清配额、宿主磁盘余量与代理大小限制，保存现场再决定扩容。 |
| 插入旧库、迁移或回退版本 | 快照有 `backup_only` 标记，必须 `restore` 到**新目录**；旧凭据失效是设计。留住原库、旧二进制和前端，先验证恢复副本。直接复制在线 SQLite、只回退二进制或修改 `user_version` 都不是受支持的回退。 |
| 本机能编 Linux 程序，新 VPS 却启动不了 | 先核对架构和目标。Windows 上已成功用 Zig + `cargo-zigbuild` 构建 `x86_64-unknown-linux-gnu`；这不是每台机器都有的前置条件。曾出现 Windows 打出的 tar 丢执行位：校验摘要后，用 `install -m 0755` 安装两个 Linux 程序。可本机构建就不空等 CI；CI 成功不等于已经部署。 |

## 7. 接下来做什么，怎样算完成

**这是建议队列，不是正在施工，也不是做生产操作的授权。** 主人给了新机或要求迁移时，先保障现有数据；没给地址，不捏造环境。若是一般功能开发，第一项最有价值：

| 顺序 | 建议工作 | 交付前必须能演示 |
|---|---|---|
| 1 | **受限成员 C：服务端隔离，不另做“C 版”安装包。** 先定受限成员、唯一对接人和专属空间的数据关系；检查 `admin::create`、名册/设备、收件箱/搜索、项目、任务、附件和恢复逻辑 | 在隔离库并存主人、两名普通成员、C。C 只见必要对接信息和专属会话；不能进公共/其他项目、读其他历史或下载其他附件；停用/变更对接人和恢复时不扩大访问范围。发布前有服务端允许/拒绝测试，不靠 UI 隐藏。 |
| 2 | **把已有客户端打磨到能交给新人。** Windows 首次登记现在仍需 CLI；优先做可理解的首次引导、真实拖放与 DPI 验收。iPhone 先做 Safari/主屏幕体验；Mac 复用 UI，做 `.app`、设备身份存储及打包 | 全新设备无需摸索命令即可按目标流程进入；在真实系统完成“绑定或登记 → 收任务 → 发附件 → 退出/撤销”。分别记系统版本和实测结果；未打包前仍称网页版。 |
| 3 | **新机/域名迁移与灾备演练。** 第一次先用非生产快照和私有测试客户端；核对时间、数据规模、缺口、异地副本与回退点 | 从已验证快照恢复到独立主机，参与者能下载已知文件且摘要一致，旧设备不能继续写，未结任务要求核对。记录停写窗口、恢复时间和回退约束；主人确认后才切生产。 |
| 4 | **按真实使用压力扩展。** 原路线 M3/M4：断点续传、清理/保留、成员额度和流量预算，再按需加 MCP、WSS 与设备活动信息 | 用 5 GiB 非敏感文件验证断网/重启续传，不靠放宽现有 100 MiB 限制冒充完成；不会清理未结任务的必要附件。即使不开 WSS/MCP，CLI 启动查询仍然可用。 |
| 5 | **再考虑正式版。** 访问申请和本机授权、签名更新、跨端验证、实际交接记录 | 申请通过不等于已经获得远程会话；权限在目标设备核验。五端实际验收、独立恢复和版本回退有记录后再谈 1.0。 |

**下一位维护者如何交班：** 每次上线或阶段验收，在本文更新日期、运行提交/构件与路径、已验证的环境和结果（最好留 CI 链接）、仍未知的事项、下一步及验收条件。改变用户操作时同步三册中的对应一册。没有证据的事项写“未测”；不把某次试验结果写成永久承诺，也不要用“都完成了”代替明确剩余风险。
