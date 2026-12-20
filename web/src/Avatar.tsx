import {
  createContext,
  useContext,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import {
  Globe2,
  ImagePlus,
  Laptop,
  Minus,
  Plus,
  RotateCcw,
  Server,
  Smartphone,
} from "lucide-react";
import { api, describe, type Me } from "./api";
import { Modal } from "./Dialogs";
import "./avatar.css";

export const Portraits = createContext<Me["avatars"]>({});

export function Avatar({ name }: { name: string }) {
  const revision = useContext(Portraits)[name];
  const [failed, setFailed] = useState<string>();
  const initial = Array.from(name)[0]?.toUpperCase() || "?";
  return (
    <span
      aria-hidden
      className={`avatar tint${(name.codePointAt(0) ?? 0) % 5}`}
    >
      {typeof revision === "string" && revision !== failed ? (
        <img
          src={`./api/v1/avatars/${encodeURIComponent(revision)}`}
          alt=""
          onError={() => setFailed(revision)}
        />
      ) : (
        initial
      )}
    </span>
  );
}

type Device = Me["devices"][number];
/** A computer's picture: the one its owner chose, else an icon for what it is. */
export function DeviceMark({ device: d }: { device?: Device }) {
  const [failed, setFailed] = useState<string>();
  const Icon =
    !d || d.icon === "server"
      ? Server
      : d.icon === "phone" || /iPhone|Android/.test(d.enrolled_label)
        ? Smartphone
        : d.kind === "web" || d.icon === "globe"
          ? Globe2
          : Laptop;
  return (
    <div className="node-mark" aria-hidden>
      {d?.avatar && d.avatar !== failed ? (
        <img
          src={`./api/v1/avatars/${encodeURIComponent(d.avatar)}`}
          alt=""
          onError={() => setFailed(d.avatar!)}
        />
      ) : (
        <Icon />
      )}
    </div>
  );
}

const side = 160;
const center = { x: 0, y: 0, zoom: 1 };
type Crop = typeof center;

function bound(image: HTMLImageElement, crop: Crop) {
  const scale = crop.zoom / Math.min(image.naturalWidth, image.naturalHeight);
  const clamp = (n: number, dim: number) => {
    const limit = Math.max(0, (dim * scale - 1) / 2);
    return Math.min(limit, Math.max(-limit, n));
  };
  return {
    x: clamp(crop.x, image.naturalWidth),
    y: clamp(crop.y, image.naturalHeight),
    zoom: crop.zoom,
  };
}

function pixels(canvas: HTMLCanvasElement) {
  const data = canvas.getContext("2d")!.getImageData(0, 0, side, side).data;
  let raw = "";
  for (let at = 0; at < data.length; at += 4096)
    raw += String.fromCharCode(...data.subarray(at, at + 4096));
  return btoa(raw);
}

export function AvatarEditor({
  me,
  device,
  close,
  saved,
}: {
  me: Me;
  /** Edit this computer's picture instead of the member's own. */
  device?: Device;
  close: () => void;
  saved: () => void;
}) {
  const existing = device
    ? !!device.avatar
    : typeof me.avatars?.[me.name] === "string";
  const current = device ? (
    <DeviceMark device={device} />
  ) : (
    <Avatar name={me.name} />
  );
  const blank = device ? (
    <DeviceMark device={{ ...device, avatar: null }} />
  ) : (
    <Portraits value={{}}>
      <Avatar name={me.name} />
    </Portraits>
  );
  const [image, setImage] = useState<HTMLImageElement>();
  const [crop, setCrop] = useState(center);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [reset, setReset] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const drag = useRef<{ x: number; y: number; start: Crop } | null>(null);

  useLayoutEffect(() => {
    if (!image || !canvas.current) return;
    const ctx = canvas.current.getContext("2d")!;
    const width = Math.min(image.naturalWidth, image.naturalHeight) / crop.zoom;
    ctx.imageSmoothingQuality = "high";
    ctx.clearRect(0, 0, side, side);
    ctx.drawImage(
      image,
      (image.naturalWidth - width) / 2 - crop.x * width,
      (image.naturalHeight - width) / 2 - crop.y * width,
      width,
      width,
      0,
      0,
      side,
      side,
    );
  }, [image, crop]);

  async function select(file: File) {
    if (busy) return;
    if (
      !["image/jpeg", "image/png", "image/webp"].includes(file.type) ||
      file.size > 12 * 1024 * 1024
    ) {
      setError("请选择不超过 12 MiB 的 JPG、PNG 或 WebP 图片。");
      return;
    }
    setBusy(true);
    setError("");
    const source = URL.createObjectURL(file);
    try {
      const next = new Image();
      next.src = source;
      await next.decode();
      if (
        !next.naturalHeight ||
        next.naturalHeight * next.naturalWidth > 40_000_000
      )
        throw Error();
      setReset(false);
      setCrop(center);
      setImage(next);
    } catch {
      setError("无法读取这张图片，请换一张尺寸较小的照片。");
    } finally {
      URL.revokeObjectURL(source);
      setBusy(false);
    }
  }

  async function submit() {
    if (busy || (!reset && !canvas.current)) return;
    setBusy(true);
    setError("");
    try {
      await api(
        device ? `devices/${device.id}/avatar` : "me/avatar",
        reset ? "reset" : { pixels: pixels(canvas.current!) },
      );
      saved();
    } catch (err) {
      setError(describe(err));
      setBusy(false);
    }
  }
  return (
    <Modal heading={device ? "设备头像" : "更换头像"} close={close} busy={busy}>
      <section
        className="avatar-editor"
        onDragOver={(e) => e.preventDefault()}
        onDrop={(e) => {
          e.preventDefault();
          if (e.dataTransfer.files[0]) void select(e.dataTransfer.files[0]);
        }}
      >
        <div className="portrait-stage">
          {image ? (
            <canvas
              ref={canvas}
              width={side}
              height={side}
              tabIndex={0}
              aria-label="头像裁剪区域，拖动或用方向键移动"
              onPointerDown={(e) => {
                if (busy || !e.isPrimary) return;
                e.currentTarget.setPointerCapture(e.pointerId);
                drag.current = { x: e.clientX, y: e.clientY, start: crop };
              }}
              onLostPointerCapture={() => {
                drag.current = null;
              }}
              onPointerMove={(e) => {
                const d = drag.current;
                if (!d || !e.isPrimary || busy) return;
                const size = e.currentTarget.clientWidth;
                setCrop(
                  bound(image, {
                    ...d.start,
                    x: d.start.x + (e.clientX - d.x) / size,
                    y: d.start.y + (e.clientY - d.y) / size,
                  }),
                );
              }}
              onKeyDown={(e) => {
                const delta: Record<string, number[]> = {
                  ArrowUp: [0, -1],
                  ArrowDown: [0, 1],
                  ArrowLeft: [-1, 0],
                  ArrowRight: [1, 0],
                };
                if (!Object.hasOwn(delta, e.key) || busy) return;
                e.preventDefault();
                const [x, y] = delta[e.key];
                setCrop(
                  bound(image, {
                    ...crop,
                    x: crop.x + x * 0.03,
                    y: crop.y + y * 0.03,
                  }),
                );
              }}
            />
          ) : (
            <button
              aria-label="选择头像原图"
              disabled={busy}
              onClick={() => picker.current?.click()}
            >
              {reset ? blank : current}
            </button>
          )}
          <b>{device?.label ?? me.name}</b>
          <p>
            {image
              ? "拖动照片调整位置，滑动缩放"
              : reset
                ? "保存后恢复默认头像"
                : device
                  ? "能看到这台设备的成员都会看到这张图"
                  : "照片将同步到使用这个账号的所有设备"}
          </p>
        </div>
        {image && (
          <div className="avatar-zoom">
            <Minus />
            <input
              type="range"
              aria-label="缩放头像"
              min="1"
              max="4"
              step=".01"
              disabled={busy}
              value={crop.zoom}
              onChange={(e) => {
                const zoom = Number(e.target.value);
                setCrop(
                  bound(image, {
                    zoom,
                    x: (crop.x * zoom) / crop.zoom,
                    y: (crop.y * zoom) / crop.zoom,
                  }),
                );
              }}
            />
            <Plus />
            <button
              className="icon"
              disabled={busy}
              aria-label="重置裁剪"
              onClick={() => setCrop(center)}
            >
              <RotateCcw />
            </button>
          </div>
        )}
        <input
          hidden
          type="file"
          ref={picker}
          accept="image/png,image/jpeg,image/webp"
          onChange={(e) => {
            const file = e.target.files?.[0];
            if (file) void select(file);
            e.target.value = "";
          }}
        />
        <button
          className="ghost"
          disabled={busy}
          onClick={() => picker.current?.click()}
        >
          <ImagePlus />
          选择照片
        </button>
        <p>支持 JPG、PNG、WebP。只上传裁剪后的小图，不上传原件。</p>
        {error && (
          <p role="alert" className="error">
            {error}
          </p>
        )}
        <div className="between">
          {existing && !reset && (
            <button
              disabled={busy}
              onClick={() => {
                setImage(undefined);
                setError("");
                setReset(true);
              }}
            >
              恢复默认
            </button>
          )}
          <button
            className="primary"
            disabled={busy || (!image && !reset)}
            onClick={submit}
          >
            {busy ? "处理中…" : "保存头像"}
          </button>
        </div>
      </section>
    </Modal>
  );
}
