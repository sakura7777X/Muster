import { lazy, Suspense, useEffect, useState } from "react";
import {
  Activity,
  ArrowDown,
  ArrowUp,
  ArrowUpRight,
  ChevronRight,
  Cpu,
  Database,
  Globe2,
  HardDrive,
  LayoutGrid,
  MapPin,
  MemoryStick,
  Pencil,
  Radio,
  Search,
  ShieldCheck,
} from "lucide-react";
import { remoteText, type Reading as Access } from "./Access";
import { api, bytes, describe, when, type Me } from "./api";
import { DeviceMark } from "./Avatar";
import { ProfileEditor } from "./Dashboard";
import { Modal } from "./Dialogs";
import { type Place, type Spot, spot } from "./places";
import "./fleet.css";

const Atlas = lazy(() => import("./Atlas"));
type Device = Me["devices"][number];
export type Sample = {
  at: number;
  cpu: number;
  mem_used: number;
  mem_total: number;
  disk_free: number;
  disk_total: number | null;
  uptime: number;
  rx: number | null;
  tx: number | null;
};
type Reading = Partial<Access> & {
  id: number;
  connected: boolean;
  readable: boolean;
  last: Sample | null;
};
type Snapshot = {
  at: number;
  host: {
    label: string;
    city: string;
    place?: Place | null;
    sample: Reading;
  } | null;
  items: Reading[];
};
type Node = {
  id: number;
  label: string;
  spot?: Spot;
  online: boolean;
  state: string;
  last?: Sample | null;
  current?: Sample | null;
  device?: Device;
  readable?: boolean;
  access?: Reading;
};

function age(s: number) {
  if (s < 60) return "不足 1 分钟";
  if (s < 3600) return `${Math.floor(s / 60)} 分钟`;
  if (s < 86400)
    return `${Math.floor(s / 3600)} 小时 ${Math.floor((s % 3600) / 60)} 分`;
  return `${Math.floor(s / 86400)} 天 ${Math.floor((s % 86400) / 3600)} 小时`;
}
const rate = (n: number | null) => (n == null ? "—" : `${bytes(n)}/s`);
const pct = (n: number, t: number) =>
  t > 0 ? Math.max(0, Math.min(100, Math.round((100 * n) / t))) : null;

function Load({ sample: s }: { sample: Sample }) {
  const mem = pct(s.mem_used, s.mem_total),
    disk = s.disk_total ? pct(s.disk_total - s.disk_free, s.disk_total) : null;
  return (
    <div className="node-load">
      {[
        {
          label: "CPU",
          icon: Cpu,
          value: Math.round(s.cpu),
          text: `${s.cpu.toFixed(1)}%`,
        },
        {
          label: "内存",
          icon: MemoryStick,
          value: mem,
          text: `${bytes(s.mem_used)} / ${bytes(s.mem_total)}`,
        },
        {
          label: "磁盘",
          icon: HardDrive,
          value: disk,
          text: `剩余 ${bytes(s.disk_free)}`,
        },
      ].map(({ label, icon: Icon, value, text }) => (
        <div className="load-item" key={label}>
          <span>
            <Icon />
            {label}
          </span>
          <progress
            max={100}
            value={value ?? 0}
            aria-label={label}
            hidden={value === null}
          />
          <b>{text}</b>
        </div>
      ))}
      <div className="node-net">
        <span title="整台机器的下行速率">
          <ArrowDown />
          {rate(s.rx)}
        </span>
        <span title="整台机器的上行速率">
          <ArrowUp />
          {rate(s.tx)}
        </span>
        <span>开机 {age(s.uptime)}</span>
      </div>
    </div>
  );
}

function useSnapshot() {
  const [data, setData] = useState<Snapshot>();
  const [error, setError] = useState("");
  useEffect(() => {
    let active: AbortController | undefined;
    const load = async () => {
      if (document.hidden || active) return;
      const ac = new AbortController();
      active = ac;
      const timeout = setTimeout(() => ac.abort("timeout"), 12000);
      try {
        const value = await api<Snapshot>(
          "fleet",
          undefined,
          undefined,
          ac.signal,
        );
        if (!ac.signal.aborted) {
          setData(value);
          setError("");
        }
      } catch (err) {
        if (!ac.signal.aborted || ac.signal.reason === "timeout") {
          setData(undefined);
          setError(describe(err));
        }
      } finally {
        clearTimeout(timeout);
        active = undefined;
      }
    };
    load();
    const timer = setInterval(load, 10000);
    document.addEventListener("visibilitychange", load);
    window.addEventListener("muster-change", load);
    return () => {
      clearInterval(timer);
      active?.abort();
      document.removeEventListener("visibilitychange", load);
      window.removeEventListener("muster-change", load);
    };
  }, []);
  return { data, error };
}

function machine(
  d: Device | undefined,
  read: Reading | undefined,
  info: Snapshot | undefined,
  here: boolean,
): Node {
  const last = read?.last;
  const current = last && info && info.at - last.at < 45 ? last : null;
  const online = !!info && (!d || here || !!read?.connected || !!current);
  const state = !info
    ? "待确认"
    : !d
      ? "运行中"
      : online
        ? "在线"
        : d.kind === "web"
          ? "未连接"
          : "离线";
  return {
    device: d,
    id: d?.id ?? 0,
    label: d?.label || info?.host?.label || location.hostname,
    spot: d ? spot(d.place, d.city) : spot(info?.host?.place, info?.host?.city),
    readable: read?.readable,
    access: read,
    online,
    state,
    last,
    current,
  };
}

function NodeCard({
  node: n,
  me,
  edit,
  open,
  revoke,
}: {
  node: Node;
  me: Me;
  edit?: (device: Device) => void;
  open: () => void;
  revoke?: (id: number) => void;
}) {
  const d = n.device;
  const here = d?.id === me.device;
  return (
    <article className={`node-card ${d ? "satin" : "central-node"}`}>
      <header>
        <DeviceMark device={d} />
        <div className="node-id">
          <h3 title={n.label}>{n.label}</h3>
          <small>
            {d
              ? `${d.member} · ${d.kind === "web" ? "浏览器" : here && me.desktop ? "桌面" : "客户端"}`
              : "中心服务器"}
            {here ? " · 本机" : ""}
            {n.spot && ` · ${n.spot.name}`}
          </small>
        </div>
        <span
          className={`node-state ${n.online ? "on" : n.last ? "late" : ""}`}
        >
          <i />
          {n.state}
        </span>
      </header>
      {d?.note && <p className="node-note">{d.note}</p>}
      {n.current ? (
        <Load sample={n.current} />
      ) : (
        <div className="node-empty">
          {!d
            ? "等待服务器首个样本"
            : d.kind === "web"
              ? "浏览器只报告是否在线，不读取系统资源"
              : n.access?.state && !n.access.state.policy.metrics
                ? here && me.desktop
                  ? "本机已关闭资源上报，所以这里没有 CPU、内存和磁盘。可在「访问管理」重新打开。"
                  : "这台设备关闭了资源上报，只显示是否在线"
                : n.last
                  ? n.online
                    ? `资源数据停在 ${when(n.last.at)}，等待下一次上报`
                    : `已离线 · 最后一次资源数据 ${when(n.last.at)}`
                  : !n.readable
                    ? "未获资源查看权限"
                    : n.online
                      ? "已连接，尚未上报资源"
                      : `离线 · 最近使用 ${when(d.seen)}`}
        </div>
      )}
      <footer>
        <small>v{d?.version ?? me.version}</small>
        {d && edit && (
          <button onClick={() => edit(d)} aria-label={`编辑设备 ${n.label}`}>
            <Pencil />
            编辑
          </button>
        )}
        {d &&
          me.desktop &&
          d.kind === "web" &&
          d.member === me.name &&
          revoke && <button onClick={() => revoke(d.id)}>解除绑定</button>}
        {d?.kind !== "web" && (
          <button onClick={open} aria-label={`查看 ${n.label} 详情`}>
            {n.current ? "资源趋势" : "详情"}
            <ChevronRight />
          </button>
        )}
      </footer>
    </article>
  );
}

export function Fleet({
  me,
  overview,
  revoke,
  saved,
  request,
}: {
  me: Me;
  overview?: () => void;
  revoke?: (id: number) => void;
  saved?: () => void;
  request?: (device?: number) => void;
}) {
  const { data, error } = useSnapshot();
  const [q, search] = useState("");
  const [city, pick] = useState("");
  const [map, setMap] = useState(
    () => localStorage.getItem("muster.fleet") !== "grid",
  );
  const [editing, edit] = useState<Device>();
  const [detail, show] = useState<number>();
  const rows = me.devices.map((d) =>
    machine(
      d,
      data?.items.find((r) => r.id === d.id),
      data,
      d.id === me.device,
    ),
  );
  const host = me.owner
    ? machine(undefined, data?.host?.sample, data, false)
    : undefined;
  const nodes = host ? [host, ...rows] : rows;
  const selected = nodes.find((n) => n.id === detail);
  const visible = nodes.filter(
    (n) =>
      (!city || city === n.spot?.key) &&
      [
        n.label,
        n.device?.enrolled_label,
        n.device?.note,
        n.spot?.name,
        n.device?.member,
      ]
        .join(" ")
        .toLowerCase()
        .includes(q.trim().toLowerCase()),
  );
  const connected = nodes.filter((n) => n.online).length;
  const regions = [...new Set(nodes.flatMap((n) => n.spot?.key ?? []))];
  const metrics = nodes.filter((n) => n.current);
  const unplaced = nodes.filter(
    (n) => !n.spot && n.device?.kind !== "web",
  ).length;
  function view(v: boolean) {
    setMap(v);
    pick("");
    localStorage.setItem("muster.fleet", v ? "map" : "grid");
  }
  const board = !!overview || (map && me.owner);
  return (
    <section
      className={`fleet ${overview ? "fleet-preview" : ""}`}
      aria-label="设备看板"
    >
      {!overview && (
        <div className="fleet-title between">
          <div>
            <h1>设备看板</h1>
            <p>
              {data
                ? `${connected} / ${nodes.length} 在线　·　${metrics.length} 台有实时资源`
                : "正在确认连接"}
            </p>
          </div>
          <div className="row">
            {me.owner && (
              <div className="fleet-tabs">
                <button aria-pressed={map} onClick={() => view(true)}>
                  <Globe2 />
                  地图
                </button>
                <button aria-pressed={!map} onClick={() => view(false)}>
                  <LayoutGrid />
                  卡片
                </button>
              </div>
            )}
            <button className="ghost" onClick={() => request?.()}>
              <ShieldCheck />
              访问管理
            </button>
          </div>
        </div>
      )}
      {error && (
        <p role="alert" className="warning">
          无法更新看板 · {error}
        </p>
      )}
      {board && host && (
        <div className="atlas-panel satin">
          <div className="geo-panel">
            <div className="geo-head">
              <span>
                <Radio />
                {overview ? "设备看板" : "节点分布"}
              </span>
              {overview ? (
                <button onClick={overview}>
                  查看全部 <ArrowUpRight />
                </button>
              ) : (
                <small>{regions.length} 个城市</small>
              )}
            </div>
            <Suspense fallback={<div className="atlas" />}>
              <Atlas
                nodes={nodes}
                selected={city}
                pick={overview ? overview : pick}
              />
            </Suspense>
            <div className="geo-key">
              <span>
                <i />
                {data ? `${connected} 台在线` : "连接中"}
              </span>
              {unplaced > 0 && (
                <span title="位置按电脑连接时的公网 IP 自动判断，电脑下次连接后出现在地图上">
                  {unplaced} 台尚未定位
                </span>
              )}
              {!!city && (
                <button onClick={() => pick("")}>
                  {nodes.find((n) => n.spot?.key === city)?.spot?.name} · 清除筛选
                </button>
              )}
            </div>
          </div>
          <NodeCard node={host} me={me} open={() => show(0)} />
        </div>
      )}
      {!overview && (
        <>
          <div className="fleet-tools between">
            <h2>
              <Database />
              {board ? "已登记设备" : "全部节点"}{" "}
              <small>{visible.filter((n) => !board || n.device).length}</small>
            </h2>
            <div className="device-filter control">
              <Search />
              <input
                type="search"
                value={q}
                placeholder="搜索设备、成员或城市"
                onChange={(e) => search(e.target.value)}
              />
            </div>
          </div>
          <div className="fleet-cards">
            {visible
              .filter((n) => !board || n.device)
              .map((n) => (
                <NodeCard
                  key={n.id}
                  me={me}
                  node={n}
                  edit={me.owner ? edit : undefined}
                  open={() => show(n.id)}
                  revoke={revoke}
                />
              ))}
          </div>
          {!visible.some((n) => !board || n.device) && (
            <p className="node-empty">没有匹配的设备</p>
          )}
          {me.owner && (
            <p className="fleet-help">
              <MapPin />
              在设备「编辑」里可以改名称、头像和所在城市；城市只有你能看到。
            </p>
          )}
        </>
      )}
      {editing && (
        <ProfileEditor
          me={me}
          device={editing}
          close={() => edit(undefined)}
          saved={() => {
            edit(undefined);
            saved?.();
          }}
        />
      )}
      {selected && (
        <Modal
          heading={selected.label}
          busy={false}
          close={() => show(undefined)}
        >
          <Detail node={selected} request={request} />
        </Modal>
      )}
    </section>
  );
}

function History({ id }: { id: number }) {
  const [history, set] = useState<Sample[]>([]);
  const [error, fail] = useState("");
  useEffect(() => {
    const ac = new AbortController();
    const load = () =>
      api<{ history: Sample[] }>(
        `devices/${id}/metrics`,
        undefined,
        undefined,
        ac.signal,
      )
        .then((v) => {
          if (!ac.signal.aborted) {
            set(v.history);
            fail("");
          }
        })
        .catch((e) => {
          if (!ac.signal.aborted) {
            set([]);
            fail(describe(e));
          }
        });
    load();
    const timer = setInterval(load, 15000);
    return () => {
      ac.abort();
      clearInterval(timer);
    };
  }, [id]);
  if (!history.length)
    return (
      <p className="node-empty">
        {error || "过去 24 小时还没有资源样本。需在设备本地开启上报。"}
      </p>
    );
  const end = history.at(-1)!.at,
    start = history[0].at;
  const x = (s: Sample) =>
    5 + (390 * (s.at - start)) / Math.max(60, end - start);
  const y = (n: number) => 93 - 0.86 * n;
  return (
    <div className="node-history">
      <h3>
        <Activity />
        最近 24 小时 · {history.length} 个样本
      </h3>
      <svg viewBox="0 0 400 104" role="img" aria-label="CPU 和内存使用率趋势">
        {[0, 25, 50, 75, 100].map((n) => (
          <path key={n} d={`M5 ${y(n)}h390`} stroke="var(--line-strong)" />
        ))}
        {["var(--accent)", "var(--cool)"].map((stroke, i) => {
          const value = (s: Sample) =>
            i ? (100 * s.mem_used) / Math.max(1, s.mem_total) : s.cpu;
          return (
            <g key={stroke}>
              <path
                d={history
                  .map(
                    (s, j) =>
                      `${!j || s.at - history[j - 1].at > 125 ? "M" : "L"}${x(s)} ${y(value(s))}`,
                  )
                  .join("")}
                stroke={stroke}
                strokeWidth="2"
                fill="none"
              />
              <circle
                cx={x(history.at(-1)!)}
                cy={y(value(history.at(-1)!))}
                r="3"
                fill={stroke}
              />
            </g>
          );
        })}
      </svg>
      <div className="between">
        <small>{when(start)}</small>
        <span>CPU</span>
        <span>内存</span>
        <small>{when(end)}</small>
      </div>
    </div>
  );
}

type Proc = { pid: number; name: string; cpu: number; mem: number };
/** A read-only task manager: asked for on demand, never polled in the background. */
function Processes({ id }: { id: number }) {
  const [data, set] = useState<{ at: number; count: number; items: Proc[] }>();
  const [error, fail] = useState("");
  const [rev, again] = useState(0);
  useEffect(() => {
    const ac = new AbortController();
    api<{ at: number; count: number; items: Proc[] }>(
      `devices/${id}/processes`,
      undefined,
      undefined,
      ac.signal,
    )
      .then((v) => {
        if (ac.signal.aborted) return;
        set(v);
        fail("");
      })
      .catch((e) => {
        if (ac.signal.aborted) return;
        set(undefined);
        fail(describe(e));
      });
    return () => ac.abort();
  }, [id, rev]);
  if (error) return <p className="node-empty">{error}</p>;
  if (!data) return <p className="node-empty">正在读取进程列表…</p>;
  return (
    <>
      <div className="between node-note">
        <span>
          共 {data.count} 个进程 · 显示占用最高的 {data.items.length} 个 ·{" "}
          {when(data.at)}
        </span>
        <button className="ghost" onClick={() => again(rev + 1)}>
          刷新
        </button>
      </div>
      <div className="process-scroll">
        <table className="process-list">
          <thead>
            <tr>
              <th>进程</th>
              <th>PID</th>
              <th className="num">CPU</th>
              <th className="num">内存</th>
            </tr>
          </thead>
          <tbody>
            {data.items.map((p) => (
              <tr key={p.pid}>
                <td title={p.name}>{p.name}</td>
                <td>{p.pid}</td>
                <td className="num">{p.cpu.toFixed(1)}%</td>
                <td className="num">{bytes(p.mem)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </>
  );
}

function Detail({
  node: n,
  request,
}: {
  node: Node;
  request?: (device?: number) => void;
}) {
  const [tab, setTab] = useState("load");
  const computer = n.device?.kind === "cli";
  const a = n.access,
    p = a?.state?.policy,
    rights = a?.rights;
  // The same spelling the command line accepts for `muster exec` and `ssh muster-…`.
  const slug = [...n.label]
    .map((c) => (/[\p{L}\p{N}]/u.test(c) ? c.toLowerCase() : "-"))
    .join("");
  return (
    <>
      {computer && (
        <div className="node-tabs" role="tablist">
          {[
            ["load", "资源"],
            ["processes", "进程"],
            ["access", "访问"],
          ].map(([key, label]) => (
            <button
              key={key}
              role="tab"
              aria-selected={tab === key}
              onClick={() => setTab(key)}
            >
              {label}
            </button>
          ))}
        </div>
      )}
      {tab === "load" && (
        <>
          {n.current && <Load sample={n.current} />}
          {n.readable ? (
            <History id={n.id} />
          ) : (
            <p className="node-empty">需要对方批准后才能查看资源。</p>
          )}
          {n.device && (
            <p className="node-note">
              最近使用 {when(n.device.seen)} · {n.device.enrolled_label}
            </p>
          )}
        </>
      )}
      {tab === "processes" && <Processes id={n.id} />}
      {tab === "access" && (
        <div className="node-access">
          <dl>
            <dt>后台服务</dt>
            <dd>
              {a?.linked
                ? `已连接${a.state?.sessions ? ` · ${a.state.sessions} 个会话进行中` : ""}`
                : "未连接：可以离线交接，不能远程访问"}
            </dd>
            <dt>资源上报</dt>
            <dd>{p?.metrics ? "开启" : "关闭"}</dd>
            <dt>共享文件夹</dt>
            <dd>{p?.files ? "开启" : "关闭"}</dd>
            <dt>命令 / SSH</dt>
            <dd>{remoteText[p?.remote ?? "off"]}</dd>
            <dt>我的权限</dt>
            <dd>
              {rights?.control && (p?.remote === "managed" || !rights.request)
                ? "可直接执行命令和 SSH"
                : rights?.request
                  ? p?.remote === "managed"
                    ? "需要主人在「访问管理」批准"
                    : "需要在那台电脑上批准"
                  : "不可执行命令"}
              {rights?.files ? " · 可用共享夹" : ""}
            </dd>
          </dl>
          {(rights?.control || rights?.request) && (
            <p>
              <code>muster exec {slug} -- 命令</code>{" "}
              <code>ssh muster-{slug}</code>
            </p>
          )}
          {rights?.request && !(rights.control && p?.remote === "managed") && (
            <button className="primary" onClick={() => request?.(n.id)}>
              申请访问
            </button>
          )}
        </div>
      )}
    </>
  );
}
