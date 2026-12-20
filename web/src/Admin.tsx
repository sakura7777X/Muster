import { useEffect, useState } from "react";
import { PackageCheck, ShieldAlert } from "lucide-react";
import { api, bytes, describe, when, type Me } from "./api";

type Overview = {
  bans: {
    ips: { ip: string; reason: string; created: number }[];
    browsers: { id: number; member: string; label: string; ip: string }[];
  };
  releases: {
    platform: string;
    artifact: string;
    sequence: number;
    version: string;
    size: number;
    added: number;
  }[];
  rollouts: {
    sequence: number;
    role: string | null;
    device: number | null;
    actor: string;
    at: number;
  }[];
};
const roles: Record<string, string> = {
  owner: "主人",
  chief: "主 Agent",
  agent: "标准成员",
  restricted: "受限设备",
  dropzone: "中转机",
};

/** Owner and chief only: reopen banned addresses and point machines at releases. */
export function Admin({ me, fail }: { me: Me; fail: (e: string) => void }) {
  const [data, setData] = useState<Overview>();
  const [rev, bump] = useState(0);
  const [role, setRole] = useState("");
  useEffect(() => {
    const ac = new AbortController();
    api<Overview>("admin/overview", undefined, undefined, ac.signal)
      .then((v) => !ac.signal.aborted && setData(v))
      .catch((e) => !ac.signal.aborted && fail(describe(e)));
    const timer = setInterval(() => bump((n) => n + 1), 30000);
    return () => {
      ac.abort();
      clearInterval(timer);
    };
  }, [rev, fail]);
  const act = (action: string, body: object) =>
    api(`admin/${action}`, body)
      .then(() => bump((n) => n + 1))
      .catch((e) => fail(describe(e)));
  if (!data) return null;
  const versions = [...new Set(data.releases.map((r) => r.sequence))];
  const banned = data.bans.ips.length + data.bans.browsers.length;
  return (
    <div className="access-grid admin">
      <section className="access-card satin" aria-label="登录封禁">
        <header className="between">
          <h2>
            <ShieldAlert />
            登录封禁<small>{banned}</small>
          </h2>
        </header>
        {data.bans.ips.map((b) => (
          <div className="access-row" key={b.ip}>
            <div>
              <b>{b.ip}</b>
              <small>连续输错 5 次 · {when(b.created)} 起封禁</small>
            </div>
            <button
              className="ghost"
              onClick={() => act("unban", { ip: b.ip })}
            >
              解封
            </button>
          </div>
        ))}
        {data.bans.browsers.map((b) => (
          <div className="access-row" key={b.id}>
            <div>
              <b>
                {b.member} · {b.label}
              </b>
              <small>浏览器已锁定{b.ip && ` · 绑定于 ${b.ip}`}</small>
            </div>
            <button
              className="ghost"
              onClick={() => act("unban", { device: b.id })}
            >
              解锁
            </button>
          </div>
        ))}
        {!banned && (
          <p className="access-empty">
            没有被封禁的来源。网页登录连续输错 5 次会封禁该 IP
            和浏览器，直到在这里解封。
          </p>
        )}
      </section>
      <section className="access-card satin" aria-label="版本推送">
        <header className="between">
          <h2>
            <PackageCheck />
            版本推送<small>{versions.length}</small>
          </h2>
        </header>
        {versions.map((sequence) => {
          const items = data.releases.filter((r) => r.sequence === sequence);
          const pushed = data.rollouts.filter((r) => r.sequence === sequence);
          return (
            <div className="access-row" key={sequence}>
              <div>
                <b>
                  v{items[0].version} <small>#{sequence}</small>
                </b>
                <small>
                  {items
                    .map(
                      (r) =>
                        `${r.platform}${r.artifact === "desktop" ? " 桌面" : ""} ${bytes(r.size)}`,
                    )
                    .join(" · ")}
                </small>
                <small>
                  {pushed.length
                    ? `已推送：${pushed.map((r) => (r.device ? `设备 ${r.device}` : r.role ? roles[r.role] : "全部")).join("、")}`
                    : "尚未推送"}
                </small>
              </div>
              <div className="row">
                <select
                  aria-label="推送范围"
                  value={role}
                  onChange={(e) => setRole(e.target.value)}
                >
                  <option value="">全部设备</option>
                  {Object.entries(roles).map(([k, v]) => (
                    <option key={k} value={k}>
                      仅{v}
                    </option>
                  ))}
                </select>
                <button
                  className="ghost"
                  onClick={() =>
                    act("rollout", { sequence, ...(role ? { role } : {}) })
                  }
                >
                  推送
                </button>
              </div>
            </div>
          );
        })}
        <p className="access-foot">
          {versions.length
            ? "后台服务在空闲时自动安装并重启，连不上工作区会自动回退。"
            : "服务器上还没有托管的签名版本。"}
          主人的电脑只提示，由{me.owner ? "你" : "主人"}在本机确认后才安装。
        </p>
      </section>
    </div>
  );
}
