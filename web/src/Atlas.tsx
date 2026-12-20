import { geoGraticule, geoNaturalEarth1, geoPath } from "d3-geo";
import { feature } from "topojson-client";
import type { GeometryCollection, Topology } from "topojson-specification";
import land from "world-atlas/land-110m.json";
import { cities } from "./places";

const projection = geoNaturalEarth1().scale(165).translate([468, 253]);
const trace = geoPath(projection);
const data = land as unknown as Topology<{ land: GeometryCollection }>;
const coast = trace(feature(data, data.objects.land))!;
const lines = trace(geoGraticule().step([30, 30])())!;

type Marker = { id: number; city: string; online: boolean };
export default function Atlas({
  nodes,
  selected,
  pick,
}: {
  nodes: Marker[];
  selected: string;
  pick: (city: string) => void;
}) {
  const groups = new Map<string, Marker[]>();
  for (const n of nodes) {
    if (!Object.hasOwn(cities, n.city)) continue;
    if (!groups.has(n.city)) groups.set(n.city, []);
    groups.get(n.city)!.push(n);
  }
  const pins = Array.from(groups, ([key, group]) => {
    const [name, lon, lat] = cities[key],
      [x, y] = projection([lon, lat])!;
    return {
      key,
      name,
      x,
      y,
      active: group.some((m) => m.online),
      host: group.some((m) => !m.id),
      count: group.length,
    };
  });
  const host = pins.find((p) => p.host && p.active);
  return (
    <svg
      viewBox="0 0 936 465"
      className="atlas"
      aria-label="世界地图"
      role="group"
    >
      <defs>
        <pattern
          id="atlas-land"
          patternUnits="userSpaceOnUse"
          width="5.5"
          height="5.5"
        >
          <circle cx="2.75" cy="2.75" r="1.73" fill="currentColor" />
        </pattern>
      </defs>
      <path d={lines} fill="none" stroke="currentColor" opacity=".16" />
      <path d={coast} fill="url(#atlas-land)" />
      {host &&
        pins
          .filter((p) => p.active && !p.host)
          .map((p) => (
            <path
              className="atlas-route"
              key={p.key}
              d={`M${p.x} ${p.y} Q${(p.x + host.x) / 2} ${Math.max(10, Math.min(p.y, host.y) - Math.abs(p.x - host.x) * 0.23 - 32)} ${host.x} ${host.y}`}
            />
          ))}
      {pins
        .sort((a, b) => Number(a.key === selected) - Number(b.key === selected))
        .map((p) => {
          const label = `${p.name} · ${p.count}`,
            w = label.length * 17 + 12,
            flip = p.x > 700;
          const toggle = () => pick(selected === p.key ? "" : p.key);
          return (
            <g
              key={p.key}
              role="button"
              aria-label={`${p.name} ${p.count} 台`}
              aria-pressed={selected === p.key}
              tabIndex={0}
              onClick={toggle}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  toggle();
                }
              }}
              className={`atlas-pin ${p.active ? "on" : ""} ${p.key === selected ? "selected" : ""}`}
              transform={`translate(${p.x},${p.y})`}
            >
              <circle r="20" opacity=".18" />
              <circle r="10" stroke="var(--surface-2)" strokeWidth="3" />
              {(pins.length <= 4 || p.key === selected || p.host) && (
                <g
                  className="atlas-label"
                  transform={`translate(${flip ? -w - 20 : 20},-20)`}
                >
                  <rect width={w} height="40" rx="10" fill="var(--fg-1)" />
                  <text
                    x={w / 2}
                    y="27"
                    fill="var(--surface-2)"
                    fontSize="21"
                    fontWeight="600"
                    textAnchor="middle"
                  >
                    {label}
                  </text>
                </g>
              )}
            </g>
          );
        })}
    </svg>
  );
}
