import { useEffect, useState } from "react";
import { FileUp } from "lucide-react";

export function DropFiles({
  receive,
  hint,
}: {
  receive: (files: File[]) => void;
  hint: string;
}) {
  const [over, setOver] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    const dragging = (e: DragEvent) => {
      if (!e.dataTransfer?.types.includes("Files")) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = "copy";
      setOver(true);
    };
    const leave = (e: DragEvent) => {
      if (!e.relatedTarget) setOver(false);
    };
    const drop = (e: DragEvent) => {
      setOver(false);
      const data = e.dataTransfer;
      if (!data?.types.includes("Files")) return;
      e.preventDefault();
      if (
        !data.files.length ||
        Array.from(data.items).some(
          (item) => item.webkitGetAsEntry?.()?.isDirectory,
        )
      ) {
        setError("聊天只接受文件。要保留整个文件夹，请拖入「文件库」后引用。");
        return;
      }
      setError("");
      receive(Array.from(data.files));
    };
    window.addEventListener("dragover", dragging);
    window.addEventListener("dragleave", leave);
    window.addEventListener("drop", drop);
    return () => {
      window.removeEventListener("dragover", dragging);
      window.removeEventListener("dragleave", leave);
      window.removeEventListener("drop", drop);
    };
  }, [receive]);
  useEffect(() => {
    if (!error) return;
    const timer = setTimeout(() => setError(""), 3500);
    return () => clearTimeout(timer);
  }, [error]);
  return over || error ? (
    <div className="drop-zone" role="status">
      <FileUp />
      {over ? hint : error}
    </div>
  ) : null;
}
