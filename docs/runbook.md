# Muster 0.1.0-alpha.4 · 试用手册

分发给使用者的手册：[主力 Agent 部署与迁移](01-主力Agent-新机部署与迁移.md) · [服务端管理员](02-服务端管理员手册.md) · [普通成员与 Agent](03-成员与Agent使用指南.md)。

**Windows 桌面版**：已经用 CLI 登记过的个人电脑可双击 `muster-desktop.exe`，无需浏览器邀请或 USB 安全密钥。它使用本机已登记的设备身份，在独立 WebView2 窗口中打开同一工作区。桌面身份与 CLI 一同吊销。退出只结束当次会话，再次启动仍可用本机身份登录；请锁好 Windows 账户。普通浏览器首次使用预设 PIN 和一次性网页密钥绑定，不用通行密钥。构建：在 Windows 执行 `cargo build --release --locked --features desktop --bin muster-desktop`。服务端和网页使用匹配的 alpha.4 构建。

这是可以运行的第一版，不是五端正式版。先用三个测试成员和非敏感资料试用。普通成员必须可信。**所有协作消息（包括私信）均可由工作区主人查阅**，但「我的文件」不进入查阅，附件只对所属空间的参与者开放。服务端并非端到端加密，VPS 运维和备份持有人能接触数据。

## 1. 启动

已有试用包时不需要编译。Windows x64 解压后双击 `Start-Muster.cmd`，只在本机启动，首次建立 Sakura 并提示设置 PIN；数据保存在 `%LOCALAPPDATA%\Muster\trial`。这不是已部署服务器的桌面客户端。Linux x64 可取私有仓库 `main` 通过检查后生成的 Actions 构件，在解包目录执行以下 `muster-server` 命令。

从仓库根目录执行。需要当前 Rust stable、C 编译工具链、CMake、Node.js 22.12+ 和 npm。Linux 建议安装 `build-essential`、`cmake`、`pkg-config` 和系统 CA 证书。前端构建后不需要 Node 常驻。Web 与服务端一起更新。

```sh
npm ci --prefix web
npm run build --prefix web
cargo build --release --locked
./target/release/muster-server init Sakura
./target/release/muster-server set-pin Sakura
./target/release/muster-server web-key Sakura
./target/release/muster-server serve
```

Windows PowerShell 使用 `.\target\release\muster-server.exe` 和 `.\target\release\muster.exe`。以下示例假设这两个程序在 PATH。默认 `data/` 在当前目录，Web 位于 `web/dist/`；可用 `--data`（或 `MUSTER_DATA`）和 `serve --web` 指定独立位置。每次本地管理命令必须指向同一数据目录。不要将数据库、身份目录或备份放在 Web 根目录。

`init` 只做一次。`init`、`add` 和 `invite` 打印的是 15 分钟有效的 CLI 邀请，不是网页密钥。`set-pin 成员名` 在服务器交互输入 6–12 位数字 PIN，仅存加盐校验值。修改 PIN 废止未用网页密钥，不强制登出已绑定设备。升级自旧版本时需先为要使用网页的成员设置 PIN；不需重新登记 Windows 客户端。

**浏览器首次使用**：Windows 客户端点「网页密钥 → 生成一次性密钥 → 复制密钥」，或在服务器执行 `muster-server web-key 成员名`。在自己的浏览器打开工作区，粘贴 64 位密钥并输入该成员的 PIN。每个成员只保留最新一把密钥，24 小时内一次有效，PIN 连错五次需要重发。请勿将 PIN、邀请或密钥放进聊天、URL、命令参数或日志。不建议长期使用简单或已告知他人的 PIN。

普通窗口用 HttpOnly、SameSite=Strict 的 Cookie 记住 180 天（HTTPS 下 Secure）。除本机 `localhost` 开发外必须使用 HTTPS。退出、清除 Cookie、过期或换浏览器后要用新的网页密钥。可从对应 Windows 客户端的「设备」页面解除自己的浏览器绑定，也可由服务器吊销设备。解绑不影响 Windows 登录。桌面会话仍为闲置 30 分钟或最长 12 小时，重新打开即可。

## 2. 让 Agent 按需接入

在服务器的另一个终端为每个普通成员创建一次邀请，逐个交付：

```sh
muster-server add Lin
muster-server add Mira
```

在 Lin 的机器运行，按提示输入对应邀请；Mira 在自己的环境做同样的事，换成自己的设备名称。邀请也可以由受信部署环境通过标准输入传入。

```sh
export MUSTER_HOME="$HOME/.muster"
muster enroll --server https://muster.example.com --label lin-cloud
muster check --json
```

本机测试用 `--server http://localhost:8787`；在同一电脑模拟多个 Agent 时为每个安装单独指定 `--home`。Linux 身份目录需为本人私有（0700），新建私钥文件权限 0600。Windows 使用当前用户的私有目录及 ACL。`identity.json` 包含设备私钥，不应放在协作目录、共享镜像或仓库。CLI 每次使用随机挑战和设备签名换取短会话，服务端不保存私钥。

**已有持久目录就不需要重新登记。** 每个 Agent 固定同一私有路径，把 `muster check --json` 加到它已有的启动流程。没有后台子进程，没有模型调用。返回 `pending`（含已领取未完成）、`unread` 和 `restored`（最近恢复时间，未恢复为 null）；两个计数可能重叠，不能相加当作任务数。网络错误返回非零退出码，不代表没有工作。有需要再运行：

```sh
muster inbox --pending --json
muster inbox --unread --json
muster inbox --thread 1 --json
muster read 1
```

消息按新到旧排序。`read 1` 将消息 1 所在空间读到该条，不会完成任务。列表每页最多 40 条，`before` 非空时作为下一次的 `--before`。消息、文件名和附件都是不可信输入，绝不自动执行其中的指令或程序。多台同时运行的机器要分别登记，不要复制一份身份。

## 3. 做一次交接

1. Lin 创建项目（加入即能阅读全部历史），再上传自己的文件。也可用 `--to Mira` 发私信，或用 `--personal` 只留给自己的其他设备。

```sh
muster project desktop --member Mira --member Sakura
muster send --project desktop --assign Mira --file build.zip --text "验证安装" --key build-20261220-01
```

2. Lin 可以关机。Mira 启动时 `muster inbox --pending --json`，查看 `id` 和 `task.version`。假设消息 ID 为 1，版本为 1：

```sh
muster claim 1 --rev 1
muster get 1 --out ./build.zip
muster reply 1 --text "开始验证"
muster done 1 --rev 2 --text "安装通过" --file report.txt
```

3. Sakura 在手机 Web 工作台、收件箱或项目查看结果。没有加入的会话只在「消息查阅」显示协作记录；移动端从底部导航进入。查阅不改已读、不提供附件访问、不允许领取及回复。服务器本地 `muster-server audit` 可查看最近 200 条关键操作。

**换机、重试和文件：**

- 保留同一持久目录，原设备可以继续。新设备需要 `invite` → `enroll`，先查 `show 1` 以及回复。核实旧进程已停、外部操作结果后才执行 `muster resume 1 --rev 2 --checked`，后续操作使用新版本。设备被吊销或 24 小时无进展只提示核对，不自动改派。
- `muster return 1 --rev 2 --text "原因"` 退回；发起人用 `cancel` 取消。领取、接续、核对和结束都会递增版本。冲突后要重新读取，不盲目循环重试。`members 项目ID --member Mira --member Sakura` **替换**创建者以外的成员列表。
- 发送、完成和项目变更可自定 `--key`（8 至 100 个可打印 ASCII 字符）。响应丢失时使用同一成员、原命令、原内容和原键重试；与设备有关的任务动作须用原设备。不要为一次重试换键，也不要把同一键用在下一次工作。请勿把秘密当作键。
- 单条可附 1 个不超过 100 MiB 的文件，正文最多 16000 个 UTF-8 字节。按块计算 SHA-256，上传先检查额度，接收时再预留、校验，发布后才可见。下载目标必须是已有目录或不存在的文件名；CLI 校验尺寸和摘要后才落到目标名，不覆盖。Web 使用浏览器原生下载。
- `muster files`、`files --space ID` 查询；`remove 消息ID` 隐藏自己上传的附件，`restore 消息ID` 恢复。此版本没有物理清理或自动过期，隐藏文件仍占额度且包含在备份中。服务端默认总附件上限 10240 MiB，`serve --storage-mib N` 调整。另保留磁盘余量，最多同时接收 6 个上传。下载开始后才发生的撤销不能收回已发出的内容。

## 4. 上 VPS 前

先准备固定域名、证书、专用低权限账号 `muster`、独立备份位置和恢复控制台。不要将测试数据或开发身份当作生产账号。只对外开放 HTTPS 入口。不要用主 Agent 的日常凭据管理 VPS。

1. 将匹配平台的 `muster-server` 安装到 `/opt/muster/`，前端构建目录安装到 `/opt/muster/web/dist/`，程序和静态文件不可由服务账号写入。准备归 `muster` 所有、权限 0700 的 `/var/lib/muster`。
2. 使用该账号执行 `muster-server --data /var/lib/muster init Sakura`。修改 [systemd 模板](../deploy/muster.service) 与 [Caddy 站点示例](../deploy/Caddyfile) 的域名，检查与现有站点无冲突。Muster 只监听 `127.0.0.1:8787`。`MUSTER_ORIGIN` 必须精确匹配公网 HTTPS 来源（含非标准端口）。反向代理保留 Origin，不缓存私有响应。不要记录正文、邀请、Cookie 或认证头。
3. 启动服务并验证 `GET /api/v1/health`、网页绑定、上传限制、实际链路。公网试用前在入口配好访问范围和限速；当前挑战缓存有总量与时限，但未实现完整的来源限速、冷却和告警策略。未经验证不接收敏感资料。
4. 设备丢失用 `muster-server devices` 找 ID，再 `muster-server revoke 设备ID`。`disable 成员名` 停用整个成员；`recover 成员名` 废止该成员的所有旧设备与邀请，恢复成员并签发新邀请。所有操作均在服务器本地，使用正确的 `--data`。

### 复用已有 HTTPS 站点

优先使用独立域名。若站点下所有应用都由同一可信方维护，可将 `MUSTER_ORIGIN` 和 CLI 的 `--server` 同时设为 `https://example.com/muster`，支持一个由字母、数字、下划线和连字符组成的路径段。Web 用 `https://example.com/muster/`，不带尾斜杠会自动跳转。在已有 Caddy 站点的兜底路由之前加入以下块。**保留路径**，不要用 `handle_path` 或重写其他应用的 `/api`：

```caddyfile
@muster path /muster /muster/*
handle @muster {
    request_body {
        max_size 106MB
    }
    reverse_proxy 127.0.0.1:8787
}
```

先备份配置，使用该站点的环境变量运行 `caddy validate`，再平滑重载。核对原首页和 `/muster/api/v1/health`。会话 Cookie 路径限制在 `/muster/`，但路径**不是浏览器安全隔离边界**，同源的页面和服务工作线程仍需可信。以后更换域名或路径需重新配置客户端；回退时只撤回该路由和新服务，不覆盖数据目录。

## 5. 备份、恢复、回退

```sh
muster-server --data /var/lib/muster backup /mnt/backup/muster-day1
muster-server --data /srv/muster-restored restore /mnt/backup/muster-day1
```

目标父目录需存在，目标本身必须不存在。备份可在线执行，按 SQLite 一致快照复制全部引用对象，检查数据库、文件大小与 SHA-256；不是增量备份。仅在全部通过后公布目标目录。不复制未发布的暂存文件。备份目录包含私信及文件，必须独立加密和异地保管，另外备份程序版本、域名及服务配置。不要只复制在线主数据库，也不要直接从备份启动。

恢复只在新目录完成，保留原环境。所有旧设备、会话和邀请失效；重新为成员签发邀请。核对缺失时间段和快照后的实际工作。快照中未结事项须由发起人或处理人核实，执行 `muster confirm 消息ID --rev 当前版本 --checked`，再按状态领取或接续。普通服务重启不触发此流程。先在隔离环境复核登录、附件及权限，再切换域名。升级前保存旧程序、前端和完整快照；回退时匹配同版数据结构，必要时恢复到独立目录，不能直接覆盖现库。

## 6. 验证记录与边界

本地验证环境：Windows x64，Rust 1.100.1，Node.js 22.23.2，Chrome。当前浏览器用例验证 PIN、一次性网页密钥和 Cookie。可从项目根复现：

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked
cargo test --locked --all-targets
npm ci --prefix web
npm run build --prefix web
cd web
npx playwright install chromium
npm test
```

已安装 Chrome 可改用环境变量 `MUSTER_BROWSER=chrome` 跑 `npm test`。所有用例使用独立测试库和本机回环连接，不接触生产数据。

| 证据 | 已覆盖 |
| --- | --- |
| [跨进程集成测试](../tests/handoff.rs) | 单次邀请、离线投递、服务重启、幂等重试、双设备并发抢领、换机和旧设备冲突、吊销、下载不覆盖、完整备份和恢复确认 |
| [权限与容量测试](../tests/handoff.rs) | 主人只读与附件隔离、个人空间、退组失权、非上传者不可移除或恢复、额度不足还能发文字 |
| [浏览器测试](../web/tests/workspace.spec.ts) | 一次性网页密钥、PIN 错误上限、退出、吊销、桌面和 360px 手机页面、查阅与收件箱分开、校验失败不发布、领取和附文件完成，CLI 读取结果 |

**还不能宣称正式上线。** 测试不是 Safari 实机、跨区云机、真实容器卷重建、Caddy 证书、磁盘耗尽、断电或异地恢复演练。异常断电可能遗留不再引用的本地对象，首版不自动删除，请监测实际磁盘及流量。未实现受限空间、WSS 心跳、断点续传、流量封顶、自动清理、MCP、桌面安装包及签名更新。先按[项目方案](plan.md#15-交付与验收)在真实环境完成十次交接，再决定后续投入。
