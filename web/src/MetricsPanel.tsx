import { useEffect, useState } from "react";
import { api, bytes, describe, when, type Me } from "./api";
type Grant = {
  id: number;
  device: number;
  requester: string;
  reason: string;
  status: string;
  target: string;
  expires: number;
};
type Point = {
  at: number;
  cpu: number;
  mem_used: number;
  mem_total: number;
  disk_free: number;
  uptime: number;
};
export function MetricsPanel({ me }: { me: Me }) {
  const [id, setId] = useState(
    me.devices.find((d) => d.kind === "cli")?.id ?? 0,
  );
  const [grants, setGrants] = useState<Grant[]>([]);
  const [report, setReport] = useState<{
    last: Point | null;
    history: Point[];
  } | null>(null);
  const [reason, setReason] = useState("");
  const [error, setError] = useState("");
  const [rev, update] = useState(0);
  const device = me.devices.find((d) => d.id === id);
  const canRead =
    !!device &&
    (me.owner ||
      device.member === me.name ||
      grants.some(
        (g) =>
          g.device === id &&
          g.requester === me.name &&
          g.status === "approved" &&
          g.expires > Date.now() / 1000,
      ));
  useEffect(() => {
    const ac = new AbortController();
    const load = () =>
      api<{ items: Grant[] }>("metrics/grants", undefined, undefined, ac.signal)
        .then((v) => {
          if (!ac.signal.aborted) setGrants(v.items);
        })
        .catch((e) => {
          if (!ac.signal.aborted) setError(describe(e));
        });
    load();
    window.addEventListener("muster-change", load);
    const timer = setInterval(load, 15000);
    return () => {
      ac.abort();
      clearInterval(timer);
      window.removeEventListener("muster-change", load);
    };
  }, [rev]);
  useEffect(() => {
    setReport(null);
    if (!id || !canRead) return;
    const ac = new AbortController();
    const load = () =>
      api<{ last: Point | null; history: Point[] }>(
        `devices/${id}/metrics`,
        undefined,
        undefined,
        ac.signal,
      )
        .then((v) => {
          if (!ac.signal.aborted) setReport(v);
        })
        .catch((e) => {
          if (!ac.signal.aborted) {
            setReport(null);
            setError(describe(e));
          }
        });
    load();
    const timer = setInterval(load, 15000);
    return () => {
      ac.abort();
      clearInterval(timer);
    };
  }, [id, canRead, rev]);
  async function act(route: string, body: object = {}) {
    setError("");
    try {
      await api(route, body);
      setReason("");
      update((n) => n + 1);
    } catch (e) {
      setError(describe(e));
    }
  }
  const s = report?.last;
  return (
    <section className="drive satin">
      <h3>设备资源与授权</h3>
      <div className="drive-bar">
        <label>
          探针设备
          <select
            value={id}
            onChange={(e) => {
              setId(+e.target.value);
              setError("");
            }}
          >
            {me.devices
              .filter((d) => d.kind === "cli")
              .map((d) => (
                <option value={d.id} key={d.id}>
                  {d.label}
                </option>
              ))}
          </select>
        </label>
      </div>
      {canRead &&
        (s ? (
          <>
            <p>
              {s.at + 45 > Date.now() / 1000 ? "正在上报" : "上次采样"} ·{" "}
              {when(s.at)} · CPU {s.cpu.toFixed(1)}% · 内存 {bytes(s.mem_used)}{" "}
              / {bytes(s.mem_total)} · 可用磁盘 {bytes(s.disk_free)}
            </p>
            <svg
              role="img"
              aria-label="最近 24 小时 CPU 采样"
              viewBox="0 0 400 36"
              className="metric-line"
            >
              <polyline
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
                points={report.history
                  .map(
                    (p) =>
                      `${400 - ((s.at - p.at) * 400) / 86400},${34 - p.cpu * 0.32}`,
                  )
                  .join(" ")}
              />
            </svg>
          </>
        ) : (
          <p>没有近期采样。设备默认按需连接，不上报不等于故障。</p>
        ))}
      {!canRead && device && !["restricted", "dropzone"].includes(me.role) && (
        <form
          className="drive-bar"
          onSubmit={(e) => {
            e.preventDefault();
            act("metrics/grants", { device: id, minutes: 30, reason });
          }}
        >
          <input
            placeholder="说明查看资源的理由"
            required
            maxLength={200}
            value={reason}
            onChange={(e) => setReason(e.target.value)}
          />
          <button className="ghost">申请只读 30 分钟</button>
        </form>
      )}
      {grants.map((g) => (
        <div className="drive-row" key={g.id}>
          <div>
            <b>
              {g.requester} →{" "}
              {me.devices.find((d) => d.id === g.device)?.label ?? g.target}
            </b>
            <small>
              {g.reason} ·{" "}
              {
                (
                  {
                    pending: "待审批",
                    approved: "已批准",
                    denied: "已拒绝",
                    revoked: "已撤销",
                  } as Record<string, string>
                )[g.status]
              }{" "}
              · {when(g.expires)} 到期
            </small>
          </div>
          {g.target === me.name &&
            (g.status === "pending" ? (
              <>
                <button onClick={() => act(`metrics/grants/${g.id}/approve`)}>
                  批准
                </button>
                <button onClick={() => act(`metrics/grants/${g.id}/deny`)}>
                  拒绝
                </button>
              </>
            ) : (
              g.status === "approved" && (
                <button onClick={() => act(`metrics/grants/${g.id}/revoke`)}>
                  撤销
                </button>
              )
            ))}
        </div>
      ))}
      {error && (
        <p className="warning" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
