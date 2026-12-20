import { useEffect, useState } from "react";

// Render only text and React elements. Messages cannot introduce raw HTML,
// remote images, or automatically followed links.
export function MessageBody({ text }: { text: string }) {
  const chunks = text.split(/(```[^\n]*\n[\s\S]*?(?:```|$))/g);
  return (
    <div className="body">
      {chunks.map((part, i) => {
        if (part.startsWith("```") && part.includes("\n")) {
          const end = part.indexOf("\n"),
            language = part.slice(3, end).trim().slice(0, 30);
          return (
            <div className="code-block" key={i}>
              <small>{language || "CODE"}</small>
              <pre className="message-code">
                <code>{part.slice(end + 1).replace(/```$/, "")}</code>
              </pre>
            </div>
          );
        }
        return (
          <span key={i}>
            {part
              .split(/(`[^`\n]+`|\*\*[^*\n]+\*\*)/g)
              .map((s, j) =>
                j % 2 === 0 ? (
                  s
                ) : s.startsWith("`") ? (
                  <code key={j}>{s.slice(1, -1)}</code>
                ) : (
                  <strong key={j}>{s.slice(2, -2)}</strong>
                ),
              )}
          </span>
        );
      })}
    </div>
  );
}

export const canPreviewImage = (name: string, size: number) =>
  size > 0 && size <= 4 * 1024 * 1024 && /\.(png|jpe?g|webp)$/i.test(name);
export function ImagePreview({
  name,
  url,
  size,
}: {
  name: string;
  url: string;
  size: number;
}) {
  const [shown, setShown] = useState(false),
    [src, setSrc] = useState(""),
    [error, setError] = useState(false);
  useEffect(() => {
    if (!shown) return;
    const ac = new AbortController();
    let local = "";
    setError(false);
    setSrc("");
    async function read() {
      const r = await fetch(url, { signal: ac.signal });
      if (!r.ok || Number(r.headers.get("content-length")) !== size)
        throw Error();
      const bytes = new Uint8Array(await r.arrayBuffer());
      const header = Array.from(bytes.subarray(0, 12));
      const mime = [137, 80, 78, 71, 13, 10, 26, 10].every(
        (v, i) => v === header[i],
      )
        ? "image/png"
        : header[0] === 255 && header[1] === 216 && header[2] === 255
          ? "image/jpeg"
          : String.fromCharCode(...header.slice(0, 4)) === "RIFF" &&
              String.fromCharCode(...header.slice(8, 12)) === "WEBP"
            ? "image/webp"
            : "";
      if (!mime || bytes.length !== size) throw Error();
      if (!ac.signal.aborted) {
        local = URL.createObjectURL(new Blob([bytes], { type: mime }));
        setSrc(local);
      }
    }
    read().catch(() => {
      if (!ac.signal.aborted) setError(true);
    });
    return () => {
      ac.abort();
      if (local) URL.revokeObjectURL(local);
    };
  }, [shown, url, size]);
  return (
    <div className="image-preview">
      <button aria-expanded={shown} onClick={() => setShown(!shown)}>
        {shown ? "收起图片" : "预览图片"}
      </button>
      {shown &&
        (error ? (
          <small>预览不可用，请下载原件。</small>
        ) : src ? (
          <img src={src} alt={name} onError={() => setError(true)} />
        ) : (
          <small>读取中…</small>
        ))}
    </div>
  );
}
