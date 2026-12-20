import { api, ApiError } from "./api";

type Offer = {
  upload: string;
  offset: number;
  chunk: number;
  block?: number;
  window?: number;
  parts?: number[];
  node?: number;
};
type Ack = {
  offset: number;
  accepted?: number;
  status?: number;
  error?: string;
};
export type Progress = {
  status: string;
  upload?: string;
  done?: number;
  sent?: number;
  rate?: number;
  lanes?: number;
  elapsed?: number;
  hashPercent?: number;
  retries?: number;
};

export function hashFile(
  file: File,
  signal: AbortSignal,
  progress: (percent: number) => void,
) {
  signal.throwIfAborted();
  return new Promise<string>((resolve, reject) => {
    const worker = new Worker(new URL("./hash.worker.ts", import.meta.url), {
      type: "module",
    });
    const clear = () => {
      worker.terminate();
      signal.removeEventListener("abort", abort);
    };
    const abort = () => {
      clear();
      reject(signal.reason);
    };
    const failed = () => {
      clear();
      reject(Error("无法校验文件，请重新选择原件"));
    };
    signal.addEventListener("abort", abort, { once: true });
    worker.onerror = failed;
    worker.onmessage = ({ data }) => {
      if (data.error) failed();
      else if (data.sha) {
        clear();
        resolve(data.sha);
      } else progress(data.percent);
    };
    worker.postMessage(file);
  });
}

function validate(ack: Ack, end: number, size: number, parallel: boolean) {
  if (ack.status) {
    if (ack.status === 423) window.dispatchEvent(new Event("muster-locked"));
    throw new ApiError(ack.status, ack.error || "", null);
  }
  if (
    !Number.isSafeInteger(ack.offset) ||
    ack.offset < 0 ||
    ack.offset > size ||
    (parallel ? ack.accepted : ack.offset) !== end
  )
    throw new Error("服务器未确认分片，请继续传输");
  return ack.offset;
}

// A lane has at most one unacknowledged block. The prefix is a little-endian
// byte offset. Failed upgrades and lost acknowledgements fall back to PUT.
class Lane {
  private socket?: WebSocket;
  private fallback = false;
  constructor(
    private route: string,
    private signal: AbortSignal,
  ) {}
  close() {
    this.socket?.close();
    this.socket = undefined;
  }
  private frame(offset: number, body: Blob, inFlight: (n: number) => void) {
    return new Promise<Ack>((resolve, reject) => {
      const url = new URL(`./api/v1/${this.route}/stream`, document.baseURI);
      url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
      const ws = (this.socket ??= new WebSocket(url));
      let timer: ReturnType<typeof setTimeout>;
      let drain: ReturnType<typeof setInterval>;
      const clear = () => {
        clearTimeout(timer);
        clearInterval(drain);
        ws.onopen = ws.onmessage = ws.onclose = ws.onerror = null;
        this.signal.removeEventListener("abort", fail);
      };
      const fail = () => {
        clear();
        this.close();
        reject(new Error("通道中断"));
      };
      const send = () => {
        clearTimeout(timer);
        timer = setTimeout(fail, 45000);
        const header = new DataView(new ArrayBuffer(8));
        header.setBigUint64(0, BigInt(offset), true);
        try {
          ws.send(new Blob([header, body]));
          drain = setInterval(
            () => inFlight(Math.max(0, body.size - ws.bufferedAmount)),
            250,
          );
        } catch {
          fail();
        }
      };
      this.signal.addEventListener("abort", fail, { once: true });
      ws.onclose = ws.onerror = fail;
      ws.onmessage = ({ data }) => {
        try {
          const ack = JSON.parse(data);
          clear();
          resolve(ack);
        } catch {
          fail();
        }
      };
      if (ws.readyState === WebSocket.OPEN) send();
      else if (ws.readyState === WebSocket.CONNECTING) {
        timer = setTimeout(fail, 7000);
        ws.onopen = send;
      } else fail();
    });
  }
  async send(
    offset: number,
    body: Blob,
    parallel: boolean,
    stream: boolean,
    inFlight: (n: number) => void,
  ) {
    this.signal.throwIfAborted();
    if (stream && !this.fallback) {
      try {
        return await this.frame(offset, body, inFlight);
      } catch {
        inFlight(0);
        this.signal.throwIfAborted();
        this.fallback = true;
      }
    }
    return new Promise<Ack>((resolve, reject) => {
      const xhr = new XMLHttpRequest();
      const abort = () => xhr.abort();
      xhr.open(
        "PUT",
        `./api/v1/${this.route}?offset=${offset}${parallel ? "&parallel=true" : ""}`,
      );
      xhr.responseType = "json";
      xhr.timeout = parallel ? 60000 : 135000;
      xhr.upload.onprogress = (e) => inFlight(e.loaded);
      xhr.onload = () =>
        resolve(
          xhr.status === 200
            ? xhr.response
            : { status: xhr.status, error: xhr.response?.error, offset: 0 },
        );
      xhr.onerror =
        xhr.ontimeout =
        xhr.onabort =
          () => reject(Error("网络中断，请继续传输"));
      xhr.onloadend = () => this.signal.removeEventListener("abort", abort);
      this.signal.addEventListener("abort", abort, { once: true });
      xhr.send(body);
    });
  }
}

function delay(ms: number, signal: AbortSignal) {
  return new Promise<void>((resolve, reject) => {
    signal.throwIfAborted();
    const abort = () => {
      clearTimeout(timer);
      reject(signal.reason);
    };
    const timer = setTimeout(() => {
      signal.removeEventListener("abort", abort);
      resolve();
    }, ms);
    signal.addEventListener("abort", abort, { once: true });
  });
}

export async function upload(
  file: File,
  space: number,
  path: string,
  signal: AbortSignal,
  progress: (change: Progress) => void,
) {
  progress({
    status: "校验中",
    hashPercent: 0,
    rate: 0,
    retries: 0,
    elapsed: 0,
  });
  const sha = await hashFile(file, signal, (hashPercent) =>
    progress({ status: "校验中", hashPercent }),
  );
  const meta = { space, path, size: file.size, sha };
  const open = () => api<Offer>("drive/uploads", meta, undefined, signal);
  const offer = await open();
  if (offer.node) return offer.node;
  const route = `drive/uploads/${offer.upload}`;
  const parallel = !!offer.block;
  const block = offer.block ?? offer.chunk;
  const lanes = parallel
    ? Math.min(4, Math.ceil((file.size - offer.offset) / block))
    : 1;
  const stream = lanes > 1;
  const windowSize = offer.window ?? 1;
  const group = new AbortController();
  const stop = () => group.abort();
  signal.throwIfAborted();
  signal.addEventListener("abort", stop, { once: true });
  const saved = new Set(offer.parts);
  let done = offer.offset;
  for (const at of saved) done += Math.min(block, file.size - at);
  let next = offer.offset,
    prefix = next,
    retries = 0;
  const inFlight = new Map<number, number>();
  const started = performance.now(),
    initial = done;
  let last = started,
    rate = 0,
    previous = initial;
  function update() {
    const now = performance.now();
    if (now - last >= 1000) {
      const instant = ((done - previous) * 1000) / (now - last);
      const avg = ((done - initial) * 1000) / (now - started);
      rate = now - started < 8000 ? avg : rate * 0.82 + instant * 0.18;
      previous = done;
      last = now;
    }
    progress({
      status: "传输中",
      upload: offer.upload,
      done,
      rate: Math.round(rate),
      lanes,
      elapsed: Math.floor((now - started) / 1000),
      retries,
      sent: Math.min(
        file.size,
        done + [...inFlight.values()].reduce((a, b) => a + b, 0),
      ),
    });
  }
  update();
  const timer = setInterval(update, 300);
  async function run() {
    const lane = new Lane(route, group.signal);
    try {
      while (next < file.size) {
        group.signal.throwIfAborted();
        if (next >= prefix + block * windowSize) {
          await delay(100, group.signal);
          continue;
        }
        const at = next;
        next += block;
        if (saved.has(at)) continue;
        const body = file.slice(at, at + block);
        for (let attempt = 0; ; attempt++) {
          try {
            const ack = await lane.send(at, body, parallel, stream, (n) =>
              inFlight.set(at, n),
            );
            prefix = Math.max(
              prefix,
              validate(ack, at + body.size, file.size, parallel),
            );
            done += body.size;
            break;
          } catch (e) {
            group.signal.throwIfAborted();
            if (
              !parallel ||
              attempt >= 3 ||
              (e instanceof ApiError && e.status < 500 && e.status !== 429)
            )
              throw e;
            retries++;
            await delay(500 * 2 ** attempt, group.signal);
          } finally {
            inFlight.delete(at);
          }
        }
      }
    } finally {
      lane.close();
    }
  }
  try {
    await Promise.all(Array.from({ length: lanes }, run));
    clearInterval(timer);
    if (prefix !== file.size) throw Error("服务端仍有缺失分片，请继续传输");
    progress({ status: "核对原件", done: file.size });
    try {
      return (
        await api<{ node: number }>(`${route}/finish`, {}, undefined, signal)
      ).node;
    } catch (e) {
      const node =
        signal.aborted || e instanceof ApiError ? 0 : (await open()).node;
      if (!node) throw e;
      return node;
    }
  } finally {
    clearInterval(timer);
    stop();
    signal.removeEventListener("abort", stop);
  }
}
