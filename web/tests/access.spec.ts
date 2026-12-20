import { test, expect } from "@playwright/test";
import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { randomInt } from "node:crypto";
import { createServer } from "node:net";
import { writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { once } from "node:events";

const executable = (name: string) =>
  resolve(
    "../target/debug",
    name + (process.platform === "win32" ? ".exe" : ""),
  );

test("access management, process list and bans", async ({ page }, info) => {
  const probe = createServer();
  probe.listen(0, "127.0.0.1");
  await once(probe, "listening");
  const addr = probe.address();
  if (!addr || typeof addr === "string") throw new Error("Port unavailable");
  const origin = `http://localhost:${addr.port}`;
  const url = `${origin}/muster`;
  probe.close();
  await once(probe, "close");
  const args = ["--data", info.outputPath("state")];
  const server = executable("muster-server");
  const admin = (...cmd: string[]) =>
    execFileSync(server, [...args, ...cmd], { encoding: "utf8" }).trim();
  const home = (member: string) => info.outputPath(member);
  const env = { ...process.env, NO_PROXY: "localhost" };
  const cli = (member: string, cmd: string[], input?: string) =>
    JSON.parse(
      execFileSync(
        executable("muster"),
        ["--home", home(member), "--json", ...cmd],
        { encoding: "utf8", input, env },
      ),
    );
  const invite = admin("init", "Sakura");
  const pin = String(randomInt(100000, 1000000));
  execFileSync(server, [...args, "set-pin", "Sakura"], { input: pin + "\n" });
  const children: ChildProcess[] = [
    spawn(server, [
      ...args,
      "serve",
      "--web",
      resolve("dist"),
      "--origin",
      url,
      "--port",
      String(addr.port),
    ]),
  ];
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(err.message));
  try {
    await expect
      .poll(() =>
        fetch(`${url}/api/v1/health`)
          .then((r) => r.ok)
          .catch(() => false),
      )
      .toBeTruthy();
    const enroll = (member: string, label: string, code: string) =>
      cli(member, ["enroll", "--server", url, "--label", label, "--closed"], code + "\n");
    enroll("Sakura", "Sakura-PC", invite);
    enroll("Main", "main-vps", admin("add", "Main", "--role", "chief"));
    enroll("Lin", "lin-box", admin("add", "Lin"));
    for (const member of ["Sakura", "Lin"]) {
      cli(member, ["policy", "metrics", "on"]);
      children.push(
        spawn(executable("muster"), ["--home", home(member), "daemon"], {
          env,
        }),
      );
    }
    cli("Sakura", ["policy", "remote", "approve"]);
    cli("Lin", ["policy", "remote", "managed"]);
    await expect
      .poll(
        () =>
          cli("Sakura", ["fleet"]).items.filter(
            (d: { linked: boolean }) => d.linked,
          ).length,
      )
      .toBe(2);
    const ask = (scope: string) =>
      cli("Lin", [
        "access",
        "request",
        "Sakura-PC",
        "--scope",
        scope,
        "--reason",
        `排查构建环境 ${scope}`,
        "--minutes",
        "30",
      ]).id as number;
    const exec = ask("exec");

    await page.goto(url);
    await page.getByLabel("一次性密钥").fill(admin("web-key", "Sakura"));
    await page.getByLabel("PIN 码", { exact: true }).fill(pin);
    await page.getByRole("button", { name: "进入工作区", exact: true }).click();
    await page.getByRole("button", { name: "访问管理", exact: true }).click();
    const card = (name: string) => page.getByRole("region", { name });
    // A browser sees its computers' switches but cannot flip them.
    await expect(card("我的电脑")).toContainText("远程访问逐次批准");
    await expect(page.locator(".access").getByRole("switch")).toHaveCount(0);
    // Commands must be approved on the machine itself; the browser may only refuse.
    const pending = card("待我批准");
    await expect(pending).toContainText("Lin · lin-box 申请「命令与终端」");
    await expect(pending).toContainText(`muster access approve ${exec}`);
    await expect(pending.getByRole("button", { name: "批准" })).toHaveCount(0);
    const forged = await page.request.post(
      `${url}/api/v1/access/grants/${exec}/approve`,
      { headers: { origin }, data: {} },
    );
    expect(forged.status()).toBe(403);
    // Looking at load is low-risk and may be approved from any of the owner's sessions.
    ask("view");
    await pending.getByRole("button", { name: "批准" }).click();
    await expect(card("当前有效授权")).toContainText(
      "Lin · lin-box 已获准「查看资源与进程」",
    );
    await page.screenshot({
      path: info.outputPath("access.png"),
      fullPage: true,
      animations: "disabled",
    });
    // An unattended machine in managed mode is approved here, by the owner, from a browser.
    enroll("Kai", "kai-box", admin("add", "Kai"));
    const kai = cli("Kai", [
      "access",
      "request",
      "lin-box",
      "--scope",
      "exec",
      "--reason",
      "联调",
      "--minutes",
      "30",
    ]).id as number;
    await expect(pending).toContainText("Kai · kai-box 申请「命令与终端」");
    await expect(pending).toContainText("Lin 的 lin-box");
    await pending.getByRole("button", { name: "批准" }).click();
    await expect(card("当前有效授权")).toContainText("Kai · kai-box 已获准");
    expect(
      cli("Kai", ["exec", "lin-box", "--", "echo", "from-kai"]).stdout,
    ).toContain("from-kai");
    // The owner reaches it without asking, so it is not offered in the request form.
    expect(
      cli("Sakura", ["exec", "lin-box", "--", "echo", "from-owner"]).stdout,
    ).toContain("from-owner");
    await card("申请访问其他电脑")
      .getByRole("button", { name: "新申请" })
      .click();
    await expect(
      card("申请访问其他电脑").locator("select").first(),
    ).not.toContainText("lin-box");
    cli("Sakura", ["access", "revoke", String(kai)]);
    await expect(card("当前有效授权")).not.toContainText("Kai");
    // The machine signs; then the command runs and is recorded for both sides.
    expect(cli("Sakura", ["access", "approve", String(exec)]).status).toBe(
      "approved",
    );
    expect(
      cli("Lin", ["exec", "Sakura-PC", "--", "echo", "from-lin"]).stdout,
    ).toContain("from-lin");
    await expect(card("访问记录")).toContainText("执行命令");
    await expect(card("访问记录")).toContainText("经批准");
    await card("当前有效授权")
      .getByRole("button", { name: "撤销" })
      .first()
      .click();
    await expect(card("当前有效授权").getByRole("button")).toHaveCount(1);

    // Five wrong sign-ins close an address until an administrator reopens it.
    for (let i = 0; i < 6; i++) {
      const res = await page.request.post(`${url}/api/v1/web/bind`, {
        headers: { origin, "x-forwarded-for": "198.51.100.7" },
        data: { key: "0".repeat(64), pin: "000000", label: "x" },
      });
      expect(res.status()).toBe(i < 5 ? 401 : 403);
    }
    await page.reload();
    await page.getByRole("button", { name: "访问管理", exact: true }).click();
    const bans = card("登录封禁");
    await expect(bans).toContainText("198.51.100.7");
    await bans.getByRole("button", { name: "解封" }).click();
    await expect(bans).toContainText("没有被封禁的来源");

    // The board: a read-only task manager, asked for on demand.
    await page.getByRole("button", { name: "看板", exact: true }).click();
    await page.screenshot({
      path: info.outputPath("board-map.png"),
      fullPage: true,
      animations: "disabled",
    });
    await page.getByRole("button", { name: "卡片" }).click();
    // The owner gives a computer its own picture.
    await page.getByRole("button", { name: "编辑设备 lin-box" }).click();
    await page.screenshot({
      path: info.outputPath("device-edit.png"),
      animations: "disabled",
    });
    await page.getByRole("button", { name: "设置头像" }).click();
    await page.locator(".avatar-editor input[type=file]").setInputFiles({
      name: "dot.png",
      mimeType: "image/png",
      buffer: Buffer.from(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==",
        "base64",
      ),
    });
    await page.getByRole("button", { name: "保存头像" }).click();
    await expect(page.locator(".node-card .node-mark img")).toHaveCount(1);
    await page.screenshot({
      path: info.outputPath("board-cards.png"),
      fullPage: true,
      animations: "disabled",
    });
    await page.getByRole("button", { name: "查看 lin-box 详情" }).click();
    await page.getByRole("tab", { name: "进程" }).click();
    await expect(page.locator(".process-list tbody tr").first()).toBeVisible();
    await page.screenshot({
      path: info.outputPath("processes.png"),
      animations: "disabled",
    });
    await page.getByRole("tab", { name: "访问" }).click();
    await expect(page.locator(".node-access")).toContainText("托管");
    await page.setViewportSize({ width: 360, height: 760 });
    await page.keyboard.press("Escape");
    await page
      .getByRole("region", { name: "设备看板" })
      .getByRole("button", { name: "访问管理" })
      .click();
    await expect(card("申请访问其他电脑")).toBeVisible();
    await page.screenshot({
      path: info.outputPath("access-mobile.png"),
      fullPage: true,
      animations: "disabled",
    });
    // A file above the attachment limit travels through the drive and is referenced in the chat.
    const big = info.outputPath("big.bin");
    writeFileSync(big, Buffer.alloc(101 * 1024 * 1024, 7));
    await page.setViewportSize({ width: 1380, height: 860 });
    await page.getByRole("button", { name: "收件箱", exact: true }).click();
    await page.locator(".spaces button", { hasText: "@Lin" }).click();
    await page.locator(".space-composer input[type=file]").setInputFiles(big);
    await expect(page.locator(".composer-files")).toContainText("经网盘续传");
    await page.getByRole("button", { name: "发送消息" }).click();
    await expect(page.locator(".drive-reference")).toContainText(
      "聊天大文件/",
      { timeout: 90000 },
    );
    expect(cli("Lin", ["inbox"]).items[0].text).toContain("muster:file:");
    expect(errors).toEqual([]);
  } finally {
    for (const child of children) child.kill();
  }
});
