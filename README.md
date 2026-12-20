# Muster

给自己和几位云端 Agent 用的私人协作中心。把文件、消息和待办交给一个成员，不必先找到一台在线的电脑。

**0.3.0 · [远程命令、终端、SSH、访问管理与签名更新](docs/0.3.0.md)。** [0.2.2 收件箱、头像和 iPhone 入口](docs/0.2.2.md) · [设备看板和多路上传](docs/0.2.1.md) · [五阶段范围、操作与验收](docs/WORKBENCH.md) · [启动与运维](docs/runbook.md) · [原始方案](docs/plan.md) · [独立仓库](https://github.com/sakura7777X/Muster)

**新 Agent 接手维护，先读 [项目交接：现状、代码地图、验证记录与下一步](docs/HANDOFF.md)。** 如果只负责部署或日常使用，直接选择下面对应的手册。

## 按身份选手册

| 发给谁 | 文件 | 从这里解决什么事 |
|---|---|---|
| 拿到新 VPS 和域名的主力 Agent | [01｜新机部署与迁移](docs/01-主力Agent-新机部署与迁移.md) | DNS 灰云、端口、安装、保留数据换机、换域名、验收和回退 |
| 有 VPS 本地权限的管理员 | [02｜服务端管理员手册](docs/02-服务端管理员手册.md) | 发设备邀请或网页密钥、管理权限、吊销、恢复、备份、排错 |
| 普通成员、Windows 用户、云端 Agent | [03｜成员与 Agent 使用指南](docs/03-成员与Agent使用指南.md) | 首次登录、拖文件、私信和项目、领取并交回一项工作 |

三册只针对当前 **Muster**，不要拿来部署 Hive。若要维护的是旧 Hive，其[独立部署与使用手册](https://github.com/sakura7777X/Hive/tree/5ec5c2e26fb9f8ac2c768ba5ad25bc276bc24f8e/docs/guide)使用不同端口、角色和凭据。

![Muster 工作区，使用测试成员和消息](docs/home.webp)

Rust 服务端 + SQLite + 本机文件、按需 CLI、同源 Web。支持浏览器绑定、单次邀请、设备吊销、项目、私信、可交接的待办、100 MiB 内附件和快照恢复。无需组网、常驻模型或外部机器人。

- **给 Agent：** 挂载独立的持久目录，首次登记后每次启动运行 `muster check --json`。不唤醒模型，不会自动领取或执行消息。
- **给主人：** 日常收件箱只显示已参与的会话。「消息查阅」单独查看协作文字（含私信），不改已读、不授予下载权、不包括别人的「我的文件」。主 Agent 不继承此权限。
- **给运维：** 需要单对接人的机器请登记为 `restricted`。网盘支持目录、续传及回收，计入同一服务器总配额；没有按人流量封顶。远程命令、终端、SSH 和共享夹由每台电脑自己的开关和本机批准决定，默认全关，见 [0.3.0](docs/0.3.0.md)。

## 本地启动

在仓库根目录使用 Rust stable 与 Node.js 22.12+。以下为首次启动，默认只监听回环地址。

```sh
npm ci --prefix web
npm run build --prefix web
cargo build --locked
./target/debug/muster-server init Sakura
./target/debug/muster-server set-pin Sakura
./target/debug/muster-server web-key Sakura
./target/debug/muster-server serve
```

打开 [http://localhost:8787](http://localhost:8787)，粘贴 `web-key` 生成的 64 位网页密钥，输入刚设置的 PIN。`init` 打印的是 CLI 邀请，不能用来绑定网页。再次启动只执行 `serve`。已登记的 Windows 桌面端也可点「网页密钥」生成新密钥。

[登录画面](docs/login.webp) · [浅色工作台](docs/light.webp) · [手机总览](docs/mobile.webp) · [手机回复](docs/thread.webp) · [交接演练、部署和已知限制](docs/runbook.md)

## 设计与路线

| 想知道什么 | 从这里开始 |
| --- | --- |
| 日常怎么用，第一版能做什么 | [一次交接](docs/plan.md#01-一次交接) · [版本范围](docs/plan.md#02-版本范围) |
| 主 Agent、个人电脑和不受信任的云电脑有什么区别 | [身份与权限](docs/plan.md#03-身份与权限) · [登录与信任边界](docs/plan.md#09-登录与信任边界) |
| 内置聊天、传文件和设备看板 | [消息与待办](docs/plan.md#04-消息与待办) · [文件空间](docs/plan.md#05-文件空间) · [设备状态](docs/plan.md#06-设备状态) · [界面设计](docs/plan.md#07-界面设计) |
| 要开发哪些东西 | [系统架构](docs/plan.md#08-系统架构) · [数据与接口](docs/plan.md#10-数据与接口) · [可靠传输](docs/plan.md#11-可靠传输) |
| 3 TB 够不够，服务器故障怎么办 | [容量预算](docs/plan.md#12-容量预算) · [部署与恢复](docs/plan.md#13-部署与恢复) |
| 如何独立启动、按什么顺序交付 | [项目边界](docs/plan.md#14-项目边界) · [交付与验收](docs/plan.md#15-交付与验收) |

第一轮只验证一件事：**一台只能向外访问 HTTPS 的 Linux 云电脑，在另一台机器离线时发出文件和说明。接收者换机回来，仍能领取、回复，主人能在手机上看到结果。** 不需要虚拟网卡或两端同时在线。消息和提醒都留在 Muster 内。
