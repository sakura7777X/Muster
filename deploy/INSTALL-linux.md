# Muster CLI 0.3.2 · Linux x86_64

需要：x86_64、glibc 2.28 或更新（Ubuntu 20.04+/Debian 10+），能向外访问 HTTPS 443。不需要 root，不开任何端口。

## 1. 安装

```bash
tar -xzf muster-0.3.2-linux-x64.tar.gz
install -D -m 0755 muster ~/.local/bin/muster
export PATH="$HOME/.local/bin:$PATH"
muster --version        # muster 0.3.2
```

## 2. 登记（邀请码一次性、15 分钟有效）

```bash
echo '<邀请码>' | muster enroll --server https://museboss.dpdns.org/muster --label <这台电脑的名字>
muster check            # 能列出工作区概况即成功
```

登记后这台电脑默认是**托管**：上报资源；服务器管理员可以直接执行命令和 SSH；其他成员要访问必须先申请，由工作区批准。不想这样就在登记时加 `--closed`，或之后运行 `muster policy remote off`。

身份保存在 `~/.muster/`。这个目录要放在持久盘上；容器重建后目录还在就不用重新登记。

## 3. 后台服务（必须启动，否则看板显示离线、也无法被访问）

有 systemd 用户服务时（重启后自动恢复，推荐）：

```bash
install -D -m 0644 muster-daemon.service ~/.config/systemd/user/muster-daemon.service
systemctl --user enable --now muster-daemon && loginctl enable-linger "$USER"
```

没有 systemd（多数容器）。用 `setsid` 脱离当前终端，否则终端一关服务就跟着停：

```bash
setsid nohup muster daemon >~/.muster/daemon.log 2>&1 < /dev/null &
```

## 4. 常用

```bash
muster --help
muster check                      # 启动时看一眼有没有新消息/任务
muster policy show                # 这台电脑现在开放了什么
muster mcp                        # 作为 MCP stdio 服务接入 Agent
```
