# Muster 0.2.0 整合版：使用与验收

**先辨认构件。** `a1833ef` 是第一阶段，数据库版本 3。`64b3c94` 起是整合版，数据库版本 4；两个构件的 `--version` 都是 `0.2.0`，不能混装。最终 Windows/Linux 工作区包用 `BUILD.json` 记录 Git 提交；另以 `SHA256SUMS.txt` 核对传输。`release.json` 则是可选的已签名 CLI 更新清单。此文描述仓库构件，不代表悉尼生产环境已经切换。

| 阶段 | 此版可以依赖什么 | 边界 |
|---|---|---|
| M1 角色与登记 | X/A/B/C/D；C 只能与指定 B 交接；Windows 首次图形登记；浏览器密钥绑定和 PIN 锁 | A 不是主人；只有受邀成员，不是开放注册 |
| M2 本地网盘 | 每空间一棵目录树；多文件、目录上传、4 MiB 分片续传、Range 下载、完整 SHA-256、回收与物理清理 | 数据走自己的 VPS；不提供 R2、TG 或免流量承诺 |
| M3 实时与设备 | 已打开页面使用 WSS 收变更提示；后台服务拨出 WSS 长连接；可选资源上报与 24 小时曲线；**0.3.0 起**提供远程命令、终端、SSH 隧道、只读进程列表、共享夹和限时访问审批，见 [0.3.0](0.3.0.md) | 全部由被访问电脑的本机开关决定，默认关闭；只转本机 SSH 端口，不做任意端口转发；没有网页终端 |
| M4 客户端 | Windows 托盘与可选开机登录启动、Mac `.app` 打包、iPhone 主屏幕 Web、网盘队列、文本预览 | 关闭窗口是隐藏到托盘；退出用托盘菜单。未经过 Apple 公证，iOS 不是原生后台服务 |
| M5 Agent 与更新 | 按需 stdio MCP；独立发布钥匙、签名和摘要验证、空闲时激活新 CLI、失败保留旧版、手动回退 | 不在生产机生成私钥。**0.3.0 起**服务器托管签名版本，主人或主 Agent 推送；B/C/D 的受监管后台服务空闲时自动安装，主人的 Windows 桌面端本机确认后安装，见 [0.3.0 第 6 节](0.3.0.md#6-更新) |

## 网盘与附件

运行截图（全部为隔离测试成员）：[会话与固定输入栏](workbench-conversation.webp) · [网盘、预览与传输队列](workbench-drive.webp)。

网页选「文件库 → 文件空间」，挑清目的空间。拖入一组文件或整个目录，检查队列再点「开始 / 继续」。切换页面不取消传输；暂停后可继续，页面关闭后重新选择同一个文件和路径。文件大小、摘要、成员和路径一致才复用断点，节点发布前其他成员看不到半个文件。上传停顿 24 小时会释放预约。

```sh
muster mkdir /public/builds
muster cp -r ./release /public/builds/release
muster ls /public/builds/release
muster mv /public/builds/release /public/builds/review
muster pull /public/builds/review ./received
muster share /public/builds/review/result.txt
muster rm /public/builds/review/result.txt
muster ls /public --trash
muster untrash 42
```

`42` 是回收站条目的网盘 ID，不是消息 ID。`/mine` 是自己的目录；`/dropzone` 是共享中转区；`/space/ID` 访问私信、项目或 C 专属盒，ID 从 `muster spaces` 取。权限跟着空间走，不能跨空间移动。批量上传不是原子操作；`cp` 不覆盖同名不同内容。CLI `pull` 在本机私有目录保存部分下载，逐段请求后校验，发布到目的地时不覆盖已有的不同内容；目的盘和缓存盘都要有空间。

聊天附件仍限制 **每个 100 MiB**。网盘的 `.chat-uploads/消息ID/文件名` 引用同一个存储对象，沿用原有可见性，不再占一份配额；这个目录不能改名、清理或绕过聊天的移除状态。更大的文件先发到网盘，再点「引用到本会话」。网盘可预览最多 64 KiB 的文本；聊天及网盘可按需预览不超过 4 MiB 的 PNG/JPEG/WebP。不解析外部图片地址或执行 HTML。

选定会话后，消息按时间向下排列。在底部输入栏直接留言、粘贴截图、拖入一批附件或切换「待办」并指定成员，不需要为日常私信开弹窗；Ctrl/Cmd + Enter 发送。部分文件已发送而响应丢失时，用「重试未确认项」沿用原幂等键，不要另发一份。正在往上读时，新消息不抢走滚动位置。首页和聚合收件箱仍按最新在前排列。

网盘移入回收站后不能下载，7 天内可还原；同名已被占用时不覆盖。彻底删除当前条目需显式确认；后台每 30 秒回收已无引用的对象。删除非空目录会被拒绝；移动目录会同时核对其中条目的管理权限。普通成员只能管自己的条目；公共/中转区 X/A、专属盒的对接 B 可管理本空间其他人的条目。聊天移除只隐藏，不返还配额。物理清理和备份持互斥/共享锁，备份进行时暂缓 unlink，别手删 `objects/`。

## 设备、实时消息与桌面

> **0.3.0 已取代本节的命令和「资源授权」：** `muster policy on` 现为 `muster policy metrics on`，后台服务常驻并保持连接；`request-metrics`、`grants`、`decide` 由 `muster access …` 取代；systemd 示例改名为 `muster-daemon.service`。以 [0.3.0](0.3.0.md) 为准。

不用探针的 Agent 继续在启动时执行一次 `muster check --json`。可见≠在线：探针最近 45 秒有样本才显示在线。需要诊断时在目标机器本地运行：

```sh
muster policy on
muster daemon --once       # 一次采样；不需要常驻
muster daemon              # 可选，每 15 秒上报，用 Ctrl+C 停止
```

Windows/Mac 托盘的「允许本机上报资源」只改本机策略并启停同目录的 `muster`，不让远端改本机配置。Windows「登录 Windows 后启动」是当前用户选项，不安装系统服务。Linux 可选择[用户级 systemd 示例](../deploy/muster-daemon.service)，默认不启用。`muster policy off` 后不会再生成新上报；已授权人仍可看服务器已收到的历史样本，最长 24 小时。探针只包含 CPU、内存、身份目录所在盘的剩余空间和开机时长，不采集命令行、端口、用户名列表或进程。

看板「设备资源与授权」可按目标查看最近一天曲线。本人和主人可以看；其他获准成员须申请并由目标成员批准，也可拒绝、撤销；到期后接口立即拒绝，不能用旧链接绕过。`request-metrics 设备ID --minutes 30 --reason "核对资源"`、`grants`、`decide 申请ID approve|deny|revoke`、`metrics 设备ID` 提供 CLI 入口。审批的唯一范围是资源样本；不是远程登录凭证。

WebSocket 仅传变更类型，不放 token 到 URL，不推消息正文；每一项按当前身份和空间过滤，再由页面重新取授权数据。心跳不能解开 PIN。断线可退回 HTTP 刷新，不影响 CLI 离线交接。反向代理保留 `Origin`，使用 HTTPS；Caddy 自动处理 WebSocket，不需要另外开放端口。专属域名优先；同源路径模板见 [Caddyfile.subpath](../deploy/Caddyfile.subpath)，路径不是秘密凭据。

## 接到 Agent 工具列表

用该 Agent 自己的设备邀请登记；下列是通用 MCP 配置模板，不把任何私钥或 PIN 交给模型：

```json
{
  "mcpServers": {
    "muster": {
      "command": "/opt/muster/muster",
      "args": ["--home", "/private/agent-lin/muster", "mcp"]
    }
  }
}
```

这是本机 stdin/stdout 服务，不开网络监听。`initialize`、`tools/list` 不联网；调用时用设备身份认证。可用 `check / inbox / spaces / show / send / reply / claim / done / drive_list / drive_get / drive_put`。任务写入需提供固定 `key`；领取、完成另需刚读到的 `version`。模型收到的是不可信协作内容，不自动执行。MCP 文件出站只接受 `MUSTER_HOME/exchange/outbox` 里的一个普通文件名，入站只放 `exchange/inbox`，不提供任意本机路径、发密钥、改策略、更新程序或 shell 工具。

## 发布与回退

发布钥匙与**设备钥匙完全分开**。在可信离线管理机上：

```sh
muster-release keygen /private/new-release-keys
muster-release publish --key /private/new-release-keys/release.pk8 \
  --binary ./muster --output ./linux-release-42 --sequence 42 \
  --version 0.2.0 --os linux --arch x86_64
```

不要把发布私钥放 Git、VPS 或 CI。将 `release.pub` 通过独立可信渠道分发。发行目录只放 `release.json`、`release.sig`、`muster.bin`；每一平台分别生成清单，`os` 为 `linux / windows / macos`，`arch` 例如 `aarch64 / x86_64`。递增的 **sequence** 区分同版本不同构件，并防止旧清单重放。生产签名必须由真正持有发布权限的人做；测试签名不应作为正式信任锚。

```sh
muster update trust /trusted/release.pub
muster update apply ./linux-release-42          # 也接受 HTTPS 发行目录
muster managed -- check --json                 # 从已验证的版本槽启动
muster update status
muster update rollback                         # 恢复前一槽；无前一槽则回到引导程序
```

可选：`muster update channel https://updates.example.com/linux-x64/`；用不带 URL 的 `muster update channel` 关闭。仅显式设置通道的 B/C/D 在下次 `managed` 调用前尝试拉取；X/A 不自动激活。运行托管程序期间持共享锁，更新需独占锁。先验证清单签名、平台、长度、序号、文件摘要，再用同一设备身份给候选程序 30 秒运行 `check`。失败不覆盖上一版；通过后原子切换状态文件。不打断进行中的 CLI 或 MCP 工作，不会替换正在运行的原始 `muster.exe`。普通 `muster check` 仍指向安装时的版本。服务端、Web 和桌面按部署手册成套人工升级。

## 部署与复测

原地升级：停写、用旧版备份，保留完整的旧工作目录和旧二进制，在独立副本上运行新版。schema 2/3 会事务迁移至 **4**，旧聊天附件只建目录索引，不复制大文件。原地升级与从备份 `restore` 不同：后者撤销旧设备、清空探针授权和未发布的上传会话，保留已发布网盘/聊天对象和回收站。旧软件不能打开 schema 4。回退务必匹配旧库、旧 Web、旧服务端；已经产生新写入时，不直接覆盖。

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked && cargo test --locked --all-targets
npm ci --prefix web && npm run build --prefix web
python3 tests/workbench_smoke.py --bin target/debug --web web/dist
# 隔离 Linux 主机、有足够磁盘和时间才加 --large（1.5 GiB）
```

浏览器回归从 `web` 运行 `npm test`；Windows 原生登记用 [UI Automation 脚本](../tests/windows_enroll.ps1)。老构件升级用 [upgrade_smoke.py](../tests/upgrade_smoke.py)；不要传入正式工作库。Mac 构件须在 macOS 上用 `sh deploy/package-macos.sh` 构建；ad-hoc 签名只验证包内一致性，不代表有 Developer ID 或公证。

## 验收账本

| 环境 | 实际结果 |
|---|---|
| 悉尼 12，独立临时目录、本机回环、低优先级进程 | 真实 alpha.4 原地升级；**1,610,612,736 字节**文件在第一个 4 MiB 分片确认后停服，重启返回原会话和偏移，另一成员分段下载并验证全文件 SHA-256；还原快照后核对相同摘要，旧身份不能再登录。GC 后只剩仍被引用的对象。没有对生产数据写入，没有走公网传输这 1.5 GiB。 |
| Windows 隔离库、真实 WebView2 窗口 | 首次图形登记、自动进入工作区、CLI 复用同一身份。6 项 Rust 集成回归通过，另跑 CLI、MCP、探针、签名更新与恢复组合测试。 |
| Windows → 悉尼 12 跨主机、跨系统灾备 | Windows 创建一次性工作区，生成已验证快照；只传快照、校验信息与测试程序，不复制客户端私钥。Linux 恢复到新目录，旧设备与会话全部失效，重新登记后待办要求核对，聊天附件及网盘副本摘要均一致，C 仍只有一个盒。实验全程 268.7 秒（含程序打包和传输），目标机恢复加核验 0.4 秒；只是 1 MiB 样本，不是生产 RTO。可复现：[portable_snapshot.py](../tests/portable_snapshot.py) 分别执行 `make` 与 `verify`。 |
| Chrome 根路径和 `/muster/` | 两套流程通过：嵌套目录选择、网盘上传与预览、360px 布局、会话内多附件待办响应丢失后重试、浏览器 PIN 锁、设备资料。C 只收到自己盒的实时变更；撤销设备后原 WebSocket 在下一条消息时关闭，未收到通知，HTTP 同样拒绝。 |
| 私库 CI | [整合构建 64b3c94](https://github.com/sakura7777X/Muster/actions/runs/50626211900)：Ubuntu 检查和打包通过；macOS runner 编译 Apple Silicon `.app`、ad-hoc 签名及包校验通过。这不是用户在真实 Mac 上完成登记/托盘验收。 |

仍未验证：真实 iPhone Safari 和 Mac 首次登记、跨操作系统原生拖放与 DPI、生产 HTTPS/WSS 切换、真实磁盘耗尽和断电、生产数据规模的灾备时间、可信的生产发布钥匙与 HTTPS 自动更新通道、实际 Agent 连续多日处理业务。没有在正式桌面注册开机自启，也没有为正式设备开启探针或更新通道。
