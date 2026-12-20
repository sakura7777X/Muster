import { MetricsPanel } from "./MetricsPanel";
import { useState } from "react";
import {
  ArrowUpRight,
  CheckCheck,
  Globe,
  Laptop,
  Mail,
  Monitor,
  Pencil,
  Server,
  Search,
  Smartphone,
  Users,
} from "lucide-react";
import { api, describe, when, type Me } from "./api";
import { Modal } from "./Dialogs";

export function Statistics({
  me,
  unread,
  go,
}: {
  me: Me;
  unread: number;
  go: (loc: { section: "inbox" | "devices"; view?: string }) => void;
}) {
  const browsers = me.devices.filter((d) => d.kind === "web").length;
  return (
    <section className="stats satin" aria-label="工作区概况">
      <button onClick={() => go({ section: "inbox", view: "pending" })}>
        <span>
          <CheckCheck />
          待我处理
          <ArrowUpRight />
        </span>
        <strong>{me.pending}</strong>
        <small>{me.pending ? "含已领取的待办" : "暂无待办"}</small>
      </button>
      <button onClick={() => go({ section: "inbox", view: "unread" })}>
        <span>
          <Mail />
          未读消息
          <ArrowUpRight />
        </span>
        <strong>{unread}</strong>
        <small>
          {unread
            ? `来自 ${me.spaces.filter((s) => s.unread).length} 个空间`
            : "已全部读完"}
        </small>
      </button>
      <button onClick={() => go({ section: "devices" })}>
        <span>
          <Monitor />
          已登记设备
          <ArrowUpRight />
        </span>
        <strong>{me.devices.length}</strong>
        <small>{browsers} 个浏览器</small>
      </button>
      <div>
        <span>
          <Users />
          协作空间
        </span>
        <strong>{me.spaces.length}</strong>
        <small>
          {me.spaces.filter((s) => s.kind === "project").length} 个项目 ·{" "}
          {me.spaces.filter((s) => s.kind === "dm").length} 个私信
        </small>
      </div>
    </section>
  );
}

export function DeviceList({
  me,
  compact = false,
  revoke,
  saved,
}: {
  me: Me;
  compact?: boolean;
  revoke?: (id: number) => void;
  saved?: () => void;
}) {
  const [q, setQ] = useState("");
  const [editing, setEditing] = useState<Me["devices"][number] | null>(null);
  const rows = compact
    ? me.devices.slice(0, 4)
    : me.devices.filter((d) =>
        `${d.member} ${d.enrolled_label} ${d.label} ${d.note}`
          .toLowerCase()
          .includes(q.toLowerCase().trim()),
      );
  return (
    <>
      {!compact && (
        <div className="device-filter control">
          <Search />
          <input
            type="search"
            placeholder="搜索设备或成员"
            value={q}
            onChange={(e) => setQ(e.target.value)}
          />
        </div>
      )}
      <div className={compact ? "compact-list" : "device-grid"}>
        {rows.map((d) => {
          const here = d.id === me.device;
          const Icon =
            { server: Server, phone: Smartphone, laptop: Laptop, globe: Globe }[
              d.icon as "server" | "phone" | "laptop" | "globe"
            ] ??
            (/iPhone|Android/.test(d.enrolled_label)
              ? Smartphone
              : d.kind === "web"
                ? Globe
                : Laptop);
          const canUnbind =
            me.desktop && revoke && d.kind === "web" && d.member === me.name;
          return (
            <article className={compact ? "device" : "device satin"} key={d.id}>
              <span className="stamp raised">
                <Icon />
              </span>
              <div>
                <h3 title={d.label}>{d.label}</h3>
                <small>
                  {d.member} ·{" "}
                  {d.kind === "web"
                    ? "浏览器"
                    : here && me.desktop
                      ? "桌面端"
                      : "客户端"}
                </small>
                {!compact && d.note && <p className="device-note">{d.note}</p>}
              </div>
              {here && <span className="tag">当前</span>}
              {compact ? (
                !here && <time>{when(d.seen)}</time>
              ) : (
                <footer>
                  <span>
                    {d.probe_at && d.probe_at + 45 > Date.now() / 1000
                      ? "● 探针在线"
                      : `最近使用 ${when(d.seen)}`}
                  </span>
                  {me.owner && (
                    <button
                      aria-label={`编辑设备 ${d.label}`}
                      onClick={() => setEditing(d)}
                    >
                      <Pencil size={14} /> 编辑
                    </button>
                  )}
                  {canUnbind ? (
                    <button onClick={() => revoke(d.id)}>解除绑定</button>
                  ) : (
                    <small>v{d.version}</small>
                  )}
                </footer>
              )}
            </article>
          );
        })}
        {!rows.length && <p>没有匹配的设备</p>}
      </div>
      {editing && (
        <ProfileEditor
          device={editing}
          close={() => setEditing(null)}
          saved={() => {
            setEditing(null);
            saved?.();
          }}
        />
      )}
      {!compact && <MetricsPanel me={me} />}
    </>
  );
}

function ProfileEditor({
  device: d,
  close,
  saved,
}: {
  device: Me["devices"][number];
  close: () => void;
  saved: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  return (
    <Modal heading="设备资料" busy={busy} close={close}>
      <form
        onSubmit={async (e) => {
          e.preventDefault();
          const f = new FormData(e.currentTarget);
          setBusy(true);
          setError("");
          try {
            await api(`devices/${d.id}/profile`, Object.fromEntries(f));
            saved();
          } catch (err) {
            setError(describe(err));
          } finally {
            setBusy(false);
          }
        }}
      >
        <fieldset disabled={busy}>
          <p>
            登记名：{d.enrolled_label} · 属于 {d.member}
            。资料仅对能看见此设备的成员展示。
          </p>
          <label>
            显示名称
            <input
              name="display_name"
              maxLength={64}
              defaultValue={d.label === d.enrolled_label ? "" : d.label}
              placeholder={d.enrolled_label}
            />
          </label>
          <label>
            备注
            <input
              name="note"
              maxLength={200}
              defaultValue={d.note}
              placeholder="例如：悉尼构建机"
            />
          </label>
          <label>
            设备图标
            <select name="icon" defaultValue={d.icon}>
              {Object.entries({
                auto: "自动识别",
                server: "服务器",
                laptop: "电脑",
                phone: "手机",
                globe: "浏览器",
              }).map(([k, v]) => (
                <option key={k} value={k}>
                  {v}
                </option>
              ))}
            </select>
          </label>
          {error && (
            <p role="alert" className="error">
              {error}
            </p>
          )}
          <button className="primary">{busy ? "保存中…" : "保存资料"}</button>
        </fieldset>
      </form>
    </Modal>
  );
}

export function EmptyArt() {
  return (
    <svg className="empty-art" viewBox="0 0 202 118" aria-hidden>
      <defs>
        <linearGradient id="paper" x2="0" y2="1">
          <stop stopColor="var(--metal-hi)" />
          <stop offset="1" stopColor="var(--metal-lo)" />
        </linearGradient>
        <linearGradient id="tray" x2="0.15" y2="1">
          <stop stopColor="var(--raised-hi)" />
          <stop offset="1" stopColor="var(--satin-lo)" />
        </linearGradient>
      </defs>
      <g
        fill="none"
        stroke="var(--line-strong)"
        strokeDasharray="1 4"
        strokeLinecap="round"
      >
        <ellipse cx="101" cy="84" rx="95" ry="25" />
        <ellipse cx="101" cy="84" rx="76" ry="19" />
      </g>
      <g
        transform="rotate(-10 98 52)"
        stroke="var(--line-strong)"
        fill="url(#tray)"
      >
        <rect width="68" height="55" x="63" y="20" rx="7" />
      </g>
      <rect
        width="65"
        height="59"
        x="72"
        y="13"
        rx="7"
        fill="url(#paper)"
        transform="rotate(6 103 43)"
        stroke="var(--metal-edge)"
      />
      <path
        d="M87 28l35 4m-36 6 25 3"
        stroke="var(--metal-fg)"
        opacity=".45"
        strokeWidth="3"
        strokeLinecap="round"
      />
      <path
        d="M53 68l14-23v16h67V45l15 23v19a6 6 0 0 1-6 6H59a6 6 0 0 1-6-6z"
        fill="var(--surface-1)"
        stroke="var(--line-strong)"
      />
      <path
        d="M53 66h32l6 9h20l6-9h32v21q0 7-7 7H60q-7 0-7-7z"
        fill="url(#tray)"
        stroke="var(--line-strong)"
      />
      <path
        d="M54 67h31l6 9h20l6-9h31"
        fill="none"
        stroke="var(--sheen)"
        strokeWidth="2"
      />
    </svg>
  );
}
