import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex } from "@noble/hashes/utils.js";

export type Space = {
  id: number;
  kind: "personal" | "dm" | "project" | "public" | "box" | "dropzone";
  title: string;
  creator: string | null;
  members: string[];
  unread: number;
  latest: number | null;
};
export type Me = {
  name: string;
  avatars: Record<string, string>;
  owner: boolean;
  role: string;
  can_project: boolean;
  project_members: string[];
  desktop: boolean;
  device: number;
  devices: {
    id: number;
    label: string;
    enrolled_label: string;
    probe_at?: number | null;
    city?: string;
    place?: { name: string; country?: string; lat: number; lon: number } | null;
    ip?: string;
    note: string;
    icon: string;
    avatar?: string | null;
    member: string;
    seen: number;
    version: string;
    kind: string;
  }[];
  spaces: Space[];
  members: string[];
  pending: number;
  storage: null | { quota: number; used: number };
  version: string;
  restored: number | null;
  snapshot: number | null;
  max_file: number;
};
export type Task = {
  assignee: string;
  status: "claimed" | "open" | "done" | "cancelled" | "returned";
  version: number;
  device: number | null;
  label: string | null;
  claimed_at: number | null;
  review: boolean;
  stale: boolean;
  present: boolean;
};
export type Message = {
  id: number;
  sender_id: string;
  space_id: number;
  title: string;
  text: string;
  created: number;
  reply: number | null;
  quoted: string | null;
  latest_reply: string | null;
  replies: number;
  task: Task | null;
  unread: boolean;
  file: null | { name: string; size: number; removed: boolean; sha256: string };
};
export type Page = {
  items: Message[];
  before: number | null;
  readonly: boolean;
};

const errors: Record<string, string> = {
  chat_readonly: "会话归档为只读；请在原消息中管理附件",
  directory_not_empty: "目录中还有文件或未完成的传输，请先移走它们",
  binding_denied: "PIN 或密钥不正确，或密钥已失效。请检查后重试。",
  pin_not_set: "请先在服务器为这个成员设置网页 PIN。",
  invalid_input: "请检查填写内容和附件名称",
  authentication_required: "登录已失效，或成员和邀请信息不正确",
  state_changed: "记录已变化或名称重复，请刷新后核对",
  not_found: "内容不存在或已无权访问",
  busy: "服务繁忙，请稍后重试",
  device_locked: "此浏览器已锁定。请联系管理员解封设备，原绑定仍保留。",
  pin_required: "工作区已锁定，请用 PIN 解锁。",
  storage_full: "存储空间不足，暂时不能上传",
  integrity_mismatch: "文件校验不符，请重新选择",
  key_reused: "本次提交内容已改变，请核对上次结果",
  invalid_origin: "访问地址与服务器配置不符",
  approval_required: "需要对方批准后才能访问",
  approve_on_device: "这项批准必须在被访问的那台电脑上完成",
  choose_computer: "请选择一台已登记的电脑来发起访问",
  device_offline: "这台设备的后台服务没有连接",
  sharing_off: "这台设备没有开启资源上报",
  refused: "设备拒绝了请求",
  banned: "此网络已被封禁。请联系主人或主 Agent 在「访问管理」中解封。",
};

export class ApiError extends Error {
  constructor(
    public status: number,
    code: string,
    request: string | null,
  ) {
    super(
      `${errors[code] ?? `请求失败 (${status})`}${request ? ` · ${request.slice(0, 8)}` : ""}`,
    );
  }
}
export const describe = (e: unknown) =>
  e instanceof ApiError ? e.message : "连接失败，请检查网络后重试";
export async function api<T>(
  route: string,
  body?: unknown,
  key: string = crypto.randomUUID(),
  signal?: AbortSignal,
): Promise<T> {
  const multipart = body instanceof FormData;
  const res = await fetch("./api/v1/" + route, {
    signal,
    method: body ? "POST" : "GET",
    cache: "no-store",
    headers: body
      ? {
          "Idempotency-Key": key,
          ...(multipart ? {} : { "Content-Type": "application/json" }),
        }
      : {},
    body: multipart ? body : body ? JSON.stringify(body) : undefined,
  });
  const result = await res.json().catch(() => null);
  if (res.status === 423) window.dispatchEvent(new Event("muster-locked"));
  if (!res.ok || !result)
    throw new ApiError(
      res.status,
      result?.error,
      res.headers.get("x-request-id"),
    );
  return result;
}

export async function publish(meta: object, file: File | null, key: string) {
  const form = new FormData();
  let info;
  if (file) {
    const sha = sha256.create();
    for (let at = 0; at < file.size; at += 1024 * 1024) {
      sha.update(
        new Uint8Array(await file.slice(at, at + 1024 * 1024).arrayBuffer()),
      );
    }
    info = {
      name: file.name,
      size: file.size,
      sha256: bytesToHex(sha.digest()),
    };
    const check = await api<{ result: { id: number } | null }>(
      "uploads/check",
      { ...meta, file: info },
      key,
    );
    if (check.result) return check.result;
  }
  form.append("meta", JSON.stringify({ ...meta, file: info }));
  if (file) form.append("file", file);
  return api<{ id: number }>("post", form, key);
}

export const when = (s: number) =>
  new Date(s * 1000).toLocaleString("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });

export type BatchProgress = { count: number; first?: number };
export async function publishBatch(
  meta: {
    space: number;
    text: string;
    assign?: string;
    reply?: number;
    action?: string;
    version?: number;
  },
  files: File[],
  key: string,
  progress: BatchProgress,
  confirmed: (count: number) => void,
) {
  for (let i = progress.count; i < Math.max(1, files.length); i++) {
    const result = await publish(
      {
        ...meta,
        text: i === 0 ? meta.text : "",
        assign: i === 0 ? meta.assign || null : null,
        reply: i === 0 ? meta.reply : progress.first,
      },
      files[i] ?? null,
      `${key}:${i}`,
    );
    if (i === 0) progress.first = result.id;
    progress.count = i + 1;
    confirmed(progress.count);
  }
}
export const bytes = (size: number) =>
  size < 1024
    ? `${size} B`
    : size < 1048576
      ? `${(size / 1024).toFixed(1)} KiB`
      : size < 1073741824
        ? `${(size / 1048576).toFixed(1)} MiB`
        : `${(size / 1073741824).toFixed(1)} GiB`;
export function title(s: Space, me: Me) {
  return s.kind === "dm" || s.kind === "box"
    ? `@${s.members.find((m) => m !== me.name)}`
    : s.kind === "project"
      ? "# " + s.title
      : s.title;
}
