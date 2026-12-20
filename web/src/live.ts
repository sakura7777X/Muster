import { useEffect } from "react";

export function useWorkspaceEvents(active: boolean) {
  useEffect(() => {
    if (!active) return;
    let stopped = false,
      delay = 750;
    let retry: ReturnType<typeof setTimeout>,
      signal: ReturnType<typeof setTimeout>;
    let ws: WebSocket;
    const notify = () => {
      clearTimeout(signal);
      signal = setTimeout(
        () => window.dispatchEvent(new Event("muster-change")),
        150,
      );
    };
    const connect = () => {
      const url = new URL("./api/v1/ws", document.baseURI);
      url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
      ws = new WebSocket(url);
      ws.onopen = () => {
        delay = 750;
        notify();
        window.dispatchEvent(new Event("muster-drive"));
      };
      ws.onmessage = ({ data }) => {
        if (data === "workspace" || data === "devices") notify();
        if (data === "drive") window.dispatchEvent(new Event("muster-drive"));
      };
      ws.onclose = () => {
        if (!stopped) {
          retry = setTimeout(connect, delay);
          delay = Math.min(delay * 2, 30000);
        }
      };
    };
    connect();
    return () => {
      stopped = true;
      clearTimeout(retry);
      clearTimeout(signal);
      ws.onopen = null;
      ws.onmessage = null;
      ws.close();
    };
  }, [active]);
}
