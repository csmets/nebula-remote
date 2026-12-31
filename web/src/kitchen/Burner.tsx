import type { CSSProperties } from "react";
import { Link } from "react-router";
import { ago, backgroundOf, etaOf, placeOf, type Agent, type Tree } from "../api";
import { heatOf } from "../map/model";
import { hash, startedAt, titleOf } from "./orders";

const PANS = ["#e0705a", "#4f9d8f", "#7f76d8", "#d29a3a", "#4f86c6", "#c26a9a"];

/** One session on the stove: a pot or a frying pan, by session, over a flame
 * that says how it's going. */
export function Burner({ agent, tree, now }: { agent: Agent; tree: Tree; now: number }) {
  const { project, branch, isMain } = placeOf(tree, agent);
  const heat = heatOf(agent);
  const n = hash(agent.id);
  const state = heat === "needs" ? "needs" : heat === "background" ? "simmer" : "cook";
  const time = ago(startedAt(agent), now);
  const doing =
    state === "needs"
      ? "Needs you"
      : state === "simmer"
        ? `Simmering: ${backgroundOf(agent)?.text ?? "in the background"}`
        : (etaOf(agent, now)?.text ?? (time === "now" ? "Just started" : `${time} so far`));
  return (
    <li className="k-burner min-w-0">
      <Link to={`/s/${agent.id}`} className="block rounded-2xl text-center">
        {/* Each starts somewhere else in its loop, so they don't move as one. */}
        <svg viewBox="0 0 220 190" className={`k-pan k-${state}`} style={{ "--late": `${-(n % 40) / 10}s` } as CSSProperties} aria-hidden>
          {(n >> 3) % 3 === 0 ? <FryingPan color={PANS[n % PANS.length]} /> : <Pot color={PANS[n % PANS.length]} />}
          {state !== "needs" && (
            <g className="k-flames">
              {[74, 92, 110, 128, 146].map((x, i) => (
                <path key={x} d={`M${x - 9} 172q-2-12 9-${i % 2 ? 30 : 24}q11 ${i % 2 ? 18 : 12} 9 ${i % 2 ? 30 : 24}z`} />
              ))}
            </g>
          )}
          <path d="M50 174h120M62 174v9M158 174v9" stroke="#39415a" strokeWidth="7" strokeLinecap="round" />
          {state === "needs" && (
            <g className="k-alert">
              <circle cx="180" cy="34" r="25" fill="#ff6b6b" />
              <path d="M180 21v15M180 46v1" stroke="#fff" strokeWidth="7" strokeLinecap="round" />
            </g>
          )}
        </svg>
        <span className="k-name line-clamp-2 font-semibold">{titleOf(tree, agent)}</span>
        <span className="k-small block truncate text-muted">
          {project}
          {!isMain && branch && ` · ${branch}`}
        </span>
        <span className={`k-small block truncate font-medium ${state === "needs" ? "text-red" : state === "simmer" ? "text-green" : "text-amber"}`}>{doing}</span>
      </Link>
    </li>
  );
}

function Pot({ color }: { color: string }) {
  return (
    <g>
      <g className="k-steam" fill="none" stroke="#dfe6fa" strokeWidth="6" strokeLinecap="round">
        <path d="M86 52q-10-11 0-22t0-22" />
        <path d="M110 48q-10-11 0-22t0-22" />
        <path d="M134 52q-10-11 0-22t0-22" />
      </g>
      <path d="M50 96H34M170 96h16" stroke={color} strokeWidth="11" strokeLinecap="round" />
      <path d="M50 78h120v48q0 18-18 18H68q-18 0-18-18z" fill={color} />
      <path d="M64 90v34" stroke="#fff" strokeOpacity="0.3" strokeWidth="7" strokeLinecap="round" />
      <g className="k-lid">
        <path d="M46 77q64-34 128 0z" fill={color} />
        <path d="M46 77q64-34 128 0z" fill="#fff" opacity="0.22" />
        <circle cx="110" cy="56" r="7" fill="#eef2ff" />
      </g>
    </g>
  );
}

function FryingPan({ color }: { color: string }) {
  return (
    <g>
      <g className="k-toss">
        <ellipse cx="102" cy="112" rx="38" ry="9" fill="#f0c274" />
        <ellipse cx="102" cy="109" rx="38" ry="8" fill="#ffdf9e" />
        <rect x="93" y="103" width="17" height="8" rx="2" fill="#fff3c4" />
      </g>
      <path d="M158 122 212 104" stroke="#39415a" strokeWidth="12" strokeLinecap="round" />
      <path d="M40 116h124q-4 28-28 28H68q-24 0-28-28z" fill={color} />
      <rect x="36" y="112" width="132" height="8" rx="4" fill="#fff" opacity="0.35" />
    </g>
  );
}

/** A finished one, under a cloche until it's looked at. */
export function Served({ agent, tree }: { agent: Agent; tree: Tree }) {
  return (
    <li className="min-w-0">
      <Link to={`/s/${agent.id}`} className="k-small flex min-w-0 items-center gap-2 rounded-full border border-line bg-surface py-1 pr-4 pl-3">
        <svg viewBox="0 0 48 36" className="h-[1.5em] shrink-0" aria-hidden>
          <path d="M7 27a17 17 0 0 1 34 0z" fill="#5aa9ff" />
          <circle cx="24" cy="7" r="3.5" fill="#cfe5ff" />
          <rect x="3" y="28" width="42" height="5" rx="2.5" fill="#cfe5ff" />
        </svg>
        <span className="truncate">{titleOf(tree, agent)}</span>
      </Link>
    </li>
  );
}
