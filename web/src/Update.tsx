import { useEffect, useState } from "react";
import { Download } from "lucide-react";
import { api } from "./api";

type Offer = { sequence: number; version: string };

/**
 * Desktop only. A new release is announced here and installed only after the
 * owner confirms in a native dialog; the shell verifies the publisher's signature.
 */
export function UpdateBanner() {
  const desktop = window.musterDesktop;
  const [offer, setOffer] = useState<Offer>();
  const [state, setState] = useState("");
  useEffect(() => {
    if (!desktop) return;
    const check = () =>
      api<{ update: Offer | null }>(
        `updates/check?artifact=desktop&platform=${desktop.platform}&version=${desktop.version}`,
      )
        .then((v) => setOffer(v.update ?? undefined))
        .catch(() => {});
    check();
    const timer = setInterval(check, 30 * 60 * 1000);
    const failed = (e: Event) =>
      setState((e as CustomEvent<{ error: string }>).detail.error);
    window.addEventListener("muster-update", failed);
    return () => {
      clearInterval(timer);
      window.removeEventListener("muster-update", failed);
    };
  }, [desktop]);
  if (!desktop || !offer) return null;
  const windows = desktop.platform.startsWith("windows");
  return (
    <div className="update-banner" role="status">
      <Download />
      <span>
        发现新版本 v{offer.version}
        <small>
          {state && state !== "working"
            ? state
            : windows
              ? `当前 v${desktop.version} · 验证签名后替换并自动重新打开`
              : `当前 v${desktop.version} · 请下载新版 Muster.app 替换`}
        </small>
      </span>
      {windows && (
        <button
          className="primary"
          disabled={state === "working"}
          onClick={() => {
            setState("working");
            window.ipc?.postMessage(
              JSON.stringify({ local: "update", ...offer }),
            );
            // The shell answers only on failure; a declined dialog simply re-enables.
            setTimeout(
              () => setState((s) => (s === "working" ? "" : s)),
              20000,
            );
          }}
        >
          {state === "working" ? "正在更新…" : "立即更新"}
        </button>
      )}
    </div>
  );
}
