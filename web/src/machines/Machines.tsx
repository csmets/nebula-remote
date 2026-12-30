import { useEffect, useRef, useState, type FormEvent } from "react";
import { useLocation } from "react-router";
import { api, apiPath, errorText, type LinkedMachine, type Machine, type Me, type Nearby, type PairingCode } from "../api";
import { field, Switch } from "../components/form";
import { Button, Card } from "../components/ui";
import { MachineColorPopover } from "../map/colors";
import { MachineIcon } from "../map/District";
import { useLive } from "../tree";

/** How often the lists of machines nearby, and linked to this one, are read
 * while they're on screen. */
const NEARBY_EVERY_MS = 5000;

/** Other machines' nebula-remote, linked to this one: their projects and
 * sessions show here too, on the map and in the inbox, and everything done
 * to them happens there. Machines running it nearby are found on their own. */
export function MachinesCard({ me }: { me: Me | null }) {
  const { tree } = useLive();
  const machines = tree?.machines ?? [];
  const nearby = useNearby();
  const [linked, setLinked] = useState<Machine | null>(null);
  const card = useRef<HTMLDivElement>(null);

  // Opened from the map's "Link a machine".
  const { hash } = useLocation();
  useEffect(() => {
    if (hash === "#machines") card.current?.scrollIntoView({ block: "start" });
  }, [hash]);

  const unlinked = nearby.list?.filter((n) => !n.linked) ?? [];
  return (
    <div ref={card} id="machines" className="scroll-mt-20">
      <Card>
        <h2 className="font-medium">Machines</h2>
        <p className="mt-1 text-sm text-muted">
          Link another computer running nebula-remote, and its projects and sessions show here beside this one's: on the map, in the
          inbox, terminals too. Starting a session in one of its projects starts it there.
        </p>

        {machines.length > 0 && (
          <div className="mt-3 divide-y divide-line">
            {machines.map((m) => (
              <MachineRow key={m.id} machine={m} />
            ))}
          </div>
        )}

        <div className="mt-4">
          <div className="flex items-center gap-2">
            <h3 className="text-xs font-semibold tracking-wide text-muted uppercase">Nearby</h3>
            {nearby.looking && <span className="text-xs text-muted">looking…</span>}
            <button
              onClick={nearby.again}
              disabled={nearby.looking}
              className="ml-auto rounded-lg px-2 py-1 text-xs font-medium text-accent hover:bg-surface-2 disabled:opacity-50"
            >
              Look again
            </button>
          </div>
          {nearby.error && <p className="mt-1 text-sm text-red">{nearby.error}</p>}
          {unlinked.length > 0 ? (
            <div className="mt-1 divide-y divide-line">
              {unlinked.map((n) => (
                <NearbyRow key={`${n.instance} ${n.url}`} found={n} onLinked={setLinked} />
              ))}
            </div>
          ) : (
            nearby.list && (
              <p className="mt-1 text-sm text-muted">
                {nearby.list.length > 0
                  ? "Every machine found is linked."
                  : "No other machine running nebula-remote found on this network or your tailnet. It looks again every few seconds."}
              </p>
            )
          )}
        </div>

        {linked && (
          <p className="mt-3 rounded-lg bg-surface-2 p-3 text-sm text-muted">
            Linked to <b className="text-text">{linked.name}</b>, fingerprint{" "}
            <span className="font-mono text-text">{linked.fingerprint}</span>. The code's last group checked it was the machine
            that made the code.
          </p>
        )}

        <ShowCode me={me} />

        <details className="mt-4 group">
          <summary className="cursor-pointer text-sm text-muted select-none hover:text-text">Not listed? Type its address</summary>
          <LinkByAddress onLinked={setLinked} />
        </details>

        <LinkedHere />
      </Card>
    </div>
  );
}

/** The machines that can use this one, and the projects their orchestrators
 * may work in. Changed only here, on this machine: not by them, nor from
 * another machine's page. */
function LinkedHere() {
  const [machines, setMachines] = useState<LinkedMachine[]>([]);
  const [error, setError] = useState<string | null>(null);

  const read = async () => {
    try {
      setMachines((await api<{ machines: LinkedMachine[] }>("/api/machines/linked")).machines);
    } catch (e) {
      setError(errorText(e));
    }
  };
  useEffect(() => {
    read();
    const timer = setInterval(() => document.visibilityState === "visible" && read(), NEARBY_EVERY_MS);
    return () => clearInterval(timer);
  }, []);

  const open = async (machine: string, project: string, open: boolean) => {
    setError(null);
    try {
      await api(apiPath`/api/machines/linked/${machine}/project`, { body: { project, open } });
    } catch (e) {
      setError(errorText(e));
    }
    await read();
  };

  if (machines.length === 0 && !error) return null;
  return (
    <div className="mt-5">
      <h3 className="text-xs font-semibold tracking-wide text-muted uppercase">Linked to this one</h3>
      <p className="mt-1 text-sm text-muted">
        These can already open this machine's sessions and terminals from their own page. Their orchestrators may start workers only
        in the projects you turn on here.
      </p>
      <div className="mt-1 divide-y divide-line">
        {machines.map((m) => (
          <LinkedRow key={m.id} machine={m} onOpen={(project, on) => open(m.id, project, on)} />
        ))}
      </div>
      {error && <p className="mt-1.5 text-sm text-red">{error}</p>}
    </div>
  );
}

function LinkedRow({ machine: m, onOpen }: { machine: LinkedMachine; onOpen: (project: string, open: boolean) => void }) {
  const on = m.projects.filter((p) => p.open);
  return (
    <details className="py-3">
      <summary className="flex cursor-pointer items-center gap-3 select-none">
        <MachineIcon className="size-5 shrink-0 text-muted" />
        <span className="min-w-0 flex-1">
          <span className="block truncate font-medium">{m.name}</span>
          <span className="block truncate text-sm text-muted">
            {on.length > 0 ? on.map((p) => p.name).join(", ") : "No projects on"}
          </span>
        </span>
        <span className="shrink-0 rounded-lg bg-surface-2 px-3 py-2 text-sm">Projects…</span>
      </summary>
      <div className="mt-2 divide-y divide-line">
        {m.projects.map((p) => (
          <div key={p.id} className="flex items-center gap-3 py-2">
            <span className="min-w-0 flex-1 truncate text-sm">{p.name}</span>
            <Switch label={`Let ${m.name}'s orchestrators work in ${p.name}`} checked={p.open} onChange={(open) => onOpen(p.id, open)} />
          </div>
        ))}
        {m.projects.length === 0 && <p className="py-2 text-sm text-muted">This machine has no projects yet.</p>}
      </div>
    </details>
  );
}

/** The machines found nearby, read again every few seconds while shown. */
function useNearby() {
  const [list, setList] = useState<Nearby[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [looking, setLooking] = useState(false);
  const [asked, setAsked] = useState(0);

  useEffect(() => {
    let current = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    // Again in a few seconds; a hidden page waits its turn without asking.
    const later = () => {
      timer = setTimeout(() => (document.visibilityState === "visible" ? read(false) : later()), NEARBY_EVERY_MS);
    };
    const read = async (fresh: boolean) => {
      if (fresh) setLooking(true);
      try {
        const { machines } = await api<{ machines: Nearby[] }>(`/api/machines/nearby${fresh ? "?fresh=1" : ""}`);
        if (!current) return;
        setList(machines);
        setError(null);
      } catch (e) {
        if (current) setError(errorText(e));
      }
      if (!current) return;
      setLooking(false);
      later();
    };
    read(asked > 0);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [asked]);

  return { list, error, looking, again: () => setAsked((a) => a + 1) };
}

function NearbyRow({ found: n, onLinked }: { found: Nearby; onLinked: (m: Machine) => void }) {
  const [open, setOpen] = useState(false);
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const link = async (e: FormEvent) => {
    e.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      onLinked(await api<Machine>("/api/machines", { body: { address: n.url, code } }));
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };

  return (
    <div className="py-3">
      <div className="flex items-center gap-3">
        <MachineIcon className="size-5 shrink-0 text-muted" />
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <span className="truncate font-medium">{n.name}</span>
            <span className="shrink-0 rounded-full bg-surface-2 px-2 py-0.5 text-xs text-muted">{n.via === "lan" ? "this network" : "Tailscale"}</span>
          </div>
          <p className="truncate font-mono text-xs text-muted">{n.url}</p>
        </div>
        {!open && (
          <Button onClick={() => setOpen(true)}>Link…</Button>
        )}
      </div>
      {open && (
        <form onSubmit={link} className="mt-2 space-y-2">
          <p className="text-sm text-muted">
            On {n.name}, open Settings → Machines and tap <b className="text-text">Show a code</b> (or run{" "}
            <code className="rounded bg-surface-2 px-1 font-mono">nebula-remote pair</code> there). Enter all three groups here:
            the last one checks it's that machine before the code is sent.
          </p>
          <div className="flex gap-2">
            <input
              autoFocus
              className={`${field} font-mono uppercase`}
              value={code}
              onChange={(e) => setCode(e.target.value)}
              placeholder="XXXX-XXXX-XXXX"
              aria-label={`Pairing code from ${n.name}`}
              autoCapitalize="characters"
              autoCorrect="off"
              spellCheck={false}
            />
            <Button type="submit" disabled={busy || !code.trim()}>
              {busy ? "Linking…" : "Link"}
            </Button>
            <Button kind="quiet" onClick={() => setOpen(false)}>
              Cancel
            </Button>
          </div>
          {error && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
        </form>
      )}
    </div>
  );
}

/** A code for another machine to link this one with, so linking needs no
 * terminal on either side. */
function ShowCode({ me }: { me: Me | null }) {
  const [code, setCode] = useState<PairingCode | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [now, setNow] = useState(Date.now());

  useEffect(() => {
    if (!code) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [code]);

  const show = async () => {
    setError(null);
    try {
      setCode(await api<PairingCode>("/api/pair/code", { method: "POST" }));
      setNow(Date.now());
    } catch (e) {
      setError(errorText(e));
    }
  };

  const left = code ? Math.max(0, code.expires_at - now) : 0;
  const expired = code !== null && left === 0;
  return (
    <div className="mt-4 rounded-lg border border-line p-3">
      <div className="flex items-center gap-3">
        <p className="min-w-0 flex-1 text-sm text-muted">
          Linking from another machine? Show a code here, and enter it there.
          {me?.machine && (
            <>
              {" "}
              This machine is <b className="text-text">{me.machine.name}</b>, fingerprint{" "}
              <span className="font-mono">{me.machine.fingerprint}</span>.
            </>
          )}
        </p>
        <Button kind={code && !expired ? "quiet" : "primary"} onClick={show}>
          {code ? "New code" : "Show a code"}
        </Button>
      </div>
      {code && (
        <div className="mt-3">
          <p className={`font-mono text-3xl font-semibold tracking-widest ${expired ? "text-muted line-through" : ""}`}>{code.code}</p>
          <p className="mt-1 text-xs text-muted">
            {expired
              ? "Expired."
              : `Works once, for ${Math.floor(left / 60000)}:${String(Math.floor(left / 1000) % 60).padStart(2, "0")} more. A phone can pair with it too.`}{" "}
            This machine is at <span className="font-mono">{code.urls.join(" or ")}</span>.
          </p>
        </div>
      )}
      {error && <p className="mt-2 text-sm text-red">{error}</p>}
    </div>
  );
}

function LinkByAddress({ onLinked }: { onLinked: (m: Machine) => void }) {
  const [address, setAddress] = useState("");
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const link = async (e: FormEvent) => {
    e.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      onLinked(await api<Machine>("/api/machines", { body: { address, code } }));
      setAddress("");
      setCode("");
    } catch (e) {
      setError(errorText(e));
    }
    setBusy(false);
  };

  return (
    <form onSubmit={link} className="mt-2 space-y-2">
      <div className="flex flex-col gap-2 sm:flex-row">
        <input
          className={`${field} font-mono sm:flex-[3]`}
          value={address}
          onChange={(e) => setAddress(e.target.value)}
          placeholder="192.168.1.50 or mac.local"
          aria-label="The other machine's address"
          autoCapitalize="off"
          autoCorrect="off"
          spellCheck={false}
        />
        <input
          className={`${field} font-mono uppercase sm:flex-[2]`}
          value={code}
          onChange={(e) => setCode(e.target.value)}
          placeholder="XXXX-XXXX-XXXX"
          aria-label="Its pairing code"
          autoCapitalize="characters"
          autoCorrect="off"
          spellCheck={false}
        />
        <Button type="submit" disabled={busy || !address.trim() || !code.trim()}>
          {busy ? "Linking…" : "Link"}
        </Button>
      </div>
      {error && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
    </form>
  );
}

function MachineRow({ machine: m }: { machine: Machine }) {
  const { tree } = useLive();
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const unlink = async () => {
    setBusy(true);
    setError(null);
    try {
      await api(apiPath`/api/machines/${m.id}/unlink`, { method: "POST" });
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };

  const turn = async (path: string, on: boolean) => {
    setError(null);
    try {
      await api(path, { body: { on } });
    } catch (e) {
      setError(errorText(e));
    }
  };

  const openNames = (tree?.projects ?? []).filter((p) => m.open_projects?.includes(p.id)).map((p) => p.name);
  const status = !m.online ? (m.error ?? "Can't be reached") : m.connected ? "Connected" : "Reached, but nebula isn't running there";
  return (
    <div className="py-3">
      <div className="flex items-center gap-3">
        <MachineIcon className={`size-5 shrink-0 ${m.online ? "text-muted" : "text-amber"}`} color={m.color} />
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <span className="truncate font-medium">{m.name}</span>
            <span className={`size-2 shrink-0 rounded-full ${m.online && m.connected ? "bg-green" : m.online ? "bg-amber" : "bg-red"}`} />
          </div>
          <p className="truncate font-mono text-xs text-muted">{m.url}</p>
        </div>
        {confirming ? (
          <div className="flex shrink-0 gap-2">
            <button
              onClick={unlink}
              disabled={busy}
              className="h-9 rounded-lg bg-red/15 px-3 text-sm font-medium text-red active:bg-red/25 disabled:opacity-50"
            >
              {busy ? "Unlinking…" : "Unlink"}
            </button>
            <button onClick={() => setConfirming(false)} className="h-9 rounded-lg bg-surface-2 px-3 text-sm active:bg-line">
              Keep
            </button>
          </div>
        ) : (
          <button onClick={() => setConfirming(true)} className="h-9 shrink-0 rounded-lg bg-surface-2 px-3 text-sm active:bg-line">
            Unlink…
          </button>
        )}
      </div>
      <p className={`mt-1.5 text-sm ${m.online ? "text-muted" : "text-amber"}`}>{status}</p>
      {confirming && (
        <p className="mt-1.5 text-sm text-muted">
          Its sessions leave this page, and it forgets this machine. They keep running there. If it can't be reached now, run{" "}
          <code className="rounded bg-surface-2 px-1 font-mono">nebula-remote revoke {m.device_id}</code> on it later.
        </p>
      )}
      <p className="mt-1 text-xs text-muted">
        Fingerprint <span className="font-mono">{m.fingerprint}</span>
      </p>
      {m.color && (
        <div className="mt-3 flex items-start gap-3">
          <div className="min-w-0 flex-1">
            <div className="text-sm font-medium">Color</div>
            <p className="mt-0.5 text-sm text-muted">Its projects and sessions are outlined in it, on the map and in the inbox.</p>
          </div>
          <MachineColorPopover machine={m} machines={tree?.machines ?? []} />
        </div>
      )}
      <div className="mt-3 flex items-start gap-3">
        <div className="min-w-0 flex-1">
          <div className="text-sm font-medium">Send its notifications here too</div>
          <p className="mt-0.5 text-sm text-muted">
            To every phone and browser that gets this machine's. One that's paired with {m.name} as well would get them twice: turn
            notifications off on one of the two.
          </p>
          {m.online && !m.can_relay && (
            <p className="mt-1 text-sm text-amber">Needs a newer nebula-remote on {m.name}: update it there first.</p>
          )}
        </div>
        <Switch label={`Send ${m.name}'s notifications here too`} checked={m.relay} onChange={(on) => turn(apiPath`/api/machines/${m.id}/relay`, on)} />
      </div>
      <div className="mt-3 flex items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="text-sm font-medium">Share rule sets</div>
          <p className="mt-0.5 text-sm text-muted">
            Keeps shared rules the same here and on {m.name}: adding, editing or deleting one on either does it on both. Each project still picks the sets
            it uses.
          </p>
          {m.rules && m.online && m.rules_error && <p className="mt-1 text-sm text-amber">Not synced: {m.rules_error}</p>}
        </div>
        <Switch label={`Share rule sets with ${m.name}`} checked={Boolean(m.rules)} onChange={(on) => turn(apiPath`/api/machines/${m.id}/rules`, on)} />
      </div>
      <div className="mt-3">
        <div className="text-sm font-medium">Where orchestrators here may start workers</div>
        <p className="mt-0.5 text-sm text-muted">
          {m.open_projects?.length ? `${openNames.join(", ")}. ` : ""}
          {m.open_projects === null && m.online
            ? `Needs a newer nebula-remote on ${m.name}: update it there first.`
            : `Set on ${m.name}, in its Settings → Machines → Linked to this one${m.open_projects?.length === 0 ? ": nothing yet" : ""}.`}
        </p>
      </div>
      {error && <p className="mt-1.5 text-sm text-red">{error}</p>}
    </div>
  );
}
