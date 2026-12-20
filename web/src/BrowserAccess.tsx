import { type FormEvent, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import {
  ArrowRight,
  Check,
  Clipboard,
  Copy,
  Eye,
  EyeOff,
  KeyRound,
  LoaderCircle,
  X,
} from "lucide-react";
import { EclipseToggle } from "./components/eclipse-toggle";
import { api, ApiError, describe } from "./api";

export function Brand() {
  return (
    <div className="brand">
      <img src="./mark.svg" width="30" height="30" alt="" />
      Muster
    </div>
  );
}

function browserName() {
  const ua = navigator.userAgent;
  const system =
    /iPhone|iPad|Android|Windows|Mac|Linux/.exec(ua)?.[0] ?? "设备";
  const browser = /Edg\//.test(ua)
    ? "Edge"
    : /Firefox|FxiOS/.test(ua)
      ? "Firefox"
      : /Chrome|CriOS/.test(ua)
        ? "Chrome"
        : /Safari/.test(ua)
          ? "Safari"
          : "浏览器";
  return `${system} · ${browser}`;
}

export function Login({
  onLogin,
  expired,
  locked,
  onRebind,
}: {
  onLogin: () => void;
  expired: boolean;
  locked: boolean;
  onRebind: () => void;
}) {
  const [pin, setPin] = useState("");
  const [key, setKey] = useState("");
  const [show, setShow] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(
    expired ? "登录已过期或已解绑，请重新生成密钥。" : "",
  );
  function update(value: string) {
    setKey(value.replace(/[\s-]+/g, "").toLowerCase());
    setError("");
  }
  async function submit(e: FormEvent) {
    e.preventDefault();
    if (busy) return;
    if (!locked && !/^[a-f0-9]{64}$/.test(key))
      return setError("请粘贴完整的 64 位网页密钥。");
    if (!/^\d{6,12}$/.test(pin)) return setError("请输入 6–12 位数字 PIN。");
    setBusy(true);
    setError("");
    try {
      if (locked) await api("web/unlock", { pin });
      else await api("web/bind", { key, pin, label: browserName() });
      setKey("");
      setPin("");
      onLogin();
    } catch (err) {
      setError(describe(err));
      setPin("");
    } finally {
      setBusy(false);
    }
  }
  return (
    <main className="entry sky-center">
      <header>
        <Brand />
        <EclipseToggle />
      </header>
      <form
        className="gate satin animate-fade-up"
        autoComplete="off"
        onSubmit={submit}
      >
        <div className="login-title">
          <span className="raised stamp">
            <KeyRound />
          </span>
          <div>
            <h1>{locked ? "工作区已锁定" : "绑定浏览器"}</h1>
            <p>
              {locked
                ? "这台浏览器已登记，只需要成员 PIN。"
                : "密钥只用一次，闲置后用 PIN 解锁。"}
            </p>
          </div>
        </div>
        {!locked && (
          <>
            <div className="between">
              <label htmlFor="webkey">一次性密钥</label>
              <small className="tnum">{key.length} / 64</small>
            </div>
            <div className="control">
              <input
                id="webkey"
                type="password"
                placeholder="粘贴 64 位网页密钥"
                required
                autoCapitalize="none"
                spellCheck={false}
                value={key}
                onChange={(e) => update(e.target.value)}
              />
              <button
                className="icon"
                type="button"
                title="粘贴"
                aria-label="粘贴"
                onClick={async () => {
                  try {
                    update(await navigator.clipboard.readText());
                  } catch {
                    setError("请在输入框内手动粘贴。");
                  }
                }}
              >
                <Clipboard />
              </button>
            </div>
          </>
        )}
        <label htmlFor="pin">PIN 码</label>
        <div className="control">
          <input
            id="pin"
            type={show ? "text" : "password"}
            inputMode="numeric"
            required
            autoComplete="off"
            maxLength={12}
            placeholder="输入预设的 PIN 码"
            value={pin}
            onChange={(e) => {
              setPin(e.target.value.replace(/\D/g, ""));
              setError("");
            }}
          />
          <button
            type="button"
            aria-label={show ? "隐藏 PIN" : "显示 PIN"}
            className="icon"
            onClick={() => setShow(!show)}
          >
            {show ? <EyeOff /> : <Eye />}
          </button>
        </div>
        {error && (
          <p className="error" role="alert">
            {error}
          </p>
        )}
        <button className="primary" disabled={busy}>
          {busy ? (
            <>
              <LoaderCircle className="spin" />
              验证中
            </>
          ) : (
            <>
              {locked ? "解锁工作区" : "进入工作区"}
              <ArrowRight />
            </>
          )}
        </button>
        {locked ? (
          <button
            type="button"
            className="ghost"
            disabled={busy}
            onClick={async () => {
              if (!window.confirm("忘记这个浏览器？下次进入需要新的网页密钥。"))
                return;
              setBusy(true);
              try {
                await api("logout", {});
                onRebind();
              } catch (err) {
                if (err instanceof ApiError && err.status === 401) onRebind();
                else setError(describe(err));
              } finally {
                setBusy(false);
              }
            }}
          >
            解除本机绑定
          </button>
        ) : (
          <p className="guide">
            在已登记的 Windows
            客户端，点「网页密钥」获取。请只在自己的设备上绑定。
          </p>
        )}
      </form>
    </main>
  );
}

export function BrowserKey({ close }: { close: () => void }) {
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState("");
  const [error, setError] = useState("");
  const url = new URL("./", location.href).href;
  async function generate() {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      setKey((await api<{ key: string }>("web/key", {})).key);
    } catch (err) {
      setError(describe(err));
    } finally {
      setBusy(false);
    }
  }
  async function copy(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(text);
      setError("");
    } catch {
      setError("请选中内容手动复制。");
    }
  }
  return (
    <Dialog.Root
      open
      onOpenChange={(open) => {
        if (!open && !busy) close();
      }}
    >
      <Dialog.Portal>
        <Dialog.Overlay className="veil" />
        <Dialog.Content className="key-dialog satin">
          <div className="between">
            <Dialog.Title>网页密钥</Dialog.Title>
            <Dialog.Close aria-label="关闭" className="icon" disabled={busy}>
              <X />
            </Dialog.Close>
          </div>
          <Dialog.Description>
            用自己的浏览器打开下面的网址，粘贴密钥并输入预设
            PIN。不要把密钥发给别人。
          </Dialog.Description>
          <div className="key-line">
            <span>{url}</span>
            <button
              className="icon"
              aria-label="复制网址"
              title="复制网址"
              onClick={() => copy(url)}
            >
              {copied === url ? <Check /> : <Copy />}
            </button>
          </div>
          {key ? (
            <>
              <div className="key-text">{key}</div>
              <button className="primary" onClick={() => copy(key)}>
                {copied === key ? (
                  <>
                    <Check />
                    已复制密钥
                  </>
                ) : (
                  <>
                    <Copy />
                    复制密钥
                  </>
                )}
              </button>
              <small>24 小时内有效，只能用一次。关闭后不再显示。</small>
            </>
          ) : (
            <>
              <button className="primary" disabled={busy} onClick={generate}>
                <KeyRound />
                {busy ? "生成中…" : "生成一次性密钥"}
              </button>
              <small>
                新密钥会替换上次未使用的密钥，不影响已绑定的浏览器。
              </small>
            </>
          )}
          {error && (
            <p className="error" role="alert">
              {error}
            </p>
          )}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
