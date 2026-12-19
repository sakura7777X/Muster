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
  file?: File;
  space?: number;
  reply?: Message;
  action?: "done" | "cancel" | "return";
};
export type Project = { kind: "project"; space?: Space };
type Props = { me: Me; close: () => void; success: (space: number) => void };

function Modal({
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
  const [body, setBody] = useState("");
  const [assign, setAssign] = useState("");
  const [file, setFile] = useState<File | null>(draft.file ?? null);
  const picker = useRef<HTMLInputElement>(null);
  const s = me.spaces.find((v) => v.id === space);
  const { busy, error, submit, changed } = useSubmit();
  const heading = action
    ? { done: "提交结果并完成", cancel: "取消待办", return: "退回待办" }[action]
    : reply
      ? "回复消息"
      : "新消息";
  const tooBig = file && file.size > me.max_file;
  return (
    <Modal heading={heading} close={close} busy={busy}>
      <DropFiles
        hint={
          busy ? "正在发送，请稍候" : file ? "松开替换附件" : "松开添加附件"
        }
        receive={(f) => {
          if (!busy) {
            changed();
            setFile(f);
            if (picker.current) picker.current.value = "";
          }
        }}
      />
      <form
        onChange={changed}
        onSubmit={(e) =>
          submit(e, async (key) => {
            await publish(
              {
                space,
                text: body,
                assign: assign || null,
                reply: reply?.id,
                action,
                version: action ? reply?.task?.version : undefined,
              },
              file,
              key,
            );
            success(space);
          })
        }
      >
        <fieldset disabled={busy}>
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
              required={!!action || !file}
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
            onChange={(e) => setFile(e.target.files?.[0] ?? null)}
          />
          {file && (
            <div className="attachment">
              <Paperclip />
              <span>
                {file.name} · {bytes(file.size)}
              </span>
              <button
                type="button"
                className="icon"
                aria-label="取消附件"
                onClick={() => {
                  setFile(null);
                  picker.current!.value = "";
                  changed();
                }}
              >
                <X />
              </button>
            </div>
          )}
          {tooBig && <p className="error">附件不能超过 {bytes(me.max_file)}</p>}
          {error && (
            <p role="alert" className="error">
              {error}
            </p>
          )}
          <div className="between actions">
            <button
              className="ghost"
              type="button"
              onClick={() => picker.current?.click()}
            >
              <Paperclip />
              {file ? "替换附件" : "选择或拖入附件"}
            </button>
            <button
              className="primary"
              type="submit"
              disabled={!s || !!tooBig || (!body.trim() && (!file || !!action))}
            >
              {busy
                ? "提交中…"
                : action
                  ? heading
                  : assign
                    ? "发送待办"
                    : "发送"}
              <ArrowUpRight />
            </button>
          </div>
        </fieldset>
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
          {me.members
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
