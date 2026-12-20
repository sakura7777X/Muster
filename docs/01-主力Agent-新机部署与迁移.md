# 01｜给主力 Agent：拿到新 IP 和域名，怎样部署或迁移 Muster

适用：Muster `0.2.0`、Ubuntu 24.04、systemd、Caddy。本文的预编译包是 **Linux x86_64**。这是协作平台，不是 Hive；不安装 EasyTier，也不需要网络根钥匙。原站原地升级与换机恢复是两件事；前者先读[升级记录](0.2.0.md)。

**先选路线，不要从头一路粘贴：**

| 主人要的结果 | 数据步骤 | 客户端结果 |
|---|---|---|
| 建一个全新空工作区 | 第 1–4 节 → **5A** → 第 6–8 节 | 建新主人、新成员；分别登记 |
| 服务器和域名都换，保留现在的工作 | 第 1–4 节 → **5B** → 第 6–8 节 | 成员、空间、消息、附件保留；设备重新登记，浏览器重新绑定 |
| 只是现有服务器换公网 IP，原数据、域名和路径不变 | 更新 DNS，核对防火墙和 HTTPS；**不运行 `init` 或 `restore`** | 解析生效后，原身份继续使用；这与从备份恢复不同 |

### 1. 开工前向主人确认

- [ ] 新机的公网 IP、SSH 用户和端口；在云平台控制台核对 SSH 主机指纹，用自己的运维公钥登录，不索要或传递主人的私钥。
- [ ] 最终网址：推荐独立的 `https://muster.example.com`；若已有可信站点，可用 `https://example.com/muster/`。示例中的域名/IP 都要换成真实值。
- [ ] 空库还是迁移？若迁移，记下旧服务的**实际**版本、可执行文件、Web 路径、数据目录、域名/挂载路径、附件额度、部署覆盖项、备份位置。不要假定悉尼旧机就是模板路径。
- [ ] 谁控制 DNS、谁有紧急控制台、谁接收主人登记邀请、什么时候允许停写？确认要保留的首页/Hive/其他服务。**没有当次同意，不改 DNS/防火墙，不停旧服务，不初始化或覆盖旧目录。**
- [ ] 选择已测试的提交，确认备份有足够空间，准备加密的异机副本。附件默认总额度 10 GiB，但系统、临时上传和每份完整备份都另占磁盘。

旧机只读盘点：`systemctl show muster -p FragmentPath -p DropInPaths -p ExecStart -p User`、`systemctl cat muster`、`df -h`、`sudo ss -lntup`。配置只在私有运维终端看，别原样发到群聊。**不要用 `muster-server init` 探测目录。**

### 2. 域名、灰云和端口

**不用专门把域名迁去 Cloudflare。** 在当前权威 DNS 服务商添加记录就可以。如果已经用 Cloudflare，选择 **DNS only / 仅 DNS（灰云）**：浏览器直连 VPS，证书由 Caddy 管。这里不依赖橙云、Tunnel 或 CDN；开橙云会额外引入代理的上传限制、TLS 和缓存配置，不是本手册的部署方式。不要为了加一条记录把整个域名的 NS 换掉，影响邮件或旧站。

1. 给新 VPS 绑静态公网 IPv4。新建 `A` 记录：名称 `muster`，值为新 IP；根域才用 `@`。只有 IPv6 路由和防火墙也可用才加 `AAAA`。检查并处理指向旧机的 `AAAA`，否则部分手机会一直连错。
2. 若复用旧主机名，提前降低 TTL（如 300 秒），等原 TTL 过去；**正式切换前仍指向旧机**。若是全新主机名，可先解析到新机办证，验收前不要让用户开始写入。
3. 云安全组/Lightsail 防火墙和系统防火墙都要核对。下表只列 Muster，不动同机其他服务已有的规则。

| 入站 | 来源 | 为什么 |
|---|---|---|
| TCP 443 | 使用网站的设备；公网服务通常对外 | 网页、CLI、桌面端都走这一个 HTTPS 入口 |
| TCP 80 | 公网 | 本方案用于 HTTP 跳转和 Caddy 自动申请/续期证书 |
| TCP 22，或实际 SSH 端口 | 仅主人的管理 IP、运维出口或受控管理网 | 仅运维登录；Agent 收发消息不需要 SSH |
| TCP 8787 | **不开放公网** | Muster 只监听 `127.0.0.1:8787`，给同机反向代理使用 |

不为 Muster 开 UDP、数据库端口、Caddy 管理端口或 Hive 的组网端口。客户端只需能**出站访问 443**；新机还须能解析 DNS、对时、出站访问证书和软件源。使用 UFW 时先 `sudo ufw status verbose`；先放行并用**第二个会话**验证真实 SSH 来源/端口，再考虑启用规则，保留云控制台。不要复制一套规则覆盖已有防火墙。

```bash
# 管理电脑或其他外网机器；核对结果是否为预期的新/旧 IP
dig +short A muster.example.com
dig +short AAAA muster.example.com
# Windows 没有 dig：nslookup muster.example.com
```

若用 Lightsail，在实例「Networking / 网络」的 IPv4 防火墙中加上表对应的 TCP 规则；启用 IPv6 时其规则也要单独核对。若系统启用了 UFW，**获准后**再加相应规则。先把示例地址换成自己的管理出口，SSH 不是 22 就改端口；以下不启用或重置防火墙：

```bash
ADMIN_CIDR=198.51.100.27/32       # 示例保留地址，不是真实出口
SSH_PORT=22
sudo ufw allow from "$ADMIN_CIDR" to any port "$SSH_PORT" proto tcp
sudo ufw allow 80/tcp
sudo ufw allow 443/tcp
sudo ufw status numbered
```

若原来就有“全网可 SSH”的规则，新增受限规则不会自动收窄旧规则；先确认第二条 SSH 连接和控制台救援可用，再经主人确认单独处理。DNS 正常但仍无法访问时，从外网检查 HTTPS，而不是只在服务器上 `ping` 自己。

### 3. 软件从哪来

**推荐在受信的管理机下载，不把 GitHub 密钥留在生产 VPS。** 私有仓库 `sakura7777X/Muster` 的 `Muster checks` 工作流在 `main` 的成功 push 上生成 `muster-linux-x64` 构件，保留 14 天。选定提交，不要把“刚下载的”当成“已经测试过的”。

```bash
# 管理机，已用 gh 登录且能读私有仓库；选对应提交的成功 run
gh run list -R sakura7777X/Muster --workflow check.yml --branch main --event push --status success
read -rp '已核对的运行 ID: ' RUN_ID
gh run view "$RUN_ID" -R sakura7777X/Muster --json headSha,conclusion,headBranch
gh run download "$RUN_ID" -R sakura7777X/Muster -n muster-linux-x64 -D "./muster-release-$RUN_ID"
cd "./muster-release-$RUN_ID"
sha256sum muster-linux-x64.tar.gz
scp muster-linux-x64.tar.gz NEW_HOST:       # NEW_HOST 是已核对指纹的 SSH 别名
```

构件过期时，在可信 Linux x64 构建机取同一提交。需要 Rust stable、C/C++ 工具链、CMake、Node 22.12+ 和 npm。仓库根目录运行：

```bash
npm ci --prefix web && npm run build --prefix web
cargo build --release --locked --bin muster --bin muster-server
tar -czf muster-linux-x64.tar.gz web/dist docs deploy/Caddyfile deploy/muster.service README.md \
    -C target/release muster muster-server
```

若新机是 ARM，不要尝试运行 x64 包；为目标架构另行构建并验收。VPS 运行时不需要 Node 或 Rust。

### 4. 新服务器：安装程序，不碰旧数据

下面以**全新、无重名服务**的 Ubuntu 为例，使用 Bash。同机已有反向代理时先看第 6 节，不要启动第二个占用 80/443 的服务。

```bash
uname -m                           # 预编译包应是 x86_64
timedatectl status
df -h
sudo ss -lntup
sha256sum "$HOME/muster-linux-x64.tar.gz"   # 与管理机的可信摘要逐字比对，不同就停
```

以下路径按用途分开：`/opt/muster` 放程序和静态网页，只有 root 能写；`/var/lib/muster/workspace` 是**这份新机教程**使用的生产库；`/var/backups/muster` 放临时同机快照。升级旧安装不得机械套用这些路径。

```bash
# 仅新机首次安装。在同一个 Bash 会话依次运行；若已有安装先停下来盘点。
set -e
test ! -e /opt/muster && test ! -e /etc/systemd/system/muster.service || { echo '发现已有安装'; exit 1; }
STAGE=$(mktemp -d)
tar -tzf "$HOME/muster-linux-x64.tar.gz" | sed -n '1,40p'
tar -xzf "$HOME/muster-linux-x64.tar.gz" -C "$STAGE" --no-same-owner
test -f "$STAGE/web/dist/index.html"
getent passwd muster >/dev/null || sudo useradd --system --user-group --no-create-home \
    --home-dir /var/lib/muster --shell /usr/sbin/nologin muster
sudo install -d -m 0755 /opt/muster/web
sudo install -m 0755 "$STAGE/muster-server" "$STAGE/muster" /opt/muster/
sudo cp -R "$STAGE/web/dist" /opt/muster/web/
sudo chmod -R u=rwX,go=rX /opt/muster/web/dist
sudo install -d -o muster -g muster -m 0700 /var/lib/muster /var/backups/muster
sudo install -m 0644 "$STAGE/deploy/muster.service" /etc/systemd/system/muster.service
/opt/muster/muster-server --version
```

若本机已有同名 `muster` 用户，先核对它确为此服务的专用用户和组。以下两个例子都把公网地址写在 **systemd 的持久配置**里，而非只在当前终端 `export`：

```bash
# 新 VPS；选一个站点值。URL 不带查询参数、凭据或片段。
SITE=https://muster.example.com
# 同站点子路径的替代值：SITE=https://example.com/muster
sudo install -d -m 0755 /etc/systemd/system/muster.service.d
printf '%s\n' '[Service]' "Environment=MUSTER_ORIGIN=$SITE" \
  'ExecStart=' 'ExecStart=/opt/muster/muster-server --data /var/lib/muster/workspace serve --proxy-client-ip --web /opt/muster/web/dist' \
  | sudo tee /etc/systemd/system/muster.service.d/site.conf >/dev/null
sudo systemctl daemon-reload
sudo systemctl show muster -p User -p ExecStart    # 应为 muster 用户，且数据路径准确
```

`--proxy-client-ip` 适用于本文的同机 Caddy 直连部署。Caddy 必须根据真实连接设置 `X-Forwarded-For`；Muster 只取最后一跳。不开这个开关时不信任转发头、不做 IP 封禁，但网页密钥和设备各自的失败次数仍然生效。不要直接信任 CDN 或客户端自报的地址。

### 5A. 我要一个新工作区

**只在确认不迁旧数据时执行本节。** `Sakura` 是示例主人名，不是密码。邀请直接打印到当前私有终端，切勿在录屏、开着 `set -x` 或自动收集 stdout 的部署流水线里运行。

```bash
sudo test ! -e /var/lib/muster/workspace || { echo '数据目录已存在，请停止'; exit 1; }
sudo -u muster /opt/muster/muster-server --data /var/lib/muster/workspace init Sakura
sudo -u muster /opt/muster/muster-server --data /var/lib/muster/workspace set-pin Sakura
```

第一条管理命令建唯一主人并发一份 15 分钟的 **CLI 邀请**，第二条交互设置网页 PIN。等 HTTPS 通了再发网页密钥。接下来**跳过 5B**，去第 6 节。

### 5B. 我要保留旧工作区（换机、换域名的推荐路线）

**不运行 `init`。** 标准备份会检查 SQLite、每个附件的大小和摘要；恢复会保留成员、项目、消息、文件和 PIN 校验值，但撤销旧设备、会话和两类未用邀请；未结束的任务标为需核对。即使新旧域名相同，使用这条恢复路线也要重新登记。建议先用独立目录和临时地址完整演练一遍；验收库不得当正式库使用。

1. **先做在线备份并演练。** 用旧机正在使用的服务端二进制和数据路径做 `backup`；同版本 `restore` 到一个不存在的演练目录。验证一个已知附件和一个项目，不在生产库写测试数据。留一份受保护的异机备份和旧版本的二进制、网页、unit/Caddy 配置。
2. **约定停写点。** 通知所有成员，核对进行中的任务；经主人确认后只停止旧 `muster.service`，不停止共享 Caddy/Hive。维护期间不在旧库发邀请、改成员或恢复服务；防止旧机自动重启后重新接收写入。没有停写点，在线备份之后的消息就不会出现在新机。
3. **旧机做最后一次备份。** 在旧机的 Bash 设置下面两个值（举例为模板布局，**须换成第 1 节查到的实际路径**）。目标父目录需由 `muster` 可写，快照名取全新值。

   ```bash
   OLD_SERVER=/opt/muster/muster-server
   OLD_DATA=/var/lib/muster
   sudo systemctl stop muster
   sudo -u muster "$OLD_SERVER" --data "$OLD_DATA" backup /var/backups/muster/cutover-01
   ```

4. **传快照，不传 SSH 密钥或客户端身份目录。** 下例在能分别 SSH 两端的可信管理机 Bash 运行；两别名均已核对指纹。前提：经授权可非交互 `sudo -n -u muster`；若需密码，改由运维人员在两端做受保护的私有传输，不要把密码塞进管道。`incoming` 必须是新目录，失败后改用另一个空目录，**不要合并两次传输**。

   ```bash
   set -eo pipefail
   ssh NEW_HOST 'sudo -n -u muster mkdir -m 0700 /var/lib/muster/incoming'
   ssh OLD_HOST 'sudo -n -u muster tar -C /var/backups/muster -czf - cutover-01' |
     ssh NEW_HOST 'sudo -n -u muster tar -C /var/lib/muster/incoming -xzf - --no-same-owner'
   ```

5. **新机从最终快照恢复。** `--data` 是要生成的工作库，`restore` 后面才是快照。工作库本身必须不存在，父目录须对 `muster` 可写。不要只复制在线的 `.sqlite`、手工改数据库版本，或直接从快照运行服务。

   ```bash
   sudo -u muster /opt/muster/muster-server --data /var/lib/muster/workspace \
       restore /var/lib/muster/incoming/cutover-01
   sudo -u muster /opt/muster/muster-server --data /var/lib/muster/workspace devices
   ```

   预期看到 `Verified:`，旧设备仍有历史记录，但 `active` 为 `false`。此时**不要再次 `add` 同名成员**；第 7 节用 `invite` 把新设备绑回旧成员。

### 6. 开服务，配置 HTTPS

先启动后端并检查回环地址。根部署用第一条 `curl`；子路径部署只用第二条。

```bash
sudo systemctl enable --now muster
systemctl is-active muster
# 二选一，结果为 {"version":"..."}
curl -fsS http://127.0.0.1:8787/api/v1/health
# curl -fsS http://127.0.0.1:8787/muster/api/v1/health
```

**独立域名、新 VPS**：安装受支持的 Caddy 2（[官方 Debian/Ubuntu 安装说明](https://caddyserver.com/docs/install#debian-ubuntu-raspbian)）。若 80/443 已被占用，先认清是哪个代理，在原代理上增加独立站点，不要强行抢端口。先备份现有配置，用 `sudoedit /etc/caddy/Caddyfile` 增加站点，别用重定向覆盖整个文件：

```caddyfile
muster.example.com {
    request_body {
        max_size 106MB
    }
    reverse_proxy 127.0.0.1:8787
}
```

**已有网站、需要挂 `/muster/`**：`MUSTER_ORIGIN=https://example.com/muster`。在**已有域名的站点块里**为 Muster 加专用路由，位于原先的兜底处理前，保留原站点其他路由。不要另外定义同名站点、不要用会剥掉前缀的 `handle_path`，也不要接管全站 `/api`。

```caddyfile
@muster path /muster /muster/*
handle @muster {
    request_body {
        max_size 106MB
    }
    reverse_proxy 127.0.0.1:8787
}
```

同域路径**不是**浏览器安全隔离；同域其他网页也必须可信。Caddy 需要保留请求的 `Origin`，不缓存认证响应。验证并平滑重载（共用站点需使用现有服务的环境变量验证；全新安装且服务尚未启动时，用 `sudo systemctl enable --now caddy` 代替 reload）：

```bash
sudo caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile
sudo systemctl reload caddy
```

仅在验证通过、旧机已冻结或确认是新工作区后，才切生产 DNS/入口。用真实域名验 HTTPS；**不点击忽略证书、不用 `curl -k`**。若同一域名还承载 Hive/首页，改 A/AAAA 会把它们一起切过去：要么用 Muster 专属子域名，要么先另有经批准的全站切换方案。

### 7. 重连顺序和验收

1. **外网验证。** `curl -fsS "$SITE/api/v1/health"` 显示预期版本；浏览器打开 `"$SITE/"` 能加载登录页、图标和字体。子路径部署应把 `/muster` 跳到 `/muster/`。同站旧首页/Hive 仍可用；公网没有新增 8787 规则。单看 `health` 不能证明数据迁对了。
2. **先恢复主人。** 新库用 `init` 的邀请；恢复库用 `invite Sakura`。在 Windows 用新邀请和最终 `--server` 登记，再启动桌面端。旧身份目录保留私有，不要删除或把 `identity.json` 发给主力 Agent；已有身份时先为新站选独立的 `MUSTER_HOME`。桌面端和 CLI 必须使用同一个目录（见[通用指南](03-成员与Agent使用指南.md)）。
3. **再绑浏览器和每个 Agent。** 主人桌面点「网页密钥」，或在新机用 `web-key Sakura`；每个普通 Agent 只拿**自己成员名**的 `invite`，在自己的持久目录登记新域名。签名包含站点地址，CLI 不跟随重定向；不能靠旧网址 301 到新网址。不要复制另一台机器的设备私钥。
4. **数据验收。** 迁移库检查约定的成员/项目、已知消息及附件，从有权的账号下载并比对摘要；普通成员不能用「消息查阅」。`muster check --json` 能看到恢复标记；对未结束任务先核对现实结果，再 `confirm`，不要重做已经交付的工作。空库在独立测试环境做一次双成员上传、领取和回复，不向主人正式收件箱塞演示数据。
5. **交付给本人。** 提供最终网址、部署提交、运行账号/路径、哪些设备已登记、备份位置和回退窗口。密钥只单独交付给对应本人；交接报告里只记“已交付”。等主人书面确认，再安排旧机退役和撤权。

### 8. 什么时候应该停，怎么回退

| 症状 | 先查 |
|---|---|
| 本机健康检查失败 | `systemctl status muster --no-pager`、`sudo journalctl -u muster -n 40 --no-pager`；检查前缀、工作库权限及 `web/dist/index.html` |
| 本机正常，外网 502 / TLS 失败 | Caddy 是否代理到同一端口、A/AAAA 是否正确、80/443 两层防火墙、时间与证书；不要把 8787 暴露到公网“修好”它 |
| 首页能进，绑定 403 或资源 404 | 网址、`MUSTER_ORIGIN`、挂载路径、回源路径是否一致；有没有错误的缓存或 Origin 改写 |
| 登录后像空库 / 文件找不到 | **暂停写入**。核对 `ExecStart --data`、快照时间、成员以及附件权限，不要 `init` 或复制目录拼凑 |

**新机尚未收用户写入**：经确认停止新 Muster、恢复原路由或 DNS，确认只剩旧机可写，再恢复旧 Muster；保留新机现场和快照。**新机已经收到消息、任务变化或附件**：先停写并给新旧两边分别备份，列出差异，请主人决定如何保留新工作；不能简单把 DNS 切回去或覆盖任何一份库。Muster 没有双主同步或自动合库。

服务器交接后的日常发码、吊销、限额和备份见 [02｜管理员手册](02-服务端管理员手册.md)。
