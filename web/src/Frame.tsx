import { useEffect, useState } from "react";

declare global {
  interface Window {
    musterFrame?: boolean;
    ipc?: { postMessage: (command: string) => void };
  }
}

export function Frame() {
  const [max, setMax] = useState(false);
  useEffect(() => {
    const update = (event: Event) =>
      setMax((event as CustomEvent<boolean>).detail);
    window.addEventListener("muster-resize", update);
    return () => window.removeEventListener("muster-resize", update);
  }, []);
  return (
    <div className="caption-controls">
      {[
        ["minimize", "最小化", "M0 5h10"],
        [
          "maximize",
          max ? "还原" : "最大化",
          max ? "M2.5 2.5v-2h7v7h-2M.5 2.5h7v7h-7z" : "M.5.5h9v9h-9z",
        ],
        ["close", "关闭窗口", "M.5.5l9 9M9.5.5l-9 9"],
      ].map(([command, label, d]) => (
        <button
          key={command}
          title={label}
          aria-label={label}
          onClick={() => window.ipc?.postMessage(command)}
        >
          <svg
            width="10"
            height="10"
            viewBox="0 0 10 10"
            fill="none"
            stroke="currentColor"
          >
            <path d={d} />
          </svg>
        </button>
      ))}
    </div>
  );
}
