import {
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type ReactNode,
} from "react";
import { ArrowUpRight, Paperclip, X } from "lucide-react";
import { DropFiles } from "./DropFiles";
import {
  api,
  bytes,
  describe,
  publish,
  title,
  type Me,
  type Message,
  type Space,
} from "./api";

export type Draft = {
  kind: "post";
  files?: File[];
  text?: string;
  space?: number;
  reply?: Message;
  action?: "done" | "cancel" | "return";
};
export type Project = { kind: "project"; space?: Space };
type Props = { me: Me; close: () => void; success: (space: number) => void };

export function Modal({
  heading,
  children,
  close,
  busy,
}: {
  heading: string;
  children: ReactNode;
  close: () => void;
  busy: boolean;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const el = ref.current!;
    el.showModal();
    return () => el.close();
  }, []);
  useEffect(() => {
    if (!busy) return;
    const warn = (e: BeforeUnloadEvent) => e.preventDefault();
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [busy]);
  return (
    <dialog
      ref={ref}
      aria-label={heading}
      onCancel={(e) => {
        e.preventDefault();
        if (!busy) close();
      }}
    >
      <div className="between">
        <h2>{heading}</h2>
        <button
          className="icon"
          aria-label="关闭"
          disabled={busy}
          onClick={close}
        >
          <X />
        </button>
      </div>
      {children}
    </dialog>
  );
}

function useSubmit() {
  const key = useRef(crypto.randomUUID());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const changed = () => {
    key.current = crypto.randomUUID();
    setError("");
  };
  async function submit(e: FormEvent, send: (key: string) => Promise<void>) {
    e.preventDefault();
    if (busy) return;
    setError("");
    setBusy(true);
    try {
      await send(key.current);
    } catch (err) {
      setError(describe(err));
    } finally {
      setBusy(false);
    }
  }
  return { busy, error, changed, submit };
}

export function Composer({
  me,
  draft,
  success,
  close,
}: Props & { draft: Draft }) {
  const { action, reply } = draft;
  const [space, setSpace] = useState(reply?.space_id ?? draft.space ?? 0);
  const [body, setBody] = useState(draft.text ?? "");
  const [assign, setAssign] = useState("");
  const [files, setFiles] = useState<File[]>(draft.files ?? []);
  const [started, setStarted] = useState(false);
  const [completed, setCompleted] = useState(0);
  const first = useRef<number | undefined>(undefined);
  const [fileError, setFileError] = useState("");
  const picker = useRef<HTMLInputElement>(null);
  const s = me.spaces.find((v) => v.id === space);
  const { busy, error, submit, changed } = useSubmit();
  const heading = action
    ? { done: "提交结果并完成", cancel: "取消待办", return: "退回待办" }[action]
    : reply
      ? "回复消息"
      : "新消息";
  const tooBig = files.some((file) => file.size > me.max_file);
  function attach(items: File[]) {
    if (busy || started) return;
    if (
      (action && items.length > 1) ||
      (!action && files.length + items.length > 32)
    ) {
      setFileError(
        action ? "一个任务结果只接受一个附件。" : "每批最多 32 个附件。",
      );
      return;
    }
    changed();
    setFileError("");
    setFiles(action ? items : [...files, ...items]);
  }
  return (
    <Modal heading={heading} close={close} busy={busy}>
      <DropFiles
        hint={
          busy || started
            ? "发送队列已固定"
            : files.length && action
              ? "松开替换附件"
              : "松开添加附件"
        }
        receive={attach}
      />
      <form
        onChange={changed}
        onPaste={(e) => {
          const items = Array.from(e.clipboardData.files);
          if (items.length) {
            e.preventDefault();
            attach(items);
          }
        }}
        onSubmit={(e) =>
          submit(e, async (key) => {
            setStarted(true);
            for (let i = completed; i < Math.max(1, files.length); i++) {
              const result = await publish(
                {
                  space,
                  text: i === 0 ? body : "",
                  assign: i === 0 ? assign || null : null,
                  reply: i === 0 ? reply?.id : first.current,
                  action,
                  version: action ? reply?.task?.version : undefined,
                },
                files[i] ?? null,
                `${key}:${i}`,
              );
              if (i === 0) first.current = result.id;
              setCompleted(i + 1);
            }
            success(space);
          })
        }
      >
        <fieldset disabled={busy || started}>
          <label>
            发送到
            <select
              required
              disabled={!!reply}
              value={space || ""}
              onChange={(e) => {
                setSpace(Number(e.target.value));
                setAssign("");
              }}
            >
              <option value="" disabled>
                选择成员或空间
              </option>
              {me.spaces.map((v) => (
                <option key={v.id} value={v.id}>
                  {title(v, me)}
                </option>
              ))}
            </select>
          </label>
          {s && (
            <small>
              {s.kind === "personal"
                ? "仅你自己可见"
                : s.kind === "dropzone"
                  ? "中转空间成员可见。请勿存放私密资料。"
                  : `${s.members.join("、")} 可见 · 主人可查阅文字`}
            </small>
          )}
          {reply && (
            <blockquote>
              {reply.sender_id} · {reply.text || reply.file?.name}
            </blockquote>
          )}
          <label>
            {action ? "处理说明" : "留言"}
            <textarea
              rows={4}
              value={body}
              placeholder={action ? "填写结果或原因" : "写下要交接的事…"}
              required={!!action || !files.length}
              maxLength={4000}
              onChange={(e) => setBody(e.target.value)}
            />
          </label>
          {!action && s && s.kind !== "personal" && (
            <label>
              交给谁处理
              <select
                value={assign}
                onChange={(e) => setAssign(e.target.value)}
              >
                <option value="">仅留言，不创建待办</option>
                {s.members
                  .filter((m) => me.members.includes(m))
                  .map((m) => (
                    <option key={m} value={m}>
                      {m}
                    </option>
                  ))}
              </select>
            </label>
          )}
          <input
            ref={picker}
            hidden
            type="file"
            multiple={!action}
            onChange={(e) => {
              attach(Array.from(e.target.files ?? []));
              e.target.value = "";
            }}
          />
          {files.map((file, i) => (
            <div className="attachment" key={i}>
              <Paperclip />
              <span>
                {i < completed ? "已发送 · " : ""}
                {file.name} · {bytes(file.size)}
              </span>
              <button
                type="button"
                className="icon"
                aria-label="取消附件"
                onClick={() => {
                  setFiles(files.filter((_, index) => i !== index));
                  picker.current!.value = "";
                  changed();
                }}
              >
                <X />
              </button>
            </div>
          ))}
          {tooBig && <p className="error">附件不能超过 {bytes(me.max_file)}</p>}
          {files.length > 32 && (
            <p className="error">每批最多 32 个附件，请移除多余文件。</p>
          )}
          {fileError && (
            <p role="alert" className="error">
              {fileError}
            </p>
          )}
          <div className="between actions">
            <button
              className="ghost"
              type="button"
              onClick={() => picker.current?.click()}
            >
              <Paperclip />
              {files.length && action ? "替换附件" : "选择或拖入附件"}
            </button>
          </div>
        </fieldset>
        {error && (
          <p role="alert" className="error">
            {error} · 已确认 {completed} 项，可重试未确认项。
          </p>
        )}
        <div className="actions">
          <button
            className="primary"
            type="submit"
            disabled={
              busy ||
              !s ||
              tooBig ||
              files.length > 32 ||
              (!body.trim() && (!files.length || !!action))
            }
          >
            {busy
              ? `提交中 ${completed}/${Math.max(1, files.length)}`
              : started
                ? "重试未确认项"
                : action
                  ? heading
                  : assign
                    ? "发送待办"
                    : "发送"}
            <ArrowUpRight />
          </button>
        </div>
      </form>
    </Modal>
  );
}

export function ProjectForm({
  me,
  space,
  close,
  success,
}: Props & { space?: Space }) {
  const { busy, error, changed, submit } = useSubmit();
  return (
    <Modal
      heading={space ? "管理项目成员" : "新建项目"}
      close={close}
      busy={busy}
    >
      <form
        onChange={changed}
        onSubmit={(e) => {
          const data = new FormData(e.currentTarget);
          submit(e, async (key) => {
            const result = await api<{ space: number }>(
              "projects",
              {
                id: space?.id,
                title: space ? undefined : data.get("title"),
                members: data.getAll("member"),
              },
              key,
            );
            success(result.space);
          });
        }}
      >
        <fieldset disabled={busy}>
          <label>
            项目名称
            <input
              name="title"
              defaultValue={space?.title}
              disabled={!!space}
              required
              maxLength={32}
            />
          </label>
          <p>选择成员 · 加入后可读全部项目历史，取消勾选将移出项目。</p>
          {me.project_members
            .filter((m) => m !== me.name)
            .map((m) => (
              <label className="checkbox" key={m}>
                <input
                  type="checkbox"
                  name="member"
                  value={m}
                  defaultChecked={space?.members.includes(m)}
                />
                {m}
              </label>
            ))}
          {error && (
            <p className="error" role="alert">
              {error}
            </p>
          )}
          <div className="actions">
            <button className="primary">
              {space ? "保存变更" : "创建项目"}
              <ArrowUpRight />
            </button>
          </div>
        </fieldset>
      </form>
    </Modal>
  );
}
