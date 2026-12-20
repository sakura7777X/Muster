import { useEffect, useState, type ReactNode } from "react";
import {
  Check,
  Clock,
  FolderSync,
  Gauge,
  History,
  KeyRound,
  Laptop,
  Plug,
  ShieldCheck,
  ShieldOff,
  TerminalSquare,
  X,
} from "lucide-react";
import { api, describe, when, type Me } from "./api";
import { Admin } from "./Admin";
import "./access.css";

declare global {
  interface Window {
    musterDesktop?: { version: string; platform: string; device: number };
  }
}
export type Policy = {
  metrics: boolean;
  files: boolean;
  remote: "off" | "approve" | "managed";
};
export type Reading = {
  id: number;
  linked: boolean;
  state: { policy: Policy; managed: boolean; sessions: number } | null;
  rights: { view: boolean; files: boolean; control: boolean; request: boolean };
};
type Local = {
  device: number;
  policy: Policy & { members: number; folder: string | null };
  service: boolean;
  trusted: boolean;
};
type Grant = {
  id: number;
  requester: string;
  from: number;
  from_label: string;
  key: string;
  device: number;
  device_label: string;
  incoming: boolean;
  /** This member may decide the request: its own machine, or one it administers. */
  steward: boolean;
  target: string;
  scope: string;
  reason: string;
  seconds: number;
  status: "pending" | "approved" | "denied" | "revoked";
  created: number;
  expires: number;
};
type Session = {
  id: string;
  requester: string;
  from_label: string;
  device_label: string;
  incoming: boolean;
  target: string;
  kind: string;
  basis: string;
  summary: string;
  started: number;
  ended: number | null;
  outcome: string;
};
type Overview = { at: number; grants: Grant[]; sessions: Session[] };

export const scopes: Record<string, [string, string]> = {
  view: ["查看资源与进程", "只读：负载曲线和进程列表"],
  files: ["共享文件夹", "读取和放入文件，不会覆盖已有文件"],
  exec: ["命令与终端", "执行命令、打开交互终端"],
  ssh: ["SSH 登录", "ssh、scp 和 VS Code Remote-SSH"],
  full: ["完全访问", "命令、终端、SSH 与共享文件夹"],
};
const kinds: Record<string, string> = {
  ps: "查看进程",
  exec: "执行命令",
  shell: "终端",
  tcp: "SSH 隧道",
  ls: "浏览共享夹",
  get: "取回文件",
  put: "放入文件",
};
const outcomes: Record<string, string> = {
  closed: "已结束",
  expired: "授权到期，已断开",
  revoked: "已被切断",
  offline: "设备不在线",
  no_answer: "设备未应答",
  remote_off: "被本机开关拒绝",
  files_off: "共享夹未开启",
  sharing_off: "未开启资源上报",
  local_approval_required: "本机没有这项批准",
  bad_signature: "签名不符，已拒绝",
  server_restart: "服务重启，已断开",
};
export const remoteText = {
  off: "关闭",
  approve: "逐次批准",
  managed: "托管（无人值守）",
};
const send = (message: object) =>
  window.ipc?.postMessage(
    JSON.stringify({
      ...message,
      theme: document.documentElement.dataset.theme,
    }),
  );
const minutes = (s: number) =>
  s >= 3600 ? `${Math.round(s / 360) / 10} 小时` : `${Math.round(s / 60)} 分钟`;

/** The machine's own switches, readable and writable only inside the desktop app. */
export function useLocal() {
  const [local, set] = useState<Local>();
  useEffect(() => {
    if (!window.musterDesktop) return;
    const update = (e: Event) => set((e as CustomEvent<Local>).detail);
    window.addEventListener("muster-local", update);
    send({ local: "read" });
    return () => window.removeEventListener("muster-local", update);
  }, []);
  return local;
}

function Card({
  icon: Icon,
  title,
  count,
  children,
  action,
}: {
  icon: typeof Gauge;
  title: string;
  count?: number;
  children: ReactNode;
  action?: ReactNode;
}) {
  return (
    <section className="access-card satin" aria-label={title}>
      <header className="between">
        <h2>
          <Icon />
          {title}
          {count !== undefined && <small>{count}</small>}
        </h2>
        {action}
      </header>
      {children}
    </section>
  );
}

function Switch({
  icon: Icon,
  label,
  hint,
  on,
  set,
}: {
  icon: typeof Gauge;
  label: string;
  hint: string;
  on: boolean;
  set?: (on: boolean) => void;
}) {
  return (
    <div className="access-switch">
      <Icon />
      <div>
        <b>{label}</b>
        <small>{hint}</small>
      </div>
      <button
        role="switch"
        aria-checked={on}
        aria-label={label}
        disabled={!set}
        onClick={() => set?.(!on)}
      >
        <i />
      </button>
    </div>
  );
}

/** Destructive actions take a second, deliberate click instead of a browser dialog. */
function Confirm({
  label,
  sure,
  act,
  icon: Icon,
}: {
  label: string;
  sure: string;
  act: () => void;
  icon: typeof Gauge;
}) {
  const [armed, arm] = useState(false);
  useEffect(() => {
    if (!armed) return;
    const timer = setTimeout(() => arm(false), 4000);
    return () => clearTimeout(timer);
  }, [armed]);
  return (
    <button
      className={`ghost danger ${armed ? "armed" : ""}`}
      onClick={() => {
        if (armed) act();
        arm(!armed);
      }}
    >
      <Icon />
      {armed ? sure : label}
    </button>
  );
}

function RequestForm({
  me,
  fleet,
  preset,
  done,
}: {
  me: Me;
  fleet: Reading[];
  preset?: number;
  done: (error?: string) => void;
}) {
  const reading = (id?: number) => fleet.find((r) => r.id === id);
  // Machines this member already reaches directly need no request.
  const targets = me.devices.filter((d) => {
    const r = reading(d.id);
    return (
      r?.rights.request &&
      !(r.rights.control && r.state?.policy.remote === "managed")
    );
  });
  const mine = me.devices.filter(
    (d) => d.kind === "cli" && d.member === me.name,
  );
  const [device, setDevice] = useState(preset ?? 0);
  const [scope, setScope] = useState("exec");
  const [span, setSpan] = useState(60);
  const [reason, setReason] = useState("");
  const [from, setFrom] = useState(
    window.musterDesktop?.device ?? mine[0]?.id ?? 0,
  );
  const [busy, setBusy] = useState(false);
  const target = targets.find((d) => d.id === device) ?? targets[0];
  if (!targets.length)
    return (
      <p className="access-empty">
        没有需要申请的电脑：你能直接访问的电脑不必申请。
      </p>
    );
  const needsComputer = scope !== "view" && !mine.length;
  const mode = reading(target.id)?.state?.policy.remote ?? "off";
  return (
    <form
      className="access-form"
      onSubmit={(e) => {
        e.preventDefault();
        setBusy(true);
        api("access/grants", {
          device: target.id,
          scope,
          reason,
          minutes: span,
          ...(scope === "view" ? {} : { from }),
        })
          .then(() => {
            setReason("");
            done();
          })
          .catch((err) => done(describe(err)))
          .finally(() => setBusy(false));
      }}
    >
      <label>
        访问哪台电脑
        <select value={target.id} onChange={(e) => setDevice(+e.target.value)}>
          {targets.map((d) => (
            <option key={d.id} value={d.id}>
              {d.label} · {d.member}
            </option>
          ))}
        </select>
      </label>
      <label>
        需要做什么
        <select value={scope} onChange={(e) => setScope(e.target.value)}>
          {Object.entries(scopes).map(([k, [name]]) => (
            <option key={k} value={k}>
              {name}
            </option>
          ))}
        </select>
      </label>
      <label>
        时长
        <select value={span} onChange={(e) => setSpan(+e.target.value)}>
          {[30, 60, 240, 720, 1440].map((m) => (
            <option key={m} value={m}>
              {minutes(m * 60)}
            </option>
          ))}
        </select>
      </label>
      {scope !== "view" && mine.length > 0 && (
        <label>
          从哪台电脑发起
          <select value={from} onChange={(e) => setFrom(+e.target.value)}>
            {mine.map((d) => (
              <option key={d.id} value={d.id}>
                {d.label}
              </option>
            ))}
          </select>
        </label>
      )}
      <label className="wide">
        事由
        <input
          value={reason}
          maxLength={200}
          required
          placeholder="例如：排查构建环境"
          onChange={(e) => setReason(e.target.value)}
        />
      </label>
      <p className="wide">
        {needsComputer
          ? "命令、终端和 SSH 由一台已登记的电脑签名发起；请先登记电脑。"
          : `${scopes[scope][1]}。${
              !reading(target.id)?.linked
                ? "这台电脑的后台服务没有连接，暂时无法访问。"
                : mode === "managed"
                  ? "这台电脑是托管的，不需要有人在它旁边：由主人在「访问管理」或管理员在服务器上批准，到期自动断开。"
                  : mode === "approve"
                    ? `需要 ${target.member} 在那台电脑上批准，到期自动断开。`
                    : "这台电脑还没有打开远程访问，对方打开并批准后才生效。"
            }`}
      </p>
      <button className="primary" disabled={busy || needsComputer}>
        提交申请
      </button>
    </form>
  );
}

function who(g: { requester: string; from_label: string }) {
  // Sessions opened on the server itself have no member behind them.
  if (g.requester === "@server")
    return g.from_label === "Server" ? "服务器" : `服务器 · ${g.from_label}`;
  return `${g.requester} · ${g.from_label}`;
}

export function Access({ me, preset }: { me: Me; preset?: number }) {
  const local = useLocal();
  const here = window.musterDesktop?.device;
  const [data, setData] = useState<Overview>();
  const [fleet, setFleet] = useState<Reading[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(0);
  const [asking, ask] = useState(preset !== undefined);
  const [rev, bump] = useState(0);
  const reload = () => bump((n) => n + 1);
  useEffect(() => {
    const ac = new AbortController();
    const load = () =>
      Promise.all([
        api<Overview>("access", undefined, undefined, ac.signal),
        api<{ items: Reading[] }>("fleet", undefined, undefined, ac.signal),
      ])
        .then(([access, f]) => {
          if (ac.signal.aborted) return;
          setData(access);
          setFleet(f.items);
        })
        .catch((e) => {
          if (!ac.signal.aborted) setError(describe(e));
        });
    load();
    window.addEventListener("muster-change", load);
    const timer = setInterval(load, 20000);
    return () => {
      ac.abort();
      clearInterval(timer);
      window.removeEventListener("muster-change", load);
    };
  }, [rev]);
  // The desktop shell asks the owner in a native dialog, signs, and reports back.
  useEffect(() => {
    const signed = (e: Event) => {
      const d = (
        e as CustomEvent<{
          id: number;
          expires?: number;
          signature?: string;
          error?: string;
          declined?: boolean;
        }>
      ).detail;
      setBusy(0);
      if (d.declined) return;
      if (d.error) return setError(d.error);
      api(`access/grants/${d.id}/approve`, {
        expires: d.expires,
        signature: d.signature,
      })
        .then(reload)
        .catch((err) => setError(describe(err)));
    };
    window.addEventListener("muster-approved", signed);
    return () => window.removeEventListener("muster-approved", signed);
  }, []);
  const decide = (id: number, op: string) =>
    api(`access/grants/${id}/${op}`, {})
      .then(reload)
      .catch((e) => setError(describe(e)));
  const approve = (g: Grant) => {
    setError("");
    if (g.device !== here) return decide(g.id, "approve");
    setBusy(g.id);
    send({ local: "approve", id: g.id });
  };
  const revoke = (g: Grant) => {
    if (g.device === here) send({ local: "forget", id: g.id });
    decide(g.id, "revoke");
  };
  const cutoff = () => {
    send({ local: "cutoff" });
    api("access/cutoff", {})
      .then(reload)
      .catch((e) => setError(describe(e)));
  };
  const live = (g: Grant) => !!data && g.expires > data.at;
  const grants = data?.grants ?? [];
  const waiting = grants.filter(
    (g) =>
      (g.incoming || g.steward) &&
      g.requester !== me.name &&
      g.status === "pending" &&
      live(g),
  );
  const asked = grants.filter(
    (g) => g.requester === me.name && g.status === "pending" && live(g),
  );
  const active = grants.filter((g) => g.status === "approved" && live(g));
  const mine = me.devices.filter(
    (d) => d.kind === "cli" && d.member === me.name,
  );
  const reported = (id: number) => fleet.find((r) => r.id === id);
  const thisDevice = me.devices.find((d) => d.id === here);
  return (
    <section className="access" aria-label="访问管理">
      <div className="between access-title">
        <div>
          <h1>访问管理</h1>
          <p>
            Agent 的电脑默认托管：服务器可以直接操作，其他成员的申请在这里或服务器上批准。个人电脑由本机开关和本机批准决定。
          </p>
        </div>
        {mine.length > 0 && (
          <Confirm
            icon={ShieldOff}
            label="撤销全部授权"
            sure="确认：撤销并切断所有连接"
            act={cutoff}
          />
        )}
      </div>
      {error && (
        <p role="alert" className="warning">
          {error}
          <button aria-label="收起" onClick={() => setError("")}>
            <X />
          </button>
        </p>
      )}
      <div className="access-grid">
        <div>
          {local ? (
            <Card
              icon={Laptop}
              title={`本机 · ${thisDevice?.label ?? "这台电脑"}`}
              action={
                <span className={`access-state ${local.service ? "on" : ""}`}>
                  <i />
                  {local.service ? "后台服务运行中" : "后台服务未运行"}
                </span>
              }
            >
              <Switch
                icon={Gauge}
                label="允许上报设备资源"
                hint="CPU、内存、磁盘、网速和进程摘要。关闭后看板只显示是否在线。"
                on={local.policy.metrics}
                set={(value) => send({ local: "set", key: "metrics", value })}
              />
              <Switch
                icon={FolderSync}
                label="允许成员读写本机共享夹"
                hint={`仅限共享文件夹「${local.policy.folder ?? "Muster"}」${local.policy.members ? `，且只对 ${local.policy.members} 位指定成员开放` : ""}。其他位置不会被访问。`}
                on={local.policy.files}
                set={(value) => send({ local: "set", key: "files", value })}
              />
              <Switch
                icon={TerminalSquare}
                label="允许其他设备申请访问本机"
                hint="命令、终端和 SSH。默认关闭。"
                on={local.policy.remote !== "off"}
                set={(value) => send({ local: "set", key: "remote", value })}
              />
              {local.policy.remote !== "off" && (
                <div
                  className="access-mode"
                  role="radiogroup"
                  aria-label="批准方式"
                >
                  {(
                    [
                      [
                        "approve",
                        "逐次批准",
                        "有人使用的电脑：每次访问都在本机确认",
                      ],
                      [
                        "managed",
                        "托管",
                        "Agent 的云电脑：服务器直接操作，其他成员的申请由工作区批准",
                      ],
                    ] as const
                  ).map(([value, name, hint]) => (
                    <button
                      key={value}
                      role="radio"
                      aria-checked={local.policy.remote === value}
                      onClick={() =>
                        local.policy.remote !== value &&
                        send({ local: "set", key: "remote", value })
                      }
                    >
                      <b>{name}</b>
                      <small>{hint}</small>
                    </button>
                  ))}
                </div>
              )}
              <p className="access-foot">
                这些开关只保存在这台电脑上，服务器和其他成员都无法更改。打开时需要在本机确认。
              </p>
            </Card>
          ) : (
            <Card icon={Laptop} title="我的电脑" count={mine.length}>
              {mine.map((d) => {
                const r = reported(d.id);
                const p = r?.state?.policy;
                return (
                  <div className="access-row" key={d.id}>
                    <div>
                      <b>{d.label}</b>
                      <small>
                        {!r?.linked
                          ? "后台服务未连接：无法被访问"
                          : `资源上报${p?.metrics ? "开" : "关"} · 共享夹${p?.files ? "开" : "关"} · 远程访问${remoteText[p?.remote ?? "off"]}`}
                      </small>
                    </div>
                    <span className={`access-state ${r?.linked ? "on" : ""}`}>
                      <i />
                      {r?.linked ? "已连接" : "未连接"}
                    </span>
                  </div>
                );
              })}
              <p className="access-foot">
                {mine.length
                  ? "开关只能在电脑本机更改：桌面端的这个页面、系统托盘，或命令行 muster policy。"
                  : "你还没有登记电脑。浏览器只能查看和撤销授权。"}
              </p>
            </Card>
          )}
          <Card
            icon={KeyRound}
            title="申请访问其他电脑"
            action={
              <button className="ghost" onClick={() => ask(!asking)}>
                {asking ? "收起" : "新申请"}
              </button>
            }
          >
            {asking ? (
              <RequestForm
                me={me}
                fleet={fleet}
                preset={preset}
                done={(e) => {
                  setError(e ?? "");
                  if (!e) ask(false);
                  reload();
                }}
              />
            ) : (
              <p className="access-empty">
                需要临时操作别人的电脑时在这里申请。你能直接访问的电脑不用申请。
              </p>
            )}
          </Card>
        </div>
        <div>
          <Card icon={ShieldCheck} title="待我批准" count={waiting.length}>
            {waiting.map((g) => {
              const onDevice = g.device === here;
              const unattended =
                reported(g.device)?.state?.policy.remote === "managed";
              return (
                <div className="access-request" key={g.id}>
                  <b>
                    {who(g)} 申请「{scopes[g.scope][0]}」
                  </b>
                  <small>
                    {g.incoming ? "" : `${g.target} 的 `}
                    {g.device_label} · {minutes(g.seconds)} · {when(g.created)}
                  </small>
                  <p>{g.reason}</p>
                  <div className="row">
                    {onDevice ||
                    unattended ||
                    (g.incoming && g.scope === "view") ? (
                      <button
                        className="primary"
                        disabled={busy === g.id}
                        onClick={() => approve(g)}
                      >
                        <Check />
                        {busy === g.id ? "等待本机确认" : "批准"}
                      </button>
                    ) : (
                      <small className="access-hint">
                        需在「{g.device_label}」上批准：桌面端此页面，或运行
                        <code>muster access approve {g.id}</code>
                      </small>
                    )}
                    <button
                      className="ghost"
                      onClick={() => decide(g.id, "deny")}
                    >
                      拒绝
                    </button>
                  </div>
                </div>
              );
            })}
            {!waiting.length && (
              <p className="access-empty">暂无待审批的请求</p>
            )}
          </Card>
          <Card icon={Plug} title="当前有效授权" count={active.length}>
            {active.map((g) => (
              <div className="access-row" key={g.id}>
                <div>
                  <b>
                    {g.requester === me.name
                      ? `我已获准「${scopes[g.scope][0]}」· ${g.target} 的 ${g.device_label}`
                      : `${who(g)} 已获准「${scopes[g.scope][0]}」· ${g.incoming ? "" : `${g.target} 的 `}${g.device_label}`}
                  </b>
                  <small>
                    <Clock />至 {when(g.expires)} · {g.reason}
                  </small>
                </div>
                <button className="ghost" onClick={() => revoke(g)}>
                  {g.requester === me.name ? "放弃" : "撤销"}
                </button>
              </div>
            ))}
            {asked.map((g) => (
              <div className="access-row pending" key={g.id}>
                <div>
                  <b>
                    等待 {g.target} 批准「{scopes[g.scope][0]}」·{" "}
                    {g.device_label}
                  </b>
                  <small>
                    {minutes(g.seconds)} · 提交于 {when(g.created)}
                  </small>
                </div>
                <button className="ghost" onClick={() => revoke(g)}>
                  撤回
                </button>
              </div>
            ))}
            {!active.length && !asked.length && (
              <p className="access-empty">没有生效中的授权</p>
            )}
          </Card>
          <Card
            icon={History}
            title="访问记录"
            count={data?.sessions.length ?? 0}
          >
            <div className="access-log">
              {data?.sessions.map((s) => (
                <div key={s.id} className={s.ended ? "" : "live"}>
                  <time>{when(s.started)}</time>
                  <span>
                    <b>{kinds[s.kind] ?? s.kind}</b>
                    {s.requester === me.name ? "我" : who(s)} → {s.target} ·{" "}
                    {s.device_label}
                    {s.summary && <code title={s.summary}>{s.summary}</code>}
                  </span>
                  <em>
                    {!s.ended ? "进行中" : (outcomes[s.outcome] ?? "已拒绝")}
                    {s.basis === "grant" ? " · 经批准" : ""}
                  </em>
                </div>
              ))}
            </div>
            {!data?.sessions.length && (
              <p className="access-empty">
                还没有访问记录。每一次命令、终端、SSH 和文件访问都会记在这里。
              </p>
            )}
          </Card>
        </div>
      </div>
      {(me.owner || me.role === "chief") && <Admin me={me} fail={setError} />}
      <p className="access-foot">
        <TerminalSquare />
        命令行：
        <code>muster exec 设备名 -- 命令</code>
        <code>muster shell 设备名</code>
        <code>ssh muster-设备名</code>
        <code>muster ps 设备名</code>
      </p>
    </section>
  );
}
