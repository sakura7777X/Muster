import { test, expect } from "@playwright/test";
import { execFileSync, spawn } from "node:child_process";
import { createServer } from "node:net";
import { resolve } from "node:path";
import { once } from "node:events";

const executable = (name: string) =>
  resolve(
    "../target/debug",
    name + (process.platform === "win32" ? ".exe" : ""),
  );

for (const prefix of ["", "/muster"]) {
  test(`passkey, mobile handoff and separate owner history at ${prefix || "root"}`, async ({
    page,
    context,
  }, info) => {
    const probe = createServer();
    probe.listen(0, "127.0.0.1");
    await once(probe, "listening");
    const addr = probe.address();
    if (!addr || typeof addr === "string") throw new Error("Port unavailable");
    const origin = `http://localhost:${addr.port}`;
    const url = `${origin}${prefix}`;
    probe.close();
    await once(probe, "close");
    const data = info.outputPath("state");
    const args = ["--data", data];
    const server = executable("muster-server");
    const admin = (...cmd: string[]) =>
      execFileSync(server, [...args, ...cmd], { encoding: "utf8" }).trim();
    const cli = (member: string, cmd: string[], input?: string) =>
      execFileSync(
        executable("muster"),
        ["--home", info.outputPath(member), "--json", ...cmd],
        {
          encoding: "utf8",
          input,
          env: { ...process.env, NO_PROXY: "localhost" },
        },
      );
    const code = admin("init", "Sakura");
    const child = spawn(server, [
      ...args,
      "serve",
      "--web",
      resolve("dist"),
      "--origin",
      url,
      "--port",
      String(addr.port),
    ]);
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    try {
      await expect
        .poll(async () =>
          fetch(`${url}/api/v1/health`)
            .then((r) => r.ok)
            .catch(() => false),
        )
        .toBeTruthy();
      for (const member of ["Lin", "Mira"])
        cli(
          member,
          ["enroll", "--server", url, "--label", member],
          admin("add", member) + "\n",
        );
      cli("Lin", ["send", "--to", "Mira", "--text", "仅查阅可见"]);
      cli("Lin", [
        "send",
        "--to",
        "Sakura",
        "--text",
        "请确认构建",
        "--assign",
        "Sakura",
      ]);
      const session = await context.newCDPSession(page);
      await session.send("WebAuthn.enable");
      await session.send("WebAuthn.addVirtualAuthenticator", {
        options: {
          protocol: "ctap2",
          transport: "internal",
          hasResidentKey: true,
          hasUserVerification: true,
          isUserVerified: true,
          automaticPresenceSimulation: true,
        },
      });
      await page.goto(url);
      await expect(page).toHaveURL(`${url}/`);
      const button = (name: string) =>
        page.getByRole("button", { name, exact: true });
      await expect(button("使用通行密钥登录")).toBeVisible();
      await page.screenshot({ path: info.outputPath("login.png") });
      await button("首次使用？用邀请登记").click();
      await page.getByLabel("一次性邀请码").fill(code);
      await page.getByLabel("设备名称").fill("Chrome");
      await button("创建通行密钥").click();
      await expect(page.getByText("请确认构建")).toBeVisible();
      if (prefix) {
        expect(
          (await context.cookies(origin)).some((c) => c.name === "muster"),
        ).toBe(false);
        expect(
          (await page.request.get(`${origin}/api/v1/health`)).status(),
        ).toBe(404);
      }
      await expect(page.getByText("仅查阅可见")).toHaveCount(0);
      await page.screenshot({ path: info.outputPath("home.png") });
      const invalidUpload = await page.evaluate(async () => {
        const me = await (await fetch("./api/v1/me")).json();
        const form = new FormData();
        form.append(
          "meta",
          JSON.stringify({
            space: me.spaces[0].id,
            text: "未校验",
            file: { name: "broken.bin", size: 4, sha256: "0".repeat(64) },
          }),
        );
        form.append("file", new Blob(["data"]));
        const r = await fetch("./api/v1/post", {
          method: "POST",
          headers: { "Idempotency-Key": crypto.randomUUID() },
          body: form,
        });
        return { status: r.status, body: await r.json() };
      });
      expect(invalidUpload).toEqual({
        status: 422,
        body: { error: "integrity_mismatch" },
      });
      await button("消息查阅").click();
      await expect(page.getByText("仅查阅可见")).toBeVisible();
      await expect(page.getByText("未校验")).toHaveCount(0);
      await expect(button("回复")).toHaveCount(0);
      await expect(button("领取")).toHaveCount(0);
      await button("退出登录").click();
      await page.getByLabel("成员名").fill("Sakura");
      await button("使用通行密钥登录").click();
      await expect(button("领取")).toBeVisible();
      await page.setViewportSize({ width: 360, height: 780 });
      await page.emulateMedia({ reducedMotion: "reduce" });
      await page.screenshot({ path: info.outputPath("mobile.png") });
      await button("领取").click();
      await button("提交结果").click();
      await page.getByLabel("处理说明").fill("已验证");
      await page.locator("input[type=file]").setInputFiles({
        name: "结果.txt",
        mimeType: "text/plain",
        buffer: Buffer.from("ok"),
      });
      await button("提交结果并完成").click();
      await expect(page.getByText("已完成", { exact: true })).toBeVisible();
      await expect(page.getByText("结果.txt", { exact: false })).toBeVisible();
      const download = page.waitForEvent("download");
      await page.getByLabel("下载附件").click();
      expect(await (await download).failure()).toBeNull();
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth),
      ).toBeLessThanOrEqual(360);
      const result = JSON.parse(cli("Lin", ["inbox"]));
      expect(result.items[0].text).toBe("已验证");
      expect(result.items[0].file.size).toBe(2);
      expect(result.items[1].task.status).toBe("done");
      await page.emulateMedia({ colorScheme: "dark" });
      await page.screenshot({ path: info.outputPath("thread.png") });
      expect(errors).toEqual([]);
    } finally {
      if (child.exitCode === null) {
        const exited = once(child, "exit");
        child.kill();
        await exited;
      }
    }
  });
}
