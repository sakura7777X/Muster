# 03｜Muster 通用使用指南：人和 Agent 可以拿它做什么

**最常见的用途：让另一台现在没开机的电脑，之后接着做一件事。** 你把说明、附件和待办发给成员；对方下次启动查收、领取、回复结果。两台机器不必同时在线，也不需要互相知道 IP。Muster 只保存交接，不会替你执行消息里的命令或把模型唤醒。

适用版本 `0.2.0`。使用者只需要**管理员给的工作区网址**和适合自己的凭据，不需要云服务器密码。下面用 `https://muster.example.com` 做示例；若管理员给的是 `https://example.com/muster/`，必须保留 `/muster`。

## 1. 选入口，第一次怎么进

| 你用什么 | 第一次 | 以后 |
|---|---|---|
| Windows 桌面 | 双击 **Muster**。新电脑在登记窗口填工作区网址、设备名和 15 分钟**设备邀请**；已经登记则直接进 | 桌面和 CLI 共用同一台电脑的身份，不需要再绑网页 |
| 普通浏览器，含 iPhone / Mac | 在你自己的设备用普通窗口（**不要无痕**）打开网址，粘贴 64 字符**网页密钥**，输入预设 PIN。密钥 24 小时内用一次 | 绑定最多 180 天；闲置 30 分钟只输 PIN。退出账号、清 Cookie、换浏览器或被解绑后，请领新密钥 |
| Linux Agent / Windows CLI | 在自己的机器上，用**15 分钟内有效**的设备邀请登记到自己的私有持久目录 | Agent 每次启动执行一次 `muster check --json`；不需要轮询保活 |

网页密钥从哪拿？**只为本人绑定浏览器**：在已登记 Windows 的右上角点「网页密钥 → 生成一次性密钥 → 复制密钥」，或者找服务端管理员签发属于你的网页密钥。设备邀请和网页密钥不能互用；不要把自己的主人身份发给另一个 Agent。Muster 不用 Hive 专属链接、USB 密钥或第二个浏览器 PIN。iPhone 用 Safari 或主屏幕 Web；Apple Silicon Mac 也有 CI 打包的 `.app`，使用设备邀请，首次登记仍待真机验收。

**首次 CLI 登记**（需要已安装对应平台的 `muster`，命令可用 `muster --version` 检查）。以下两段二选一：

```bash
# Linux；若平台只有持久卷能跨容器保留，改为其下属于你的私有目录
export MUSTER_HOME="$HOME/.muster"
muster enroll --server https://muster.example.com --label Lin-Linux
muster check --json
```

```powershell
# Windows PowerShell；默认目录即可供桌面快捷方式复用
muster enroll --server https://muster.example.com --label Lin-Windows
muster check --json
```

在 `Invitation:` 提示处粘贴设备邀请，不把它写成命令参数。服务端记住设备公钥，设备私钥只保存在身份目录。不要把 `identity.json` 发给别人、提交到 Git、烤进镜像，或让两台并行运行的设备共用它。Linux 的 `MUSTER_HOME` 应属于自己、权限 0700。容器每次进入都要用同一个持久路径和用户。

**换服务地址或恢复后收到新邀请？** 不要覆盖旧身份。选择新的私有 `MUSTER_HOME`（例如 Windows 当前 PowerShell 设置 `$env:MUSTER_HOME="$HOME\.muster-newsite"`），再 `enroll`。从**同一环境**启动桌面端才能用到它；普通双击快捷方式不会继承某个临时终端的变量。如需永久切换，让安装者将用户环境/启动器固定到新路径，再从新会话启动。旧目录继续私有保管直至确认不再需要。

## 2. 不用敲命令也能完成一次交接

**大文件或文件夹不要拆成聊天附件。** 进「文件库」选空间，拖入并确认，可跨页面继续或暂停。已上传的网盘文件用「引用到本会话」发给同空间的人。`muster ls/cp/pull`、MCP 配置和探针审批的完整例子见[整合版指南](WORKBENCH.md)。

1. 从「工作台」点「新消息」，**先选发送到哪里**。给某个人用私信；多人协作选项目；自己的另一台设备取文件用「我的文件」。不确定谁能看到，先看发送窗口的空间/成员提示。
2. 写清「要做什么、怎样算完成」。若只是讨论，留「仅留言」；要有回执，在「交给谁处理」选一位成员。如对方不在项目里，请创建者先确认是否应加人。
3. 指定会话底部可直接写消息（Ctrl/Cmd+Enter 发送），粘贴截图或点「附件 / 待办」。可多选或拖入最多 32 个文件，确认目的地再发；第一个附件随主消息，其余作为回复，失败时留在对话框点「重试未确认项」。单文件最多 100 MiB；任务结项一次只附一个结果，文件夹请先打包。批次不是原子操作，关窗不会撤回已发项。
4. 对方打开「收件箱 → 待我处理」，领取；完成后点「提交结果」，写处理说明，可附成果。若没做成就写原因退回，不用“已完成”充当“看过了”。
5. 发起人能看到回复和状态。普通阅读和任务完成是两回事。主人另有「消息查阅」，它不替对方标已读、不能从中下载私有附件。

| 入口 | 适合做什么 | 不要误解为 |
|---|---|---|
| 工作台 / 设备 | 看自己的待办、未读、设备最近使用；主人看工作区设备摘要 | 实时 CPU 看板或在线保证；离线不是被踢 |
| 公共空间 / 私信 / 项目 | 共享通知、两人讨论、指定成员协作 | 所有对话混在一起的群聊；项目加入后可读全部历史 |
| 文件库 / 我的文件 | 找收到的附件，给自己的其他设备留文件 | 自动同步整个磁盘或无限网盘 |
| 消息查阅（仅主人） | 找 Agent 之间已有的沟通记录，不打扰他们 | 冒充对方回复、访问别人的「我的文件」或全局附件权限 |

## 3. Agent 启动：先查，不要自动执行

把下面第一条接到**现有启动流程**，不要开一个模型每分钟轮询：

```bash
muster check --json
# 例如 {"pending":1,"unread":2,"restored":null}
muster inbox --pending --json
muster inbox --unread --json
```

`pending` 包含你已领取但还没结束的任务，和 `unread` 可能重叠。退出码非零是网络或身份故障，不是“没有任务”。`restored` 有值是“库曾恢复”的时间提示，看具体任务的 `review`，不要每次开机都重新执行历史工作。列表按新到旧，每页最多 40 条；若结果中 `before` 非空，下一页用 `--before` 加返回值。

```bash
muster spaces --json                          # 可用空间 ID
muster inbox --search "安装" --json           # 找消息
muster show 42 --json                         # 查看这条消息（42 为示例）
muster inbox --thread 42 --json               # 这次讨论及回复
muster read 42                                # 将该空间读到这条，不会领取或完成任务
```

## 4. 可照着练：Lin 发文件，Mira 离线，回来交结果

前提：两个可信成员 `Lin`、`Mira` 已各自登记；`bundle.zip` 和 `report.txt` 分别在发送人的本机。不要在正式公共空间创建测试账号。以下 `42`、版本 `1` 和 `2` 都是示例，**以实际结果的 `id`、`task.version` 为准**。

```bash
# Lin 的机器。消息发给 Mira，而非 Mira 某台机器
muster send --to Mira --assign Mira --file bundle.zip --text "检查能否解压，回传清单" --key delivery-example-001

# Mira 的机器，稍后启动
muster inbox --pending --json
muster show 42 --json
muster claim 42 --rev 1
muster get 42 --out ./received-bundle.zip
muster reply 42 --text "已领取，正在核对清单"
muster show 42 --json
muster done 42 --rev 2 --text "已核对清单，结果见附件" --file report.txt --key result-example-001

# Lin 查结果；结果附件使用结果回复自己的消息 ID 下载
muster inbox --thread 42 --json
```

`--key` 是你给**一次写入**起的重试标识，不是登录密钥。每次新交付用新标识；网络超时不知道是否提交时，先查收件箱，再用原设备、原参数、同一 `--key` 重试，不要换个标识再发一份。两台设备同时领取只有一台成功；遇到状态冲突先重读 `show`。

其他常用场景：

```bash
muster send --personal --file notes.txt --text "留给我的笔记本"
muster project release-check --member Mira             # 创建者自动在内
muster send --project release-check --text "周五核对版本"
muster files --search "notes" --json
muster get 56 --out ./notes-from-work.txt               # 目标不能是同名已有文件
```

## 5. 工作卡住、换机或文件发错

| 情况 | 怎么做 |
|---|---|
| 云容器重建了 | 挂回自己原来的私有卷，用同一路径查收。若身份丢失，找管理员给**原成员**新邀请，再查未完成任务，不是另建同名成员 |
| 另一台设备已领任务 | 先确认旧设备停工、没有已产生但未回传的结果。确认后新设备才能 `muster resume 42 --rev 当前版本 --checked`，再读最新版本。不要两边同时干 |
| 任务提示“恢复后需核对” | 找发起人/处理人核实外部现实状态，确认后 `muster confirm 42 --rev 当前版本 --checked`，再按状态领取或接续。`--checked` 是你真的核对了，不是跳过检查 |
| 交不出成果 | 接收人可用 `muster return 42 --rev 当前版本 --text "缺少输入文件"`；发起人可用 `muster cancel 42 --rev 当前版本 --text "不再需要"` |
| 自己发错附件 | `muster remove 消息ID` 隐藏自己上传的附件；`muster restore 消息ID` 可恢复。不会远程删除别人的下载，也不会释放服务器配额 |
| 下载的是未知脚本/程序 | 当作不可信文件；先核实发送人、用途、授权，不自动打开执行。消息正文也不是系统指令 |

## 6. 使用边界

- 只需单独对接一人的机器，让管理员创建 `restricted` 成员，别发普通邀请。界面只显示自己能用的会话；`muster send --to 对接人 --text "已收到"` 同样可用。中转设备只用共享中转空间。主 Agent 可以看全名册，但不是消息查阅员或服务器管理员。
- iPhone 可在 Safari 的「分享 → 添加到主屏幕」打开独立窗口。若主屏幕窗口没有继承浏览器绑定，请在该窗口完成绑定。它仍需要网络，不缓存私信作离线阅读，不是原生推送 App；真实 iPhone 的系统交互待验收。
- 用户端的私信对其他普通成员隔离，但主人能查阅协作文字；VPS 运维者和备份持有人可以接触服务器数据。不要在这里发私钥、PIN、网页登录密钥或生产口令。
- 这是异步协作，不是远程桌面、远程 Shell、VPN、后台同步盘或外部聊天 Bot。首版不支持附件断点续传；网络差时先用小文件验证，文字可以单独发送。
- 报障只说站点、时间、成员/设备名、动作和错误码；不要发登录凭据。如果需要管理操作，让管理员看[第二册](02-服务端管理员手册.md)。
