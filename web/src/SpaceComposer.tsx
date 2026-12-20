import { useLayoutEffect, useRef, useState } from "react";
import { ArrowUpRight, ListTodo, Paperclip, X } from "lucide-react";
import {
  api,
  ApiError,
  bytes,
  describe,
  publish,
  publishBatch,
  title,
  type BatchProgress,
  type Me,
  type Space,
} from "./api";
import { DropFiles } from "./DropFiles";
import { upload, type Progress } from "./transfer";

// Files above the attachment limit travel through the drive: chunked, resumable,
// stored once, and referenced from the conversation.
const FOLDER = "聊天大文件";
const clean = (name: string) =>
  [...name]
    .map((c) =>
      '/:*?"<>|'.includes(c) || c.charCodeAt(0) < 32 || c.charCodeAt(0) === 92
        ? "_"
        : c,
    )
    .join("")
    .replace(/[. ]+$/, "_");
const drivePath = (name: string) =>
  `${FOLDER}/${new Date().toISOString().slice(0, 19).replace(/[-:T]/g, "")}-${crypto.randomUUID().slice(0, 4)}-${clean(name)}`;

export function SpaceComposer({
  me,
  space,
  captureDrops,
  sent,
}: {
  me: Me;
  space: Space;
  captureDrops: boolean;
  sent: () => void;
}) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [files, setFiles] = useState<File[]>([]);
  const [task, setTask] = useState(false);
  const [assign, setAssign] = useState("");
  const [started, setStarted] = useState(false);
  const [confirmed, setConfirmed] = useState(0);
  const progress = useRef<BatchProgress>({ count: 0 });
  const picker = useRef<HTMLInputElement>(null);
  const key = useRef(crypto.randomUUID());
  const large = useRef(new Map<File, string>());
  const [transfer, setTransfer] = useState("");
  const form = useRef<HTMLFormElement>(null);
  const editor = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    const el = editor.current!;
    const resize = () => {
      el.style.height = "auto";
      el.style.height = `${el.scrollHeight}px`;
    };
    resize();
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  }, [text]);
  const ready =
    !busy &&
    (!!text.trim() || files.length > 0) &&
    (!task || space.members.includes(assign));
  const attach = (more: File[]) => {
    if (started) return;
    if (files.length + more.length > 32) {
      setError("每批最多 32 个附件。");
      return;
    }
    for (const f of more)
      if (f.size > me.max_file) large.current.set(f, drivePath(f.name));
    setFiles([...files, ...more]);
    setError("");
  };
  return (
    <form
      className="space-composer"
      ref={form}
      onSubmit={async (e) => {
        e.preventDefault();
        if (!ready) return;
        setBusy(true);
        setStarted(true);
        setError("");
        try {
          const meta = {
            space: space.id,
            text: text.trimEnd(),
            assign: task ? assign : undefined,
          };
          const big = files.filter((f) => large.current.has(f));
          const small = files.filter((f) => !large.current.has(f));
          if (meta.text || small.length)
            await publishBatch(
              meta,
              small,
              key.current,
              progress.current,
              setConfirmed,
            );
          const posted = progress.current.count;
          if (big.length)
            await api("drive/mkdir", { space: space.id, path: FOLDER }).catch(
              (e) => {
                if (!(e instanceof ApiError && e.status === 409)) throw e;
              },
            );
          for (let i = 0; i < big.length; i++) {
            const file = big[i],
              path = large.current.get(file)!;
            let seen: Progress = { status: "" };
            const node = await upload(
              file,
              space.id,
              path,
              new AbortController().signal,
              (change) => {
                seen = { ...seen, ...change };
                const part =
                  seen.status === "校验中"
                    ? (seen.hashPercent ?? 0)
                    : Math.floor((100 * (seen.done ?? 0)) / file.size);
                setTransfer(`${file.name} · ${seen.status} ${part}%`);
              },
            );
            // A retry reuses the same key, so a reference is never posted twice.
            const result = await publish(
              {
                space: space.id,
                text: `muster:file:${node}\n${path}`,
                assign: !progress.current.first && task ? assign : null,
                reply: progress.current.first,
              },
              null,
              `${key.current}:drive:${i}`,
            );
            progress.current.first ??= result.id;
            setConfirmed(posted + i + 1);
          }
          setTransfer("");
          large.current.clear();
          setText("");
          setFiles([]);
          setAssign("");
          setTask(false);
          setStarted(false);
          setConfirmed(0);
          progress.current = { count: 0 };
          key.current = crypto.randomUUID();
          sent();
        } catch (err) {
          setError(`${describe(err)} · 已确认 ${progress.current.count} 项。`);
        } finally {
          setBusy(false);
        }
      }}
    >
      {captureDrops && (
        <DropFiles
          receive={attach}
          hint={
            started
              ? "正在发送这批附件"
              : `松开添加到「${title(space, me)}」，确认后发送`
          }
        />
      )}
      <textarea
        aria-label={`发到 ${title(space, me)}`}
        ref={editor}
        id="space-message"
        rows={1}
        maxLength={4000}
        value={text}
        disabled={started}
        placeholder={`发到 ${title(space, me)}，也可以粘贴截图…`}
        onChange={(e) => {
          setText(e.target.value);
          key.current = crypto.randomUUID();
          setError("");
        }}
        onKeyDown={(e) => {
          if (
            (e.ctrlKey || e.metaKey) &&
            e.key === "Enter" &&
            !e.nativeEvent.isComposing
          ) {
            e.preventDefault();
            form.current?.requestSubmit();
          }
        }}
        onPaste={(e) => {
          const files = Array.from(e.clipboardData.files);
          if (files.length) {
            e.preventDefault();
            attach(files);
          }
        }}
      />
      {!!files.length && (
        <div className="composer-files">
          {files.map((f, i) => (
            <button
              type="button"
              key={i}
              disabled={started}
              aria-label={`移除附件 ${f.name}`}
              onClick={() => setFiles(files.filter((_, n) => n !== i))}
            >
              <Paperclip />
              {f.name} · {bytes(f.size)}
              {large.current.has(f) && " · 经网盘续传"}
              <X />
            </button>
          ))}
        </div>
      )}
      {task && (
        <label>
          交给谁处理
          <select
            disabled={started}
            value={assign}
            onChange={(e) => setAssign(e.target.value)}
          >
            <option value="">选择会话成员</option>
            {space.members
              .filter((m) => me.members.includes(m))
              .map((m) => (
                <option key={m}>{m}</option>
              ))}
          </select>
        </label>
      )}
      <div className="between composer-actions">
        <div className="row">
          <input
            type="file"
            hidden
            multiple
            ref={picker}
            onChange={(e) => {
              attach(Array.from(e.target.files ?? []));
              e.target.value = "";
            }}
          />
          <button
            className="ghost"
            type="button"
            disabled={started}
            onClick={() => picker.current?.click()}
          >
            <Paperclip /> 附件
          </button>
          {space.kind !== "personal" && (
            <button
              className="ghost"
              type="button"
              aria-pressed={task}
              disabled={started}
              onClick={() => {
                setTask(!task);
                if (!task && !assign)
                  setAssign(
                    space.members.find((m) => m !== me.name) ?? me.name,
                  );
              }}
            >
              <ListTodo />
              待办
            </button>
          )}
        </div>
        <small className="send-hint">
          {transfer
            ? transfer
            : started
              ? `已确认 ${confirmed}/${Math.max(1, files.length)}`
              : /Mac|iPhone|iPad/.test(navigator.platform)
                ? "⌘ Enter"
                : "Ctrl + Enter"}
        </small>
        <button className="primary" disabled={!ready}>
          {busy
            ? "发送中…"
            : started
              ? "重试未确认项"
              : task
                ? "指派待办"
                : "发送消息"}
          <ArrowUpRight />
        </button>
      </div>
      {error && (
        <p className="error" role="alert">
          {error}
          {started && !busy && (
            <button
              type="button"
              onClick={() => {
                if (
                  !window.confirm(
                    "结束本批？已发送或响应未确认的项目不会撤回。请先核对会话。",
                  )
                )
                  return;
                setStarted(false);
                setConfirmed(0);
                setFiles([]);
                setText("");
                setError("");
                progress.current = { count: 0 };
                key.current = crypto.randomUUID();
              }}
            >
              结束本批
            </button>
          )}
        </p>
      )}
    </form>
  );
}
