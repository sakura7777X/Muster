import { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import {
  Archive,
  ArrowLeft,
  ArrowUpRight,
  KeyRound,
  Camera,
  HardDrive,
  CircleCheck,
  MessagesSquare,
  CheckCheck,
  ChevronRight,
  CirclePlus,
  CloudOff,
  Files,
  FolderPlus,
  Globe,
  Inbox,
  Layers,
  LayoutDashboard,
  LogOut,
  LockKeyhole,
  Gauge,
  ShieldCheck,
  Monitor,
  Paperclip,
  Plus,
  RefreshCw,
  Search,
  Settings2,
  Users,
  X,
} from "lucide-react";
import "./console.css";
import {
  api,
  ApiError,
  bytes,
  describe,
  publish,
  title,
  when,
  type Me,
  type Message,
  type Page,
} from "./api";
import { Composer, ProjectForm, type Draft, type Project } from "./Dialogs";
import { Brand, BrowserKey, Login } from "./BrowserAccess";
import { EclipseToggle } from "./components/eclipse-toggle";
import { ThemeProvider } from "./lib/theme";
import { Frame } from "./Frame";
import { DropFiles } from "./DropFiles";
import { RecentDevices, Statistics, EmptyArt } from "./Dashboard";
import { Fleet } from "./Fleet";
import { Card } from "./Message";
import { Avatar, AvatarEditor, Portraits } from "./Avatar";
import { SpaceComposer } from "./SpaceComposer";
import { ConversationLog } from "./Conversation";
import { Drive } from "./Drive";
import { Access } from "./Access";
import { UpdateBanner } from "./Update";
import { useWorkspaceEvents } from "./live";
import "./style.css";
import "./inbox.css";

const nav = {
  home: ["工作台", LayoutDashboard],
  inbox: ["收件箱", Inbox],
  files: ["文件库", Files],
  devices: ["看板", Gauge],
  access: ["访问管理", ShieldCheck],
  archive: ["消息查阅", Archive],
} as const;
type Section = keyof typeof nav;
type Location = {
  section: Section;
  device?: number;
  space?: number;
  view?: string;
  q?: string;
  sender?: string;
  thread?: number;
  before?: number;
};
const empty: Location = { section: "home" };
function query(loc: Location) {
  const { section, ...filters } = loc;
  const p = new URLSearchParams({
    view:
      section === "archive" ? "archive" : section === "files" ? "files" : "all",
  });
  Object.entries(filters).forEach(([k, v]) => {
    if (v) p.set(k, String(v));
  });
  return p.toString();
}

function App() {
  const [loc, setLoc] = useState<Location>(empty);
  const [me, setMe] = useState<Me | null>(null);
  const [page, setPage] = useState<Page | null>(null);
  const [signedOut, setSignedOut] = useState(false);
  const [expired, setExpired] = useState(false);
  const [locked, setLocked] = useState(false);
  const [refresh, setRefresh] = useState(0);
  const [composerEpoch, setComposerEpoch] = useState(0);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [syncing, setSyncing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [modal, setModal] = useState<Project | Draft | null>(null);
  const [search, setSearch] = useState("");
  const [menu, setMenu] = useState(false);
  const [keyOpen, setKeyOpen] = useState(false);
  const [editingAvatar, setEditingAvatar] = useState(false);
  const active = useRef<AbortController | null>(null);
  const { section, view } = loc;
  const archive = section === "archive";
  const home = section === "home";
  const isFiles = section === "files";
  const [attachmentView, setAttachmentView] = useState(false);
  const driveView = isFiles && !attachmentView;
  useWorkspaceEvents(!!me && !signedOut);
  const devices = section === "devices" || section === "access";
  const current = me?.spaces.find((s) => s.id === loc.space);
  const inline = current && section === "inbox" && !loc.thread && !loc.before;
  const conversation = inline && !view && !loc.q;
  const reload = () => setRefresh((i) => i + 1);
  function go(l: Location) {
    active.current?.abort();
    setPage(null);
    setLoc(l);
    setMenu(false);
    setSearch(l.q ?? "");
    setNotice("");
    setError("");
    window.scrollTo({ top: 0 });
  }
  function reset(sessionExpired: boolean, pinOnly = false) {
    setMe(null);
    setSignedOut(true);
    setExpired(sessionExpired);
    setLocked(pinOnly);
    setModal(null);
    setKeyOpen(false);
    setEditingAvatar(false);
    go(empty);
  }
  async function logout() {
    try {
      await api("logout", {});
      reset(false);
    } catch (e) {
      if (e instanceof ApiError && e.status === 401) reset(false);
      else setNotice(describe(e));
    }
  }
  const browserDevice = me && !me.desktop ? me.device : null;
  useEffect(() => {
    if (signedOut) return;
    const lock = () => reset(false, true);
    window.addEventListener("muster-locked", lock);
    if (!browserDevice)
      return () => window.removeEventListener("muster-locked", lock);
    let last = 0;
    let masked = false;
    const mask = () => {
      masked = true;
      lock();
    };
    let timer = window.setTimeout(mask, 1800_000);
    const activity = (event: Event) => {
      if (!event.isTrusted || document.hidden || Date.now() - last < 30000)
        return;
      last = Date.now();
      api("web/activity", {})
        .then(() => {
          if (!masked) {
            clearTimeout(timer);
            timer = window.setTimeout(mask, 1800_000);
          }
        })
        .catch((e) => {
          if (!masked && e instanceof ApiError && e.status === 401) reset(true);
        });
    };
    const events = ["pointerdown", "keydown", "wheel"] as const;
    for (const name of events)
      window.addEventListener(name, activity, { passive: true });
    return () => {
      masked = true;
      clearTimeout(timer);
      for (const name of events) window.removeEventListener(name, activity);
      window.removeEventListener("muster-locked", lock);
    };
  }, [browserDevice, signedOut]);
  useEffect(() => {
    if (signedOut) return;
    let running = false;
    async function sync() {
      if (running) return;
      running = true;
      const controller = new AbortController();
      active.current = controller;
      const { signal } = controller;
      setSyncing(true);
      const timer = setTimeout(() => controller.abort("timeout"), 30000);
      try {
        const info = await api<Me>("me", undefined, undefined, signal);
        if (signal.aborted) return;
        setMe(info);
        if (
          (archive && !info.owner) ||
          (loc.space && !info.spaces.some((s) => s.id === loc.space))
        ) {
          go({ section: "inbox" });
          setNotice("已不在此空间，已返回收件箱。");
          return;
        }
        const content =
          devices || driveView
            ? null
            : await api<Page>(
                "messages?" + query(loc),
                undefined,
                undefined,
                signal,
              );
        if (!signal.aborted) {
          setPage(content);
          setError("");
        }
      } catch (e) {
        if (signal.aborted && signal.reason !== "timeout") return;
        if (e instanceof ApiError && e.status === 401) reset(!!me);
        else if (e instanceof ApiError && e.status === 423) reset(false, true);
        else {
          setError(describe(e));
          if (e instanceof ApiError && e.status === 404) setPage(null);
        }
      } finally {
        clearTimeout(timer);
        running = false;
        if (active.current === controller) setSyncing(false);
      }
    }
    sync();
    const poll = () => {
      if (!document.hidden) sync();
    };
    const timer = archive ? undefined : setInterval(poll, 15000);
    window.addEventListener("muster-change", poll);
    document.addEventListener("visibilitychange", poll);
    return () => {
      clearInterval(timer);
      window.removeEventListener("muster-change", poll);
      document.removeEventListener("visibilitychange", poll);
      active.current?.abort();
    };
  }, [loc, signedOut, refresh, driveView]);

  if (signedOut)
    return (
      <Login
        key={locked ? "unlock" : "bind"}
        locked={locked}
        onRebind={() => reset(false)}
        expired={expired}
        onLogin={() => {
          setSignedOut(false);
          setExpired(false);
          setLocked(false);
          reload();
        }}
      />
    );
  if (!me)
    return (
      <main className="loading">
        <Brand />
        {error ? (
          <>
            <p role="alert">{error}</p>
            <button onClick={reload}>重新连接</button>
          </>
        ) : (
          <p>连接工作区…</p>
        )}
      </main>
    );

  const unread = me.spaces.reduce((n, s) => n + s.unread, 0);
  const thisDevice = me.devices.find((d) => d.id === me.device);
  const dropSpace =
    current ??
    (me.spaces.length === 1
      ? me.spaces[0]
      : me.spaces.find((s) => s.kind === "personal"));
  const available = !error;
  const showKey = () => {
    setMenu(false);
    setKeyOpen(true);
  };
  const revoke = async (device: number) => {
    if (
      !window.confirm("解除绑定后，这个浏览器需要新密钥才能重新进入。继续吗？")
    )
      return;
    try {
      await api("web/revoke", { device });
      reload();
    } catch (err) {
      setNotice(describe(err));
    }
  };
  const filter = (patch: Partial<Location>) =>
    go({ ...loc, before: undefined, thread: undefined, ...patch });
  const openSpace = (space: number) =>
    go({ section: isFiles ? "files" : "inbox", space });
  const compose = () =>
    setModal({
      kind: "post",
      space:
        loc.space ??
        (me.spaces.length === 1 ? me.spaces[0].id : undefined) ??
        (isFiles
          ? me.spaces.find((s) => s.kind === "personal")?.id
          : undefined),
    });
  const project = () => setModal({ kind: "project" });
  const done = (space: number) => {
    setModal(null);
    setComposerEpoch((n) => n + 1);
    go({ section: "inbox", space });
    setNotice("已保存到会话");
  };
  async function act(m: Message, type: string) {
    const prompts: Record<string, string> = {
      resume:
        "已确认原设备停止处理、核对过实际进度？接续后原设备不能再提交结果。",
      confirm: "已和参与者核实备份之后的进度？确认后可以继续处理。",
      remove: "移除后所有成员将不能再下载本附件。确定移除？",
      restore: "恢复后当前空间的成员可再次下载此附件。确定恢复？",
      purge:
        "彻底删除会释放空间，之后无法恢复，备份中的旧副本不受影响。确定删除？",
    };
    if (prompts[type] && !window.confirm(prompts[type])) return;
    setBusy(true);
    setNotice("");
    try {
      if (type === "read")
        await api("read", { space: m.space_id, through: m.id });
      else if (type === "remove" || type === "restore" || type === "purge")
        await api(`files/${m.id}/${type}`, {});
      else
        await publish(
          {
            space: m.space_id,
            reply: m.id,
            action: type,
            version: m.task?.version,
          },
          null,
          crypto.randomUUID(),
        );
    } catch (e) {
      setNotice(describe(e));
    } finally {
      reload();
      setBusy(false);
    }
  }
  const tabs = isFiles
    ? [
        ["", "全部文件"],
        ["received", "收到的"],
      ]
    : [
        ["", "全部"],
        ["pending", "待我处理"],
        ["unread", "未读"],
        ["sent", "我发出的"],
      ];
  const messages = page?.items.slice(0, home ? 6 : undefined) ?? [];
  const cards = (conversation ? messages.reverse() : messages).map(
    (m, i, list) => (
      <Card
        key={m.id}
        message={m}
        me={me}
        archive={archive}
        inbox={section === "inbox"}
        previous={conversation ? list[i - 1] : undefined}
        space={me.spaces.find((s) => s.id === m.space_id)}
        busy={busy}
        compose={setModal}
        act={act}
        thread={(id) =>
          go({ section: archive ? "archive" : "inbox", thread: id })
        }
      />
    ),
  );
  const spaces = (
    <div className="spaces">
      <div className="between">
        <h3>协作空间</h3>
        {me.can_project && (
          <button
            className="icon"
            onClick={project}
            title="新建项目"
            aria-label="新建项目"
          >
            <FolderPlus />
          </button>
        )}
      </div>
      {me.spaces.map((s) => (
        <button
          key={s.id}
          className={s.id === loc.space ? "active" : ""}
          onClick={() => openSpace(s.id)}
        >
          {s.kind === "dm" || s.kind === "box" ? (
            <Avatar name={s.members.find((m) => m !== me.name) ?? "?"} />
          ) : s.kind === "public" ? (
            <Globe />
          ) : s.kind === "project" ? (
            <Layers />
          ) : (
            <Paperclip />
          )}
          <span>{title(s, me)}</span>
          {!!s.unread && <em>{s.unread}</em>}
        </button>
      ))}
    </div>
  );
  const workspace = (
    <div className="shell sky">
      <aside className="rail">
        <Brand />
        <nav>
          {(Object.keys(nav) as Section[]).map((k) => {
            const [label, Icon] = nav[k];
            if (k === "archive" && !me.owner) return null;
            return (
              <button
                key={k}
                aria-label={label}
                aria-current={k === section ? "page" : undefined}
                className={k === section ? "active raised" : ""}
                onClick={() => go({ section: k })}
              >
                <Icon />
                {label}
                {k === "inbox" && !!unread && <em>{unread}</em>}
              </button>
            );
          })}
        </nav>
        {spaces}
        <div className="profile satin">
          <button
            className="profile-photo"
            aria-label="更换头像"
            title="更换头像"
            onClick={() => setEditingAvatar(true)}
          >
            <Avatar name={me.name} />
            <Camera />
          </button>
          <div>
            <b>{thisDevice?.label ?? me.name}</b>
            <small>
              {me.name} · {me.desktop ? "本机" : "网页"}
            </small>
          </div>
          <button
            onClick={logout}
            className="icon"
            title="退出登录"
            aria-label="退出登录"
          >
            <LogOut />
          </button>
        </div>
      </aside>
      <main className="work">
        <header className="top">
          <div className="heading">
            <Brand />
            <span className={available ? "signal" : "signal offline"} />
            <span>{available ? "服务正常" : "连接中断"}</span>
            <span className="server-name">{location.hostname}</span>
          </div>
          <div className="row">
            {!me.desktop && (
              <button
                className="icon"
                aria-label="锁定工作区"
                title="锁定工作区"
                onClick={async () => {
                  try {
                    await api("web/lock", {});
                    reset(false, true);
                  } catch (err) {
                    setNotice(describe(err));
                  }
                }}
              >
                <LockKeyhole />
              </button>
            )}
            {me.desktop && (
              <button
                className="key-trigger"
                onClick={showKey}
                aria-label="网页密钥"
              >
                <KeyRound />
                <span>网页密钥</span>
              </button>
            )}
            <button className="icon" aria-label="刷新" onClick={reload}>
              <RefreshCw className={syncing ? "spin" : ""} />
            </button>
            <EclipseToggle />
            <button
              className="mobile icon"
              aria-label="个人菜单"
              onClick={() => setMenu(!menu)}
            >
              <Avatar name={me.name} />
            </button>
          </div>
          {menu && (
            <div className="popover satin">
              <strong>{me.name}</strong>
              <button
                onClick={() => {
                  setMenu(false);
                  setEditingAvatar(true);
                }}
              >
                <Camera /> 更换头像
              </button>
              {me.can_project && (
                <button onClick={project}>
                  <FolderPlus />
                  新建项目
                </button>
              )}
              <button onClick={logout}>
                <LogOut />
                退出登录
              </button>
            </div>
          )}
        </header>
        <div
          className={`workspace ${section === "inbox" ? "inbox-workspace" : ""}`}
        >
          {!devices && (
            <div className="between page-head">
              <div>
                <h1>
                  {nav[section][0]}
                  {section === "inbox" && current && (
                    <>
                      <ChevronRight />
                      <span>{title(current, me)}</span>
                    </>
                  )}
                </h1>
                {section !== "inbox" && (
                  <p>
                    {home
                      ? new Date().toLocaleDateString("zh-CN", {
                          year: "numeric",
                          month: "long",
                          day: "numeric",
                          weekday: "long",
                        })
                      : archive
                        ? "只读 · 不改变已读状态，不展示附件或私人文件"
                        : current
                          ? title(current, me)
                          : isFiles
                            ? "会话附件与个人文件"
                            : "消息、回复与待办"}
                  </p>
                )}
              </div>
              {isFiles && (
                <button
                  className="ghost"
                  onClick={() => setAttachmentView(!attachmentView)}
                >
                  {driveView ? "会话附件" : "空间网盘"}
                </button>
              )}
              {!archive && !devices && !driveView && (
                <div className="row">
                  {home && me.can_project && (
                    <button className="ghost new-project" onClick={project}>
                      <FolderPlus />
                      新建项目
                    </button>
                  )}
                  <button className="primary" onClick={compose}>
                    <Plus />
                    {isFiles ? "上传文件" : "新消息"}
                  </button>
                </div>
              )}
            </div>
          )}
          {error && (
            <div role="alert" className="warning">
              <CloudOff />
              {error} · 暂停更新<button onClick={reload}>重试</button>
            </div>
          )}
          {notice && (
            <div role="status" className="warning">
              {notice}
              <button
                className="icon"
                aria-label="收起"
                onClick={() => setNotice("")}
              >
                <X />
              </button>
            </div>
          )}
          {me.restored && (
            <div className="warning">
              已从 {me.snapshot ? when(me.snapshot) : "历史"}{" "}
              快照恢复，请核对之后的交接记录。
            </div>
          )}
          <UpdateBanner />
          {home && <Statistics me={me} unread={unread} go={go} />}
          {home && me.owner && (
            <Fleet me={me} overview={() => go({ section: "devices" })} />
          )}
          <Drive me={me} visible={driveView} initial={loc.space} />
          {driveView ? null : devices ? (
            section === "access" ? (
              <Access me={me} preset={loc.device} />
            ) : (
              <Fleet
                me={me}
                revoke={revoke}
                saved={reload}
                request={(device) => go({ section: "access", device })}
              />
            )
          ) : (
            <div className={home ? "layout" : "layout wide"}>
              <section
                className={`stream satin ${home ? "recent" : conversation ? "conversation" : ""}`}
              >
                {home ? (
                  <div className="between sectionhead">
                    <h2>
                      <MessagesSquare />
                      最近消息
                    </h2>
                    <button onClick={() => go({ section: "inbox" })}>
                      全部消息
                      <ChevronRight />
                    </button>
                  </div>
                ) : (
                  <div className={section === "inbox" ? "inbox-tools" : ""}>
                    <div className="filters">
                      {!archive && (
                        <select
                          aria-label="筛选空间"
                          value={loc.space ?? ""}
                          onChange={(e) =>
                            filter({
                              space: Number(e.target.value) || undefined,
                            })
                          }
                        >
                          <option value="">所有空间</option>
                          {me.spaces.map((s) => (
                            <option key={s.id} value={s.id}>
                              {title(s, me)}
                            </option>
                          ))}
                        </select>
                      )}
                      {archive && (
                        <select
                          aria-label="发送人"
                          value={loc.sender ?? ""}
                          onChange={(e) =>
                            filter({ sender: e.target.value || undefined })
                          }
                        >
                          <option value="">所有成员</option>
                          {me.members.map((m) => (
                            <option key={m}>{m}</option>
                          ))}
                        </select>
                      )}
                      <form
                        onSubmit={(e) => {
                          e.preventDefault();
                          filter({ q: search.trim() });
                        }}
                      >
                        <input
                          type="search"
                          placeholder={archive ? "搜索消息" : "搜索消息或文件"}
                          value={search}
                          onChange={(e) => {
                            setSearch(e.target.value);
                            if (!e.target.value) filter({ q: "" });
                          }}
                        />
                        <button className="icon" aria-label="搜索">
                          <Search />
                        </button>
                      </form>
                      {!archive && me.can_project && (
                        <button
                          className="mobile icon"
                          aria-label="添加项目"
                          onClick={project}
                        >
                          <CirclePlus />
                        </button>
                      )}
                    </div>
                    {current?.kind === "project" &&
                      current.creator === me.name && (
                        <button
                          className="manage"
                          onClick={() =>
                            setModal({ kind: "project", space: current })
                          }
                        >
                          <Settings2 />
                          管理项目成员
                        </button>
                      )}
                    {loc.thread ? (
                      <button className="manage" onClick={() => filter({})}>
                        <ArrowLeft />
                        返回列表 · 正在查看 #{loc.thread} 的回复
                      </button>
                    ) : (
                      !archive && (
                        <div className="tabs">
                          {tabs.map(([v, t]) => (
                            <button
                              key={v}
                              aria-pressed={v === (view ?? "")}
                              className={v === (view ?? "") ? "active" : ""}
                              onClick={() => filter({ view: v })}
                            >
                              {t}
                            </button>
                          ))}
                        </div>
                      )
                    )}
                    {loc.before && (
                      <button
                        className="manage"
                        onClick={() => go({ ...loc, before: undefined })}
                      >
                        <ArrowLeft />
                        回到最新
                      </button>
                    )}
                  </div>
                )}
                {!page && !error && <p>正在读取…</p>}
                {page && !page.items.length && !error && (
                  <div className="blank">
                    {home ? (
                      <EmptyArt />
                    ) : isFiles ? (
                      <Files />
                    ) : view === "pending" ? (
                      <CheckCheck />
                    ) : (
                      <Inbox />
                    )}
                    <h3>
                      {loc.q
                        ? "没有匹配记录"
                        : view === "pending"
                          ? "暂时没有待办"
                          : isFiles
                            ? "这里还没有文件"
                            : home
                              ? "还没有交接记录"
                              : "暂时没有消息"}
                    </h3>
                    {home && <p>给伙伴留言，或把文件留给另一台设备。</p>}
                    {!archive && !loc.q && !inline && (
                      <button className="ghost" onClick={compose}>
                        {isFiles ? "上传文件" : "写一条消息"}
                        <ArrowUpRight />
                      </button>
                    )}
                  </div>
                )}
                {conversation && current ? (
                  <ConversationLog
                    key={current.id}
                    latest={page?.items[0]?.id ?? 0}
                  >
                    {page?.before && (
                      <button
                        className="more ghost"
                        onClick={() => go({ ...loc, before: page.before! })}
                      >
                        更早的记录
                      </button>
                    )}
                    {cards}
                  </ConversationLog>
                ) : (
                  cards
                )}
                {page?.before && !home && !conversation && (
                  <button
                    className="more ghost"
                    onClick={() => go({ ...loc, before: page.before! })}
                  >
                    更早的记录
                  </button>
                )}
                {inline && current && (
                  <SpaceComposer
                    key={`${current.id}:${composerEpoch}`}
                    me={me}
                    space={current}
                    captureDrops={!modal && !keyOpen && !editingAvatar}
                    sent={reload}
                  />
                )}
              </section>
              {home && (
                <aside className="secondary">
                  <div className="satin panel">
                    <div className="between sectionhead">
                      <h2>
                        <Monitor />
                        最近设备
                      </h2>
                      <button onClick={() => go({ section: "devices" })}>
                        全部
                        <ChevronRight />
                      </button>
                    </div>
                    <RecentDevices me={me} />
                  </div>
                  {me.storage && (
                    <button
                      className="storage satin panel"
                      onClick={() => go({ section: "files" })}
                    >
                      <span className="between">
                        <b>
                          <HardDrive />
                          附件存储
                        </b>
                        <ArrowUpRight />
                      </span>
                      <meter
                        min={0}
                        max={me.storage.quota || 1}
                        value={me.storage.used}
                      />
                      <span className="between">
                        <small>
                          {bytes(me.storage.used)} / {bytes(me.storage.quota)}
                        </small>
                        <small>
                          {(
                            (100 * me.storage.used) /
                            (me.storage.quota || 1)
                          ).toFixed(1)}
                          %
                        </small>
                      </span>
                    </button>
                  )}
                  <div className="satin panel people">
                    <div className="between sectionhead">
                      <h2>
                        <Users />
                        工作区成员
                      </h2>
                      <small>{me.members.length} 人</small>
                    </div>
                    {me.members.slice(0, 5).map((name) => {
                      const dm = me.spaces.find(
                        (s) =>
                          (s.kind === "dm" || s.kind === "box") &&
                          s.members.includes(name) &&
                          name !== me.name,
                      );
                      return (
                        <button
                          key={name}
                          disabled={!dm}
                          onClick={() => dm && openSpace(dm.id)}
                        >
                          <Avatar name={name} />
                          <b>{name}</b>
                          {name === me.name ? (
                            <small>我</small>
                          ) : (
                            <ChevronRight />
                          )}
                        </button>
                      );
                    })}
                    {me.members.length > 5 && (
                      <button onClick={compose}>
                        联系其他成员
                        <ChevronRight />
                      </button>
                    )}
                  </div>
                </aside>
              )}
            </div>
          )}
          <footer className="footnote">
            <span>
              Muster <span>v{me.version}</span>
            </span>
            {available && (
              <span>
                <CircleCheck />
                已同步
              </span>
            )}
          </footer>
        </div>
      </main>
      {keyOpen && me.desktop && <BrowserKey close={() => setKeyOpen(false)} />}
      {editingAvatar && (
        <AvatarEditor
          me={me}
          close={() => setEditingAvatar(false)}
          saved={() => {
            setEditingAvatar(false);
            reload();
          }}
        />
      )}
      {!modal && !driveView && !inline && !editingAvatar && (
        <DropFiles
          hint={
            archive || keyOpen
              ? "当前页面不能添加附件"
              : `松开添加到「${dropSpace ? title(dropSpace, me) : "新消息"}」，确认后发送`
          }
          receive={(files) => {
            if (keyOpen || archive) {
              setNotice("请在工作台、收件箱或文件库添加附件");
              return;
            }
            setModal({ kind: "post", files, space: dropSpace?.id });
          }}
        />
      )}
      {modal?.kind === "post" && (
        <Composer
          me={me}
          draft={modal}
          close={() => setModal(null)}
          success={done}
        />
      )}
      {modal?.kind === "project" && (
        <ProjectForm
          me={me}
          space={modal.space}
          close={() => setModal(null)}
          success={done}
        />
      )}
    </div>
  );
  return <Portraits value={me.avatars ?? {}}>{workspace}</Portraits>;
}

if (window.musterFrame) document.documentElement.dataset.frame = "";
createRoot(document.getElementById("root")!).render(
  <ThemeProvider>
    {window.musterFrame && <Frame />}
    <App />
  </ThemeProvider>,
);
