import { memo, useState, type FormEvent } from "react";
import { ArrowRight, Fingerprint, KeyRound, RadioTower } from "lucide-react";
import {
  startAuthentication,
  startRegistration,
  type PublicKeyCredentialCreationOptionsJSON,
  type PublicKeyCredentialRequestOptionsJSON,
} from "@simplewebauthn/browser";
import { api, describe } from "./api";

export function Brand() {
  return (
    <div className="brand">
      <img src="./mark.svg" width="34" height="34" alt="" />
      Muster
    </div>
  );
}

// A seeded relief print so the two relay stations never move on re-render.
export const Landscape = memo(function Landscape() {
  let seed = 7291;
  function noise() {
    seed = (seed * 16807) % 2147483647;
    return seed / 2147483647;
  }
  function ridge(
    points: number[],
    color: string,
    roughness: number,
    trees = false,
  ) {
    const pts: string[] = [];
    const pines = [];
    for (let x = 0; x <= 800; x += 2) {
      const n = (x * (points.length - 1)) / 800;
      const i = Math.min(Math.floor(n), points.length - 2);
      const y =
        points[i] * (1 - (n - i)) +
        points[i + 1] * (n - i) +
        roughness *
          (Math.sin(x * 0.098) + noise() * 1.8 + Math.cos(x * 0.31) * 0.42);
      pts.push(`${x},${y.toFixed(1)}`);
      if (trees && noise() > 0.35) {
        const h = 4 + noise() * roughness * 11;
        pines.push(
          <path
            key={x}
            d={`M${x - h * 0.19} ${y + 9}l${h * 0.19} -${h + 9} ${h * 0.19} ${h + 9}z`}
          />,
        );
      }
    }
    return (
      <g fill={color}>
        <path d={`M0 800L${pts.join(" ")}L800 800Z`} />
        {pines}
      </g>
    );
  }
  return (
    <svg
      className="landscape"
      viewBox="0 0 800 800"
      aria-hidden="true"
      preserveAspectRatio="xMidYMax slice"
    >
      <defs>
        <linearGradient id="sky" x2="0" y2="1">
          <stop stopColor="#a5cfc0" />
          <stop offset=".67" stopColor="#f2e8bc" />
        </linearGradient>
        <filter id="paper">
          <feTurbulence
            type="fractalNoise"
            baseFrequency=".69"
            numOctaves="3"
            stitchTiles="stitch"
          />
        </filter>
      </defs>
      <path fill="url(#sky)" d="M0 0h800v800H0z" />
      <circle cx="548" cy="320" r="94" fill="#f5a462" />
      <g fill="#fffae2" opacity=".62">
        <path d="M380 350q60-7 122-6 30-14 63-6 73-9 146 6l-206 6zM582 375q131-15 188-5zM65 278q46-4 72-4 54-18 135-2l81 6z" />
      </g>
      {ridge(
        [420, 360, 394, 335, 386, 363, 425, 381, 428, 370, 404, 367, 419],
        "#93b49e",
        3,
      )}
      {ridge(
        [476, 431, 465, 410, 451, 382, 458, 433, 471, 436, 412, 375, 346],
        "#689987",
        3,
      )}
      {ridge(
        [379, 412, 468, 446, 492, 515, 466, 499, 435, 457, 425, 481, 440],
        "#447e70",
        3,
        true,
      )}
      <path d="M0 509h800v291H0z" fill="#b7d5be" />
      {Array.from({ length: 120 }, (_, i) => (
        <path
          key={i}
          stroke={i % 2 ? "#78aa94" : "#eee8c3"}
          opacity=".65"
          strokeWidth={noise() * 2}
          d={`M${noise() * 800} ${515 + noise() * 163}h${noise() * 95}`}
        />
      ))}
      {ridge(
        [690, 682, 674, 639, 597, 557, 513, 483, 442, 413, 438],
        "#235e54",
        2.6,
        true,
      )}
      {ridge(
        [481, 508, 492, 559, 591, 622, 697, 728, 692, 656, 631],
        "#16483e",
        3,
        true,
      )}
      {ridge(
        [589, 620, 681, 692, 731, 708, 683, 632, 608, 547, 532],
        "#10392f",
        5,
        true,
      )}
      <g stroke="#123d34" fill="none" strokeWidth="4">
        <path d="M143 523l16-108 16 108m-27-36h22l-17-30h12l-17 30 27 32m-5-32-27 32M628 466l9-55 9 55m-15-20h12l-15 17m3-17 15 17" />
        <path
          d="M159 415 Q390 172 637 411"
          strokeDasharray="5 10"
          strokeWidth="2.5"
        />
        {[
          [159, 415],
          [637, 411],
        ].map(([x, y]) => (
          <g key={x}>
            <circle cx={x} cy={y} r="8" fill="#ffda93" />
            <circle cx={x} cy={y} r="18" opacity=".45" strokeWidth="2" />
            <circle cx={x} cy={y} r="28" opacity=".3" strokeWidth="1" />
          </g>
        ))}
      </g>
      <path filter="url(#paper)" opacity=".14" d="M0 0h800v800H0z" />
    </svg>
  );
});

export function Login({
  onLogin,
  expired,
}: {
  onLogin: () => void;
  expired: boolean;
}) {
  const [join, setJoin] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(expired ? "会话已结束，请重新登录。" : "");
  async function submit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const data = Object.fromEntries(new FormData(e.currentTarget));
    setError("");
    setBusy(true);
    try {
      const { nonce, options } = await api<{
        nonce: string;
        options: {
          publicKey:
            | PublicKeyCredentialCreationOptionsJSON
            | PublicKeyCredentialRequestOptionsJSON;
        };
      }>("web/start", data);
      const credential = join
        ? await startRegistration({
            optionsJSON:
              options.publicKey as PublicKeyCredentialCreationOptionsJSON,
          })
        : await startAuthentication({
            optionsJSON:
              options.publicKey as PublicKeyCredentialRequestOptionsJSON,
          });
      await api("web/finish", { nonce, credential });
      onLogin();
    } catch (err) {
      setError(
        err instanceof DOMException
          ? "未完成验证。如果提示插入 USB 密钥，可以取消，改用已登记电脑上的 Muster 桌面快捷方式。"
          : describe(err),
      );
    } finally {
      setBusy(false);
    }
  }
  return (
    <main className="entry">
      <section className="poster">
        <Landscape />
        <Brand />
        <div className="caption">
          <span>
            <RadioTower size={17} /> MUSTER &nbsp; / &nbsp; FIELD NOTES &nbsp;
            01
          </span>
          <h2>不必同时在线。</h2>
          <p>把文件和进度留在这里，伙伴回来就能接手。</p>
        </div>
      </section>
      <section className="gate">
        <form onSubmit={submit}>
          <div className="kicker">PRIVATE WORKSPACE</div>
          <h1>{join ? "登记这台设备" : "欢迎回来"}</h1>
          <p>
            {join
              ? "用服务器签发的一次性邀请，创建通行密钥。"
              : "已登记的 Windows 电脑可直接双击桌面上的 Muster。浏览器登录使用通行密钥。"}
          </p>
          {join ? (
            <>
              <label>
                一次性邀请码
                <input
                  name="invite"
                  required
                  type="password"
                  autoComplete="off"
                  placeholder="15 分钟内有效"
                />
              </label>
              <label>
                设备名称
                <input
                  name="label"
                  required
                  maxLength={32}
                  placeholder="例如：我的 iPhone"
                />
              </label>
            </>
          ) : (
            <label>
              成员名
              <input
                name="member"
                required
                autoComplete="username"
                autoCapitalize="none"
                spellCheck={false}
                placeholder="输入成员名"
              />
            </label>
          )}
          {error && (
            <p className="error" role="alert">
              {error}
            </p>
          )}
          <button type="submit" className="primary" disabled={busy}>
            <Fingerprint />
            {busy ? "等待验证…" : join ? "创建通行密钥" : "使用通行密钥登录"}
            <ArrowRight size={18} />
          </button>
          <button
            type="button"
            className="link"
            disabled={busy}
            onClick={() => {
              setError("");
              setJoin(!join);
            }}
          >
            <KeyRound />
            {join ? "已有通行密钥？返回登录" : "首次使用？用邀请登记"}
          </button>
        </form>
        <small>仅限受邀成员 · 主人可只读查阅协作消息（含私信）</small>
      </section>
    </main>
  );
}
