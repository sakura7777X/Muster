import { useLayoutEffect, useRef, useState } from "react";
import { ArrowUpRight, ListTodo, Paperclip, X } from "lucide-react";
import {
  bytes,
  describe,
  publishBatch,
  title,
  type BatchProgress,
  type Me,
  type Space,
} from "./api";
import { DropFiles } from "./DropFiles";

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
    if (
      files.length + more.length > 32 ||
      more.some((f) => f.size > me.max_file)
    ) {
      setError(
        `每批最多 32 个附件，每个不超过 ${bytes(me.max_file)}；大文件请使用网盘。`,
      );
      return;
    }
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
          await publishBatch(
            {
              space: space.id,
              text: text.trimEnd(),
              assign: task ? assign : undefined,
            },
            files,
            key.current,
            progress.current,
            setConfirmed,
          );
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
          {started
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
