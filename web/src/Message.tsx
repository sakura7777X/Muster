import {
  Check,
  ChevronRight,
  Download,
  FileText,
  Reply,
  Trash2,
} from "lucide-react";
import { bytes, title, when, type Me, type Message, type Space } from "./api";
import type { Draft } from "./Dialogs";
import { canPreviewImage, ImagePreview, MessageBody } from "./MessageBody";
import { Avatar } from "./Avatar";

type Props = {
  message: Message;
  previous?: Message;
  inbox: boolean;
  me: Me;
  archive: boolean;
  space?: Space;
  busy: boolean;
  compose: (draft: Draft) => void;
  act: (m: Message, type: string) => void;
  thread: (id: number) => void;
};
export function Card({
  message: m,
  previous,
  inbox,
  me,
  archive,
  space,
  busy,
  compose,
  act,
  thread,
}: Props) {
  const t = m.task,
    file = m.file;
  const author = m.sender_id === me.name;
  const open = t && (t.status === "open" || t.status === "claimed");
  const mine = t?.assignee === me.name,
    here = t?.device === me.device;
  const reply = (action?: Draft["action"]) =>
    compose({ kind: "post", reply: m, action });
  const joined =
    previous &&
    previous.sender_id === m.sender_id &&
    previous.unread === m.unread &&
    m.created - previous.created < 300 &&
    new Date(m.created * 1000).toDateString() ===
      new Date(previous.created * 1000).toDateString() &&
    !m.reply &&
    !m.file &&
    !m.task &&
    !previous.reply &&
    !previous.file &&
    !previous.task;
  const timestamp = when(m.created);
  return (
    <article
      className={`card ${m.unread ? "unread" : ""} ${joined ? "joined" : ""}`}
      aria-label={joined ? `${m.sender_id} · ${timestamp}` : undefined}
    >
      <header>
        {!joined && (
          <>
            <Avatar name={m.sender_id} />
            <div className="byline">
              <b>{m.sender_id}</b>
              <span>
                {space?.kind === "dm" && !author
                  ? "私信"
                  : space
                    ? title(space, me)
                    : m.title}
              </span>
            </div>
          </>
        )}
        <time
          title={timestamp}
          dateTime={new Date(m.created * 1000).toISOString()}
        >
          {!joined && <span>{timestamp.slice(0, -5)}</span>}
          {timestamp.slice(-5)}
        </time>
      </header>
      {m.reply && (
        <button className="quote" onClick={() => thread(m.reply!)}>
          ↳ {m.quoted || `消息 #${m.reply}`}
        </button>
      )}
      {m.text && (
        <>
          {!archive && /^muster:file:\d+\n/.test(m.text) ? (
            <a
              className="body drive-reference"
              download
              href={`./api/v1/drive/nodes/${m.text.split("\n")[0].slice(12)}`}
            >
              网盘文件 · {m.text.slice(m.text.indexOf("\n") + 1)}
            </a>
          ) : (
            <MessageBody text={m.text.trimEnd()} />
          )}
        </>
      )}
      {!m.text && archive && <small>仅附件 · 查阅模式不展示文件</small>}
      {file && (
        <div className="attachment">
          <FileText />
          <span>
            {file.name}
            <small>{file.removed ? "已移除" : bytes(file.size)}</small>
          </span>
          {file.removed && author && (
            <>
              <button disabled={busy} onClick={() => act(m, "restore")}>
                恢复附件
              </button>
              <button disabled={busy} onClick={() => act(m, "purge")}>
                彻底删除
              </button>
            </>
          )}
          {!file.removed && (
            <>
              <a
                className="icon"
                aria-label="下载附件"
                href={`./api/v1/files/${m.id}`}
                download={file.name}
              >
                <Download />
              </a>
              {author && (
                <button
                  disabled={busy}
                  className="icon"
                  aria-label="移除附件"
                  onClick={() => act(m, "remove")}
                >
                  <Trash2 />
                </button>
              )}
            </>
          )}
        </div>
      )}
      {!archive &&
        file &&
        !file.removed &&
        canPreviewImage(file.name, file.size) && (
          <ImagePreview
            name={file.name}
            size={file.size}
            url={`./api/v1/files/${m.id}`}
          />
        )}
      {t && (
        <div className={`task ${open ? "ongoing" : ""}`}>
          <div>
            <b>
              {t.review
                ? "恢复后需核对"
                : {
                    open: "待领取",
                    claimed: "处理中",
                    done: "已完成",
                    returned: "已退回",
                    cancelled: "已取消",
                  }[t.status]}
            </b>{" "}
            · {t.assignee}
            {open && !t.present && "（已离开）"}
            {open && t.stale && " · 进度待核对"}
            {open && t.claimed_at && (
              <small>
                {t.label} · {when(t.claimed_at)} 领取
              </small>
            )}
          </div>
          {m.latest_reply && (
            <button className="progress" onClick={() => thread(m.id)}>
              最近回复：{m.latest_reply}
            </button>
          )}
          {open && !archive && (mine || author) && (
            <fieldset className="buttons" disabled={busy}>
              {t.review ? (
                <button onClick={() => act(m, "confirm")}>
                  已核对实际进度
                </button>
              ) : (
                <>
                  {mine && t.status === "open" && (
                    <button onClick={() => act(m, "claim")}>领取</button>
                  )}
                  {mine &&
                    t.status === "claimed" &&
                    (here ? (
                      <button onClick={() => reply("done")}>提交结果</button>
                    ) : (
                      <button onClick={() => act(m, "resume")}>换机接续</button>
                    ))}
                  {mine && (here || t.status === "open") && (
                    <button onClick={() => reply("return")}>退回</button>
                  )}
                  {author && (
                    <button onClick={() => reply("cancel")}>取消待办</button>
                  )}
                </>
              )}
            </fieldset>
          )}
        </div>
      )}
      <footer>
        {m.replies > 0 && (
          <button onClick={() => thread(m.id)}>
            {m.replies} 条回复
            <ChevronRight />
          </button>
        )}
        {!archive && (
          <>
            {m.unread && (
              <button
                disabled={busy}
                title="标记本空间到这一条为已读"
                onClick={() => act(m, "read")}
              >
                <Check />
                读至此处
              </button>
            )}
            <button onClick={() => reply()} aria-label="回复" title="回复">
              <Reply />
              {!inbox && "回复"}
            </button>
          </>
        )}
      </footer>
    </article>
  );
}
