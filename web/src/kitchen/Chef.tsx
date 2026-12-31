import type { Mood } from "./orders";

/** nebula's planet, ring and moon, as the cook. */
export function Chef({ mood }: { mood: Mood }) {
  const asleep = mood === "asleep";
  return (
    <svg viewBox="0 0 360 300" className={`k-chef k-chef-${mood}`} aria-hidden>
      <defs>
        <radialGradient id="k-planet" cx="0.35" cy="0.3" r="0.85">
          <stop offset="0" stopColor="#a9beff" />
          <stop offset="0.55" stopColor="#7c9cff" />
          <stop offset="1" stopColor="#4a62c4" />
        </radialGradient>
        <linearGradient id="k-bowl" x1="0" x2="1">
          <stop offset="0" stopColor="#dfe5f5" />
          <stop offset="1" stopColor="#8f9bbb" />
        </linearGradient>
      </defs>

      <ellipse cx="180" cy="286" rx="96" ry="8" fill="#000" opacity="0.3" />

      <g className="k-body">
        <path d="M68 216A118 34 -14 0 1 292 158" className="k-ring" opacity="0.55" />
        <circle cx="180" cy="176" r="84" fill="url(#k-planet)" />
        <path d="M122 130q32 11 68 0M113 212q30 13 54 7" stroke="#fff" strokeOpacity="0.14" strokeWidth="9" strokeLinecap="round" fill="none" />

        {asleep ? <Nightcap /> : <ChefHat />}

        <g transform="translate(0 -9)">
          <ellipse cx="132" cy="188" rx="12" ry="7" fill="#ff9db0" opacity="0.55" />
          <ellipse cx="228" cy="188" rx="12" ry="7" fill="#ff9db0" opacity="0.55" />
          {asleep ? (
            <g fill="none" stroke="#1b2350" strokeWidth="5" strokeLinecap="round">
              <path d="M138 168q11 10 22 0M200 168q11 10 22 0" />
              <ellipse className="k-snore" cx="180" cy="197" rx="7" ry="6" fill="#1b2350" stroke="none" />
            </g>
          ) : (
            <g>
              <g className="k-eyes" fill="#1b2350">
                <ellipse cx="149" cy="166" rx="8" ry="11" />
                <ellipse cx="211" cy="166" rx="8" ry="11" />
                <circle cx="152" cy="162" r="3" fill="#fff" />
                <circle cx="214" cy="162" r="3" fill="#fff" />
              </g>
              <path
                d={mood === "cooking" ? "M160 188q20 20 40 0" : mood === "waiting" ? "M166 196h28" : "M164 200q16 -12 32 0"}
                fill="none"
                stroke="#1b2350"
                strokeWidth="5"
                strokeLinecap="round"
              />
            </g>
          )}
        </g>

        <path d="M292 158A118 34 -14 0 1 68 216" className="k-ring" />
        <circle cx="296" cy="156" r="13" fill="#f2b84b" />
      </g>

      {mood === "cooking" && (
        <g>
          <g className="k-stir">
            <path d="M232 268 262 178" stroke="#c98f55" strokeWidth="9" strokeLinecap="round" />
            <circle cx="260" cy="186" r="15" fill="#7c9cff" />
          </g>
          <circle cx="106" cy="238" r="15" fill="#7c9cff" />
          <path d="M112 236h136q-4 50-44 50h-48q-40 0-44-50z" fill="url(#k-bowl)" />
          <rect x="104" y="230" width="152" height="11" rx="5.5" fill="#eef2ff" />
        </g>
      )}
      {mood === "waiting" && (
        <g>
          <circle cx="86" cy="236" r="15" fill="#7c9cff" />
          <g transform="translate(8 -20)">
            <g className="k-ring-bell">
              <path d="M276 112a22 22 0 0 1 44 0v14h-44z" fill="#ff6b6b" />
              <rect x="269" y="124" width="58" height="8" rx="4" fill="#ff9d9d" />
              <circle cx="298" cy="137" r="6" fill="#ff9d9d" />
              <circle cx="298" cy="90" r="16" fill="#7c9cff" />
            </g>
          </g>
        </g>
      )}
      {mood === "lost" && (
        <text x="296" y="100" className="k-puzzled" fontSize="64" fontWeight="700" fill="#8a93a6">
          ?
        </text>
      )}
      {asleep && (
        <g fontWeight="800" fill="#a9beff">
          <text className="k-z" x="262" y="104" fontSize="28">z</text>
          <text className="k-z" x="282" y="78" fontSize="38">z</text>
          <text className="k-z" x="306" y="46" fontSize="50">Z</text>
        </g>
      )}
    </svg>
  );
}

function ChefHat() {
  return (
    <g>
      <path d="M126 104c-30-6-32-48 2-50 6-34 66-40 78-12 32-14 60 20 30 50l-6 12z" fill="#f7f9ff" />
      <path d="M127 92h106v18q-53-14-106 0z" fill="#dbe2f5" />
    </g>
  );
}

function Nightcap() {
  return (
    <g>
      <path d="M116 116C126 58 196 22 262 74c14 11 18 26 12 38-18-22-34-26-46-10-34-14-78-6-112 14z" fill="#5b4bb5" />
      <path d="M112 118q60-38 122-12" fill="none" stroke="#e8ebff" strokeWidth="15" strokeLinecap="round" />
      <circle cx="275" cy="118" r="13" fill="#e8ebff" />
    </g>
  );
}
