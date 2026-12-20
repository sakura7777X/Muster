import { useRef, useState } from "react";
import { ArrowUpRight, Paperclip } from "lucide-react";
import { describe, publish, title, type Me, type Space } from "./api";
import type { Draft } from "./Dialogs";

export function SpaceComposer({
  me,
  space,
  expand,
  sent,
}: {
  me: Me;
  space: Space;
  expand: (d: Draft) => void;
  sent: () => void;
}) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const key = useRef(crypto.randomUUID());
  const form = useRef<HTMLFormElement>(null);
  const more = (files?: File[]) =>
    expand({ kind: "post", space: space.id, text, files });
  return (
    <form
      className="space-composer"
      ref={form}
      onSubmit={async (e) => {
        e.preventDefault();
        if (busy || !text.trim()) return;
        setBusy(true);
        setError("");
        try {
          await publish({ space: space.id, text }, null, key.current);
          setText("");
          key.current = crypto.randomUUID();
          sent();
        } catch (err) {
          setError(describe(err));
        } finally {
          setBusy(false);
        }
      }}
    >
      <label htmlFor="space-message">发到 {title(space, me)}</label>
      <textarea
        id="space-message"
        rows={2}
        maxLength={4000}
        value={text}
        disabled={busy}
        placeholder="写消息，或粘贴截图…"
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
            more(files);
          }
        }}
      />
      <div className="between">
        <button
          className="ghost"
          type="button"
          disabled={busy}
          onClick={() => more()}
        >
          <Paperclip /> 附件 / 待办
        </button>
        <button className="primary" disabled={busy || !text.trim()}>
          {busy ? "发送中…" : "发送消息"}
          <ArrowUpRight />
        </button>
      </div>
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </form>
  );
}
