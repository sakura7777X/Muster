import { test, expect } from "@playwright/test";
import { execFileSync, spawn } from "node:child_process";
import { createHash, randomBytes, randomInt } from "node:crypto";
import { createServer } from "node:net";
import { mkdirSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { once } from "node:events";

const executable = (name: string) =>
  resolve(
    "../target/debug",
    name + (process.platform === "win32" ? ".exe" : ""),
  );

for (const prefix of ["", "/muster"]) {
  test(`browser binding, mobile handoff and owner history at ${prefix || "root"}`, async ({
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
    admin("init", "Sakura");
    const pin = String(randomInt(100000, 1000000));
    execFileSync(server, [...args, "set-pin", "Sakura"], { input: pin + "\n" });
    const code = admin("web-key", "Sakura");
    const child = spawn(server, [
      ...args,
      "serve",
      "--web",
      resolve("dist"),
      "--origin",
      url,
      "--port",
      String(addr.port),
      "--host-label","Sydney Hub","--host-city","sydney",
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
          ["enroll", "--server", url, "--label", member, "--closed"],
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
      await page.goto(url);
      await expect(page).toHaveURL(`${url}/`);
      const button = (name: string) =>
        page.getByRole("button", { name, exact: true });
      await expect(button("进入工作区")).toBeVisible();
      await page.screenshot({
        path: info.outputPath("login.png"),
        animations: "disabled",
      });
      const bind = async (key: string) => {
        await page.getByLabel("一次性密钥").fill(key);
        await page.getByLabel("PIN 码", { exact: true }).fill(pin);
        await button("进入工作区").click();
      };
      const attempt = async (key: string, entered = pin) =>
        (
          await page.request.post(`${url}/api/v1/web/bind`, {
            headers: { origin },
            data: { key, pin: entered, label: "Test" },
          })
        ).status();
      const noRedeem = await page.request.post(`${url}/api/v1/enroll`, {
        data: {
          invite: code,
          label: "Other",
          key: "A".repeat(43),
          version: "test",
        },
      });
      expect(noRedeem.status()).toBe(401);
      expect(await attempt(code, "000000")).toBe(401);
      await bind(code);
      await expect(page.getByText("请确认构建")).toBeVisible();
      expect(await attempt(code)).toBe(401);
      const saved = (await context.cookies(`${url}/`)).find(
        (c) => c.name === "muster",
      );
      expect(saved?.httpOnly).toBeTruthy();
      expect(saved?.sameSite).toBe("Strict");
      expect(saved?.expires).toBeGreaterThan(Date.now() / 1000 + 86400 * 179);
      await page.reload();
      await expect(button("领取")).toBeVisible();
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
      await page.emulateMedia({ reducedMotion: "reduce" });
      const theme = page.getByRole("switch", { name: "深色主题" });
      await theme.click();
      await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
      await page.screenshot({ path: info.outputPath("light.png") });
      await theme.click();
      await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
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
      await expect(button("进入工作区")).toBeVisible();
      expect((await page.request.get(`${url}/api/v1/me`)).status()).toBe(401);
      const locked = admin("web-key", "Sakura");
      for (let i = 0; i < 5; i++)
        expect(await attempt(locked, "000000")).toBe(401);
      expect(await attempt(locked)).toBe(401);
      await bind(admin("web-key", "Sakura"));
      await expect(button("领取")).toBeVisible();
      await page.setViewportSize({ width: 360, height: 780 });
      await page.emulateMedia({ reducedMotion: "reduce" });
      await page.screenshot({ path: info.outputPath("mobile.png") });
      await button("领取").click();
      await button("提交结果").click();
      await page.getByLabel("处理说明").fill("已验证");
      const transfer = await page.evaluateHandle(() => {
        const data = new DataTransfer();
        data.items.add(new File(["ok"], "结果.txt", { type: "text/plain" }));
        return data;
      });
      await page.locator("dialog").dispatchEvent("dragover", { dataTransfer: transfer });
      await expect(page.getByText("松开添加附件")).toBeVisible();
      await page.locator("dialog").dispatchEvent("drop", { dataTransfer: transfer });
      await expect(page.locator("dialog .attachment")).toContainText("结果.txt");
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
      const manifest=await page.locator("link[rel=manifest]").getAttribute("href");
      const manifestUrl=new URL(manifest!,page.url());
      const appManifest=await (await page.request.get(manifestUrl.href)).json();
      expect(new URL(appManifest.start_url,manifestUrl).href).toBe(`${url}/`);
      expect((await page.request.get(new URL(appManifest.icons[0].src,manifestUrl).href)).ok()).toBeTruthy();
      await button("锁定工作区").click();
      await expect(button("解锁工作区")).toBeVisible();
      expect((await page.request.get(`${url}/api/v1/messages`)).status()).toBe(423);
      await page.reload();
      await expect(page.getByLabel("一次性密钥")).toHaveCount(0);
      await page.getByLabel("PIN 码",{exact:true}).fill(pin);
      await button("解锁工作区").click();
      await page.setViewportSize({width:1380,height:860});
      cli("Lin",["policy","on"]);
      cli("Lin",["daemon","--once"]);
      await button("看板").click();
      await expect(page.getByRole("heading",{name:"Sydney Hub"})).toBeVisible();
      await expect(page.locator(".central-node .load-item")).toHaveCount(3);
      await button("编辑设备 Lin").click();
      await page.getByLabel("显示名称").fill("Lab workstation");
      await page.getByLabel("备注").fill("Isolated lab");
      // Places come from the address a computer connects from; nobody picks a city.
      await expect(page.getByLabel("地图城市")).toHaveCount(0);
      await expect(page.getByLabel(/^位置/)).toHaveValue("下次连接后自动定位");
      await button("保存资料").click();
      await expect(page.getByRole("heading",{name:"Lab workstation"})).toBeVisible();
      await expect(page.getByText("台尚未定位")).toBeVisible();
      // A city stored by an earlier version still places the machine.
      expect(await page.evaluate(async()=>{
        const me=await (await fetch("api/v1/me")).json();
        const d=me.devices.find((v:{member:string})=>v.member==="Lin");
        return (await fetch(`api/v1/devices/${d.id}/profile`,{method:"POST",headers:{"content-type":"application/json","idempotency-key":crypto.randomUUID()},
          body:JSON.stringify({display_name:"Lab workstation",note:"Isolated lab",icon:"auto",city:"tokyo"})})).status;
      })).toBe(200);
      await expect(page.getByText("Isolated lab")).toBeVisible();
      await expect(button("东京 1 台")).toBeVisible();
      await expect(page.locator(".atlas-route")).toHaveCount(1);
      await page.screenshot({path:info.outputPath("fleet.png")});
      await button("查看 Sydney Hub 详情").click();
      await expect(page.getByRole("img",{name:"CPU 和内存使用率趋势"})).toBeVisible();
      await button("关闭").click();
      await theme.click();
      await page.screenshot({path:info.outputPath("fleet-light.png")});
      await page.setViewportSize({width:360,height:780});
      expect(await page.evaluate(()=>document.documentElement.scrollWidth)).toBeLessThanOrEqual(360);
      await page.screenshot({path:info.outputPath("fleet-mobile.png")});
      await button("卡片").click();
      await expect(page.locator(".atlas-panel")).toHaveCount(0);
      await button("地图").click();
      await theme.click();
      await page.setViewportSize({width:1380,height:860});
      await button("文件库").click();
      const drive=page.getByRole("region",{name:"空间网盘"});
      await drive.getByRole("button",{name:"新目录"}).click();
      await page.getByLabel("目录名").fill("Evidence");
      await button("创建目录").click();
      await drive.locator("article").filter({hasText:"Evidence"}).getByRole("button",{name:"打开"}).click();
      await drive.locator('input[type=file]').first().setInputFiles({name:"result.txt",mimeType:"text/plain",buffer:Buffer.from("release evidence")});
      await button("开始 / 继续").click();
      await expect(drive.getByLabel("下载 result.txt")).toBeVisible();
      await drive.getByRole("button",{name:"预览",exact:true}).click();
      await expect(drive.locator("pre")).toHaveText("release evidence");
      await drive.getByRole("button",{name:"网格视图"}).click();
      await page.screenshot({path:info.outputPath("drive.png")});
      await drive.getByRole("button",{name:"关闭预览"}).click();
      if(!prefix) {
        // Keep the TCP lanes independent. Lose one *reply* after the server
        // has stored the block, and pause with other frames in flight.
        let lanes=0,lost=false,replayed=false,acks=0;
        await page.routeWebSocket(/\/drive\/uploads\/[^/]+\/stream$/,socket=>{
          const server=socket.connectToServer();
          let closed=false;
          socket.onClose(()=>{closed=true;void server.close()});
          lanes++;
          server.onMessage(async msg=>{
            if(!lost){lost=true;await socket.close();await server.close();return}
            acks++;
            await new Promise(r=>setTimeout(r,35));
            if(!closed)socket.send(msg);
          });
        });
        page.on("response",res=>{
          if(res.request().method()==="PUT"&&res.url().includes("parallel=true")&&res.ok())replayed=true;
        });
        const file=randomBytes(60*1024*1024+137);
        const path=info.outputPath("sixty.bin");
        writeFileSync(path,file);
        await drive.locator('input[type=file]').first().setInputFiles(path);
        const start=Date.now();
        await button("开始 / 继续").click();
        await expect.poll(()=>acks).toBeGreaterThan(6);
        await expect.poll(()=>replayed).toBeTruthy();
        await expect(drive.locator(".drive-queue")).toContainText("4 路");
        await page.screenshot({path:info.outputPath("upload.png")});
        await button("暂停").click();
        await expect(drive.locator(".drive-queue")).toContainText("已暂停");
        expect(lanes).toBe(4);
        await button("开始 / 继续").click();
        const link=drive.getByLabel("下载 sixty.bin");
        await expect(link).toBeVisible({timeout:20000});
        const stored=await page.request.get(new URL((await link.getAttribute("href"))!,page.url()).href);
        expect(createHash("sha256").update(await stored.body()).digest("hex")).toBe(createHash("sha256").update(file).digest("hex"));
        console.log(`60 MiB loopback, lost ack, pause/resume, download + SHA: ${Date.now()-start} ms`);
      }
      const folder=info.outputPath("fixtures","bundle"), nested=resolve(folder,"nested");
      mkdirSync(nested,{recursive:true});
      writeFileSync(resolve(nested,"note.txt"),"folder transfer");
      await drive.locator("input[webkitdirectory]").setInputFiles(folder);
      await button("开始 / 继续").click();
      await expect(drive.locator(".drive-queue")).toContainText("bundle/nested/note.txt");
      for(const name of ["bundle","nested"]){
        await drive.locator("article").filter({hasText:name}).getByRole("button",{name:"打开"}).click();
      }
      await expect(drive.getByLabel("下载 note.txt")).toBeVisible();
      await page.setViewportSize({width:360,height:780});
      expect(await page.evaluate(()=>document.documentElement.scrollWidth)).toBeLessThanOrEqual(360);
      await page.setViewportSize({width:1380,height:860});
      await button("收件箱").click();
      await page.locator(".spaces button").filter({hasText:"@Lin"}).click();
      const editor=page.getByLabel("发到 @Lin");
      const log=page.locator(".conversation-log");
      const photo=async () => {
        const png=await page.evaluate(()=>{
          const c=document.createElement("canvas");
          c.width=500;c.height=300;
          const ctx=c.getContext("2d")!;
          const gradient=ctx.createLinearGradient(105,0,395,300);
          gradient.addColorStop(0,"#193452");
          gradient.addColorStop(1,"#047675");
          ctx.fillStyle=gradient;
          ctx.fillRect(0,0,c.width,c.height);
          ctx.fillStyle="#ffdf97";
          ctx.beginPath();ctx.arc(266,158,79,0,Math.PI*2);ctx.fill();
          ctx.fillStyle=gradient;
          ctx.beginPath();ctx.arc(300,130,72,0,Math.PI*2);ctx.fill();
          return c.toDataURL().split(",")[1];
        });
        await page.locator("dialog input[type=file]").setInputFiles({
          name:"night.png",mimeType:"image/png",buffer:Buffer.from(png,"base64"),
        });
        await page.getByLabel("缩放头像").press("ArrowRight");
        await page.locator("dialog canvas").press("ArrowLeft");
      };
      await button("更换头像").click();
      await photo();
      await button("关闭").click();
      await expect(page.locator(".profile-photo img")).toHaveCount(0);
      await button("更换头像").click();
      await photo();
      await page.screenshot({path:info.outputPath("avatar.png")});
      await button("保存头像").click();
      const portrait=page.locator(".profile-photo img");
      await expect(portrait).toHaveJSProperty("naturalWidth",160);
      const original=new URL((await portrait.getAttribute("src"))!,page.url()).href;
      await expect(log.locator(".avatar img").first()).toHaveJSProperty("naturalWidth",160);
      const malformed=await page.request.post(`${url}/api/v1/me/avatar`,{
        headers:{origin,"idempotency-key":"invalid-avatar-size"},data:{pixels:"YWJj"}
      });
      expect(malformed.status()).toBe(400);
      const badMember=await page.request.post(`${url}/api/v1/me/avatar`,{
        headers:{origin,"idempotency-key":"invalid-profile-target"},data:{member:"Lin",reset:null}
      });
      expect(badMember.ok()).toBeFalsy();
      const peer=JSON.parse(cli("Lin",["status"]));
      expect(original.endsWith(peer.avatars.Sakura)).toBeTruthy();
      expect(peer.avatars.Lin).toBeUndefined();
      const short=async (text:string)=>{
        await editor.fill(text+"\n\n\n\n");
        await editor.press("Control+Enter");
        await expect(log.getByText(text,{exact:true})).toBeVisible();
      };
      await short("收到，今晚交接。");
      await short("我会再核对一遍附件。");
      const joined=log.locator("article").last();
      await expect(joined).toHaveClass(/joined/);
      expect((await joined.boundingBox())!.height).toBeLessThan(52);
      expect((await log.locator("article").nth(-2).boundingBox())!.height).toBeLessThan(90);
      await expect(joined.getByRole("button",{name:"回复"})).toBeVisible();
      await page.screenshot({path:info.outputPath("inbox.png")});
      await page.setViewportSize({width:360,height:780});
      await theme.click();
      await expect(page.locator("html")).toHaveAttribute("data-theme","light");
      // Verify the actual inherited ink as well as the theme flag on WebKit.
      await expect.poll(()=>joined.locator(".body").evaluate(el=>{
        const ctx=document.createElement("canvas").getContext("2d")!;
        ctx.fillStyle=getComputedStyle(el).color;
        ctx.fillRect(0,0,1,1);
        return ctx.getImageData(0,0,1,1).data[0];
      })).toBeLessThan(80);
      await expect(editor).toBeInViewport();
      await expect(joined).toBeInViewport();
      expect(await page.evaluate(()=>document.documentElement.scrollWidth)).toBeLessThanOrEqual(360);
      await page.screenshot({path:info.outputPath("inbox-mobile.png")});
      await button("个人菜单").click();
      await button("更换头像").click();
      await button("恢复默认").click();
      await button("保存头像").click();
      await expect(portrait).toHaveCount(0);
      expect((await page.request.get(original)).status()).toBe(404);
      await button("个人菜单").click();
      await button("更换头像").click();
      await photo();
      await button("保存头像").click();
      await expect(portrait).toHaveJSProperty("naturalWidth",160);
      const privateImage=new URL((await portrait.getAttribute("src"))!,page.url()).href;
      expect(privateImage).not.toBe(original);
      await button("锁定工作区").click();
      await expect(button("解锁工作区")).toBeVisible();
      expect((await page.request.get(privateImage)).status()).toBe(423);
      await page.getByLabel("PIN 码",{exact:true}).fill(pin);
      await button("解锁工作区").click();
      await expect(portrait).toHaveJSProperty("naturalWidth",160);
      await theme.click();
      await page.setViewportSize({width:1380,height:860});
      await page.locator(".spaces button").filter({hasText:"@Lin"}).click();
      await page.getByLabel("发到 @Lin").fill("inline message");
      await button("发送消息").click();
      await expect(page.getByText("inline message",{exact:true})).toBeVisible();
      await button("待办").click();
      await page.getByLabel("交给谁处理").selectOption("Lin");
      await page.locator('.space-composer input[type=file]').setInputFiles(["batch-a.txt","batch-b.txt"].map(name=>({name,mimeType:"text/plain",buffer:Buffer.from(name)})));
      // Lose the response after the last item commits. Retrying must not duplicate it.
      let posts=0;
      await page.route("**/api/v1/post",async route=>{
        if(++posts===2){await route.fetch();await route.abort("failed");}
        else await route.continue();
      });
      await button("指派待办").click();
      await expect(button("重试未确认项")).toBeVisible();
      await button("重试未确认项").click();
      await expect(page.locator(".composer-files")).toHaveCount(0);
      const batch=JSON.parse(cli("Lin",["files"])).items.filter((m:{file:{name:string}})=>m.file.name.startsWith("batch-"));
      expect(batch).toHaveLength(2);
      expect(batch[0].reply).toBe(batch[1].id);
      expect(batch[1].task.assignee).toBe("Lin");
      await page.screenshot({path:info.outputPath("conversation.png")});
      const id = (await (await page.request.get(`${url}/api/v1/me`)).json())
        .device;
      admin("revoke", String(id));
      await page.reload();
      await expect(button("进入工作区")).toBeVisible();
      admin("add","Guest","--role","restricted","--manager","Lin");
      execFileSync(server,[...args,"set-pin","Guest"],{input:pin+"\n"});
      await bind(admin("web-key","Guest"));
      await expect(page.locator(".spaces button")).toHaveCount(1);
      expect((await page.request.get(privateImage)).status()).toBe(404);
      expect((await (await page.request.get(`${url}/api/v1/me`)).json()).avatars.Sakura).toBeUndefined();
      await expect(page.locator(".spaces")).toContainText("@Lin");
      await expect(page.getByRole("button",{name:"新建项目"})).toHaveCount(0);
      await expect(button("消息查阅")).toHaveCount(0);
      const scoped=await (await page.request.get(`${url}/api/v1/fleet`)).json();
      expect(scoped.host).toBeNull();
      expect(scoped.items.every((v:{last:unknown})=>!v.last)).toBeTruthy();
      expect((await page.request.get(`${url}/api/v1/devices/0/metrics`)).status()).toBe(404);
      expect((await (await page.request.get(`${url}/api/v1/me`)).json()).devices.every((v:{city:string})=>!v.city)).toBeTruthy();
      await expect(page.getByText("inline message")).toHaveCount(0);
      const reader=page.waitForEvent("websocket",ws=>ws.url().endsWith("/api/v1/ws"));
      await page.reload();
      const ws=await reader;
      const traffic:string[]=[];
      ws.on("framereceived",f=>traffic.push(String(f.payload)));
      await expect(page.locator(".spaces")).toContainText("@Lin");
      cli("Lin",["send","--to","Mira","--text","private event"]);
      await page.waitForTimeout(350);
      expect(traffic).not.toContain("workspace");
      cli("Lin",["send","--to","Guest","--text","live box delivery"]);
      await expect.poll(()=>traffic.includes("workspace"),{timeout:4000}).toBeTruthy();
      await expect(page.getByText("live box delivery",{exact:true})).toBeVisible({timeout:5000});
      const guest=(await (await page.request.get(`${url}/api/v1/me`)).json()).device;
      const closed=ws.waitForEvent("close",{timeout:5000});
      admin("revoke",String(guest));
      traffic.length=0;
      cli("Lin",["send","--to","Guest","--text","after device revocation"]);
      await closed;
      expect(traffic).not.toContain("workspace");
      expect((await page.request.get(`${url}/api/v1/me`)).status()).toBe(401);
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
