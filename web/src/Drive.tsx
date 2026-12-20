import { useEffect, useRef, useState } from "react";
import {
  ArrowDownToLine,
  ChevronRight,
  File,
  Folder,
  FolderOpen,
  FolderPlus,
  Pause,
  Share2,
  Trash2,
  Upload,
} from "lucide-react";
import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex } from "@noble/hashes/utils.js";
import { api, ApiError, bytes, describe, publish, title, type Me } from "./api";
import { canPreviewImage, ImagePreview } from "./MessageBody";

type Node = {
  id: number;
  path: string;
  directory: boolean;
  size: number;
  uploader: string;
  sha: string;
};
type Job = {
  key: string;
  space: number;
  path: string;
  file: globalThis.File | null;
  done: number;
  status: string;
  upload?: string;
  rate?: number;
};
type Entry = {
  name: string;
  isDirectory: boolean;
  file: (yes: (file: globalThis.File) => void, no: (e: Error) => void) => void;
  createReader: () => {
    readEntries: (
      yes: (entries: Entry[]) => void,
      no: (e: Error) => void,
    ) => void;
  };
};
const base = (path: string) => path.split("/").pop()!;
const join = (a: string, b: string) => [a, b].filter(Boolean).join("/");
async function collect(
  entries: Entry[],
  prefix: string,
  into: { path: string; file: globalThis.File | null }[],
) {
  for (const entry of entries) {
    if (into.length >= 2000) throw Error("一次最多选择 2000 项");
    const path = join(prefix, entry.name);
    if (entry.isDirectory) {
      into.push({ path, file: null });
      const reader = entry.createReader();
      for (;;) {
        const children = await new Promise<Entry[]>((yes, no) =>
          reader.readEntries(yes, no),
        );
        if (!children.length) break;
        await collect(children, path, into);
      }
    } else
      into.push({
        path,
        file: await new Promise((yes, no) => entry.file(yes, no)),
      });
  }
}

export function Drive({
  me,
  visible,
  initial,
}: {
  me: Me;
  visible: boolean;
  initial?: number;
}) {
  const [space, setSpace] = useState(
    initial ??
      me.spaces.find((s) => s.kind === "personal")?.id ??
      me.spaces[0]?.id,
  );
  const [path, setPath] = useState("");
  const [trash, setTrash] = useState(false);
  const [items, setItems] = useState<Node[]>([]);
  const [rev, bump] = useState(0);
  const [error, setError] = useState("");
  const [folder, setFolder] = useState<string | null>(null);
  const [jobs, setJobs] = useState<Job[]>([]);
  const [running, setRunning] = useState(false);
  const [grid, setGrid] = useState(false);
  const [preview, setPreview] = useState<Node | null>(null);
  const [previewText, setPreviewText] = useState("");
  useEffect(() => {
    setPreviewText("");
    if (!preview || !visible) return;
    const ac = new AbortController();
    if (
      /\.(?:txt|md|json|log|csv|rs|py|ts|css|yml|yaml)$/i.test(preview.path)
    ) {
      fetch(`./api/v1/drive/nodes/${preview.id}`, {
        signal: ac.signal,
        headers: { Range: "bytes=0-65535" },
      })
        .then(async (r) => {
          if (!r.ok) throw Error("无法读取预览");
          const s = await r.text();
          if (!ac.signal.aborted) setPreviewText(s);
        })
        .catch(() => {
          if (!ac.signal.aborted) setPreviewText("无法读取预览");
        });
    }
    return () => ac.abort();
  }, [preview, visible]);
  const controller = useRef<AbortController | null>(null);
  const picker = useRef<HTMLInputElement>(null);
  const folders = useRef<HTMLInputElement>(null);
  const mounted = useRef(true);
  const patch = (key: string, delta: Partial<Job>) =>
    setJobs((js) => js.map((j) => (j.key === key ? { ...j, ...delta } : j)));
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      controller.current?.abort();
    };
  }, []);
  useEffect(() => {
    if (initial) {
      setSpace(initial);
      setPath("");
    }
  }, [initial]);
  useEffect(() => {
    if (!visible) return;
    let timer: ReturnType<typeof setTimeout>;
    const changed = () => {
      clearTimeout(timer);
      timer = setTimeout(() => bump((n) => n + 1), 200);
    };
    const fallback = setInterval(() => {
      if (!document.hidden) changed();
    }, 30000);
    window.addEventListener("muster-drive", changed);
    return () => {
      clearInterval(fallback);
      clearTimeout(timer);
      window.removeEventListener("muster-drive", changed);
    };
  }, [visible]);
  useEffect(() => {
    if (!visible || !space) return;
    const ac = new AbortController();
    setItems([]);
    setError("");
    async function load() {
      const all: Node[] = [];
      let after = 0;
      do {
        const q = new URLSearchParams({
          space: String(space),
          path,
          trash: String(trash),
          after: String(after),
        });
        const page = await api<{ items: Node[]; next: number | null }>(
          "drive?" + q,
          undefined,
          undefined,
          ac.signal,
        );
        all.push(...page.items);
        after = page.next ?? 0;
      } while (after);
      if (!ac.signal.aborted)
        setItems(
          all.sort(
            (a, b) =>
              Number(b.directory) - Number(a.directory) ||
              a.path.localeCompare(b.path),
          ),
        );
    }
    load().catch((e) => {
      if (!ac.signal.aborted) {
        setItems([]);
        setError(describe(e));
      }
    });
    return () => ac.abort();
  }, [space, path, trash, rev, visible]);
  const add = (files: { file: globalThis.File | null; path: string }[]) => {
    if (files.length + jobs.length > 2000) {
      setError("队列上限 2000 项，请先清除已完成项");
      return;
    }
    setJobs((js) => [
      ...js,
      ...files.map((f) => ({
        ...f,
        path: join(path, f.path),
        space,
        key: crypto.randomUUID(),
        done: 0,
        status: "待确认",
      })),
    ]);
    setError("");
  };
  async function transfer() {
    if (controller.current) return;
    const ac = new AbortController();
    controller.current = ac;
    setRunning(true);
    setError("");
    const call = <T,>(route: string, body?: unknown) =>
      api<T>(route, body, undefined, ac.signal);
    for (const job of jobs.filter((j) => j.status !== "已完成")) {
      try {
        const parts = job.path.split("/");
        if (job.file) parts.pop();
        let dir = "";
        for (const name of parts) {
          dir = join(dir, name);
          await call("drive/mkdir", { space: job.space, path: dir });
        }
        if (job.file) {
          const f = job.file,
            hash = sha256.create(),
            chunk = 4 * 1024 * 1024;
          patch(job.key, { status: "校验中" });
          for (let i = 0; i < f.size; i += chunk) {
            ac.signal.throwIfAborted();
            hash.update(
              new Uint8Array(await f.slice(i, i + chunk).arrayBuffer()),
            );
          }
          const s = await call<{
            upload: string;
            offset: number;
            chunk: number;
            node?: number;
          }>("drive/uploads", {
            space: job.space,
            path: job.path,
            size: f.size,
            sha: bytesToHex(hash.digest()),
          });
          if (!s.node) {
            patch(job.key, {
              upload: s.upload,
              status: "传输中",
              done: s.offset,
            });
            const start = performance.now();
            for (let i = s.offset; i < f.size; i += s.chunk) {
              const r = await fetch(
                `./api/v1/drive/uploads/${s.upload}?offset=${i}`,
                {
                  method: "PUT",
                  body: f.slice(i, i + s.chunk),
                  signal: ac.signal,
                },
              );
              if (!r.ok) throw Error(`传输未确认 (${r.status})`);
              const done = (await r.json()).offset;
              patch(job.key, {
                done,
                rate:
                  ((done - s.offset) * 1000) /
                  Math.max(1, performance.now() - start),
              });
            }
            await call(`drive/uploads/${s.upload}/finish`, {});
          }
        }
        patch(job.key, { status: "已完成", done: job.file?.size ?? 0 });
        bump((n) => n + 1);
      } catch (e) {
        if (mounted.current) {
          patch(job.key, { status: ac.signal.aborted ? "已暂停" : "待重试" });
          if (!ac.signal.aborted)
            setError(e instanceof Error ? e.message : describe(e));
        }
        break;
      }
    }
    controller.current = null;
    if (mounted.current) setRunning(false);
  }
  async function change(node: Node, op: string) {
    if (op === "purge" && !confirm(`彻底删除 ${node.path}？这不能撤销。`))
      return;
    try {
      await api(`drive/nodes/${node.id}/${op}`, {});
      bump((n) => n + 1);
    } catch (e) {
      setError(describe(e));
    }
  }
  if (!visible)
    return running ? (
      <div className="transfer-pill" role="status">
        网盘传输 · {jobs.filter((j) => j.status === "已完成").length}/
        {jobs.length}
        <button onClick={() => controller.current?.abort()}>暂停</button>
      </div>
    ) : null;
  return (
    <section
      className="drive satin"
      aria-label="空间网盘"
      onDragOver={(e) => {
        if (e.dataTransfer.types.includes("Files")) e.preventDefault();
      }}
      onDrop={async (e) => {
        e.preventDefault();
        if (trash || path.split("/")[0] === ".chat-uploads") return;
        const files = Array.from(e.dataTransfer.files);
        const entries = Array.from(e.dataTransfer.items)
          .map((i) => i.webkitGetAsEntry?.())
          .filter(Boolean) as unknown as Entry[];
        try {
          if (entries.length) {
            const batch: { path: string; file: globalThis.File | null }[] = [];
            await collect(entries, "", batch);
            add(batch);
          } else add(files.map((file) => ({ file, path: file.name })));
        } catch (err) {
          setError(err instanceof Error ? err.message : "无法读取拖入的目录");
        }
      }}
    >
      <div className="drive-bar">
        <label>
          文件空间
          <select
            aria-label="网盘空间"
            value={space}
            onChange={(e) => {
              setSpace(+e.target.value);
              setPath("");
              setFolder(null);
            }}
          >
            {me.spaces.map((s) => (
              <option key={s.id} value={s.id}>
                {title(s, me)}
              </option>
            ))}
          </select>
        </label>
        <button
          className="ghost"
          aria-pressed={grid}
          onClick={() => setGrid(!grid)}
        >
          {grid ? "列表视图" : "网格视图"}
        </button>
        <button
          className="ghost"
          onClick={() => {
            setTrash(!trash);
            setPath("");
          }}
        >
          {trash ? <FolderOpen /> : <Trash2 />}
          {trash ? "返回目录" : "回收站"}
        </button>
      </div>
      <div className="drive-crumb">
        <button onClick={() => setPath("")}>根目录</button>
        {path
          .split("/")
          .filter(Boolean)
          .map((name, i) => (
            <span key={i}>
              <ChevronRight />
              <button
                onClick={() =>
                  setPath(
                    path
                      .split("/")
                      .slice(0, i + 1)
                      .join("/"),
                  )
                }
              >
                {name}
              </button>
            </span>
          ))}
      </div>
      {!trash && path.split("/")[0] !== ".chat-uploads" && (
        <div className="drive-bar">
          <button className="primary" onClick={() => picker.current?.click()}>
            <Upload />
            选择文件
          </button>
          <button className="ghost" onClick={() => folders.current?.click()}>
            选择文件夹
          </button>
          <button className="ghost" onClick={() => setFolder("")}>
            <FolderPlus />
            新目录
          </button>
          {[false, true].map((directory) => (
            <input
              hidden
              type="file"
              multiple
              key={String(directory)}
              ref={(el) => {
                if (directory) {
                  folders.current = el;
                  if (el) el.webkitdirectory = true;
                } else picker.current = el;
              }}
              onChange={(e) => {
                add(
                  Array.from(e.target.files ?? []).map((file) => ({
                    file,
                    path: file.webkitRelativePath || file.name,
                  })),
                );
                e.target.value = "";
              }}
            />
          ))}
        </div>
      )}
      {folder !== null && !trash && (
        <form
          className="drive-bar"
          onSubmit={async (e) => {
            e.preventDefault();
            try {
              await api("drive/mkdir", { space, path: join(path, folder) });
              setFolder(null);
              bump((n) => n + 1);
            } catch (err) {
              setError(describe(err));
            }
          }}
        >
          <input
            aria-label="目录名"
            autoFocus
            required
            maxLength={100}
            value={folder}
            onChange={(e) => setFolder(e.target.value)}
          />
          <button className="ghost">创建目录</button>
        </form>
      )}
      {error && (
        <p className="warning" role="alert">
          {error}
        </p>
      )}
      {!items.length && (
        <p className="drive-empty">
          {trash
            ? "回收站是空的"
            : "这个目录还没有内容。可拖入文件或文件夹，确认后上传。"}
        </p>
      )}
      <div className={grid ? "drive-grid" : "drive-items"}>
        {items.map((n) => (
          <article className="drive-row" key={n.id}>
            {n.directory ? <Folder /> : <File />}
            <div>
              <strong>{trash ? n.path : base(n.path)}</strong>
              <small>
                {n.uploader} · {n.directory ? "目录" : bytes(n.size)}
              </small>
            </div>
            {!trash &&
              (n.directory ? (
                <button onClick={() => setPath(n.path)}>打开</button>
              ) : (
                <>
                  <a
                    aria-label={`下载 ${base(n.path)}`}
                    href={`./api/v1/drive/nodes/${n.id}`}
                    download
                  >
                    <ArrowDownToLine />
                  </a>
                  {/\.(?:txt|md|json|log|csv|rs|py|ts|css|yml|yaml)$/i.test(
                    n.path,
                  ) && <button onClick={() => setPreview(n)}>预览</button>}
                  {canPreviewImage(n.path, n.size) && (
                    <ImagePreview
                      name={base(n.path)}
                      size={n.size}
                      url={`./api/v1/drive/nodes/${n.id}`}
                    />
                  )}
                  <button
                    aria-label="引用到本会话"
                    onClick={async () => {
                      try {
                        await publish(
                          { space, text: `muster:file:${n.id}\n${n.path}` },
                          null,
                          crypto.randomUUID(),
                        );
                        setError("已发到本空间会话");
                      } catch (e) {
                        setError(describe(e));
                      }
                    }}
                  >
                    <Share2 />
                  </button>
                </>
              ))}
            {n.path.split("/")[0] !== ".chat-uploads" &&
              (n.uploader === me.name ||
                (["public", "dropzone"].includes(
                  me.spaces.find((s) => s.id === space)?.kind ?? "",
                ) &&
                  (me.owner || me.role === "chief")) ||
                me.spaces.find((s) => s.id === space && s.kind === "box")
                  ?.creator === me.name) &&
              (trash ? (
                <>
                  <button onClick={() => change(n, "restore")}>还原</button>
                  <button onClick={() => change(n, "purge")}>彻底删除</button>
                </>
              ) : (
                <>
                  <button
                    onClick={async () => {
                      const dest = window.prompt(
                        "移动到（当前空间内，含文件名）",
                        n.path,
                      );
                      if (dest && dest !== n.path) {
                        try {
                          await api(`drive/nodes/${n.id}/move`, { path: dest });
                          bump((i) => i + 1);
                        } catch (e) {
                          setError(describe(e));
                        }
                      }
                    }}
                  >
                    移动
                  </button>
                  <button
                    aria-label="移入回收站"
                    onClick={() => change(n, "trash")}
                  >
                    <Trash2 />
                  </button>
                </>
              ))}
          </article>
        ))}
      </div>
      {preview && !trash && items.some((i) => i.id === preview.id) && (
        <aside className="drive-preview">
          <header className="between">
            <b>{base(preview.path)} · 文本预览</b>
            <button onClick={() => setPreview(null)}>关闭预览</button>
          </header>
          <pre>{previewText || "（无内容）"}</pre>
          {preview.size > 65536 && <small>仅显示前 64 KiB</small>}
        </aside>
      )}
      {!!jobs.length && (
        <aside className="drive-queue">
          <div className="between">
            <h3>传输队列 · {jobs.length}</h3>
            {running ? (
              <button onClick={() => controller.current?.abort()}>
                <Pause />
                暂停
              </button>
            ) : (
              <button
                disabled={jobs.every((j) => j.status === "已完成")}
                className="primary"
                onClick={transfer}
              >
                开始 / 继续
              </button>
            )}
          </div>
          {jobs.map((j) => (
            <div className="drive-row" key={j.key}>
              <div>
                <b>{j.path}</b>
                <small>
                  {me.spaces.find((s) => s.id === j.space)?.title} · {j.status}{" "}
                  · {bytes(j.done)} / {bytes(j.file?.size ?? 0)}
                  {!!j.file?.size &&
                    ` · ${Math.floor((j.done * 100) / j.file.size)}%`}
                  {j.status === "传输中" && !!j.rate && ` · ${bytes(j.rate)}/s`}
                </small>
              </div>
              {!running && (
                <button
                  onClick={async () => {
                    try {
                      if (j.upload && j.status !== "已完成") {
                        try {
                          await api(`drive/uploads/${j.upload}/cancel`, {});
                        } catch (e) {
                          if (!(e instanceof ApiError && e.status === 404))
                            throw e;
                        }
                      }
                      setJobs((all) => all.filter((x) => x.key !== j.key));
                    } catch (e) {
                      setError(describe(e));
                    }
                  }}
                >
                  {j.status === "已完成" ? "收起" : "取消"}
                </button>
              )}
            </div>
          ))}
        </aside>
      )}
    </section>
  );
}
