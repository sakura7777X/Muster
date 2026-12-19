import { useEffect, useState } from "react";
import { FileUp } from "lucide-react";

export function DropFiles({
  receive,
  hint,
}: {
  receive: (file: File) => void;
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
        data.files.length !== 1 ||
        data.items[0]?.webkitGetAsEntry?.()?.isDirectory
      ) {
        setError("一次请拖入一个文件，不支持文件夹。");
        return;
      }
      setError("");
      receive(data.files[0]);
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
