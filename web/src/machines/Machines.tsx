import { useState, type FormEvent } from "react";
import { api, errorText, type Machine, type Me } from "../api";
import { field } from "../components/form";
import { Button, Card } from "../components/ui";
import { MachineIcon } from "../map/District";
import { useLive } from "../tree";

/** Other machines' nebula-remote, linked to this one: their projects and
 * sessions show here too, on the map and in the inbox, and everything done
 * to them happens there. */
export function MachinesCard({ me }: { me: Me | null }) {
  const { tree } = useLive();
  const machines = tree?.machines ?? [];
  const [address, setAddress] = useState("");
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [linked, setLinked] = useState<Machine | null>(null);

  const link = async (e: FormEvent) => {
    e.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(null);
    setLinked(null);
    try {
      setLinked(await api<Machine>("/api/machines", { body: { address, code } }));
      setAddress("");
      setCode("");
    } catch (e) {
      setError(errorText(e));
    }
    setBusy(false);
  };

  return (
    <Card>
      <h2 id="machines" className="font-medium">
        Machines
      </h2>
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

      <form onSubmit={link} className="mt-4 space-y-2">
        <p className="text-sm text-muted">
          On the other machine, run <code className="rounded bg-surface-2 px-1 font-mono">nebula-remote pair</code>, then enter its address
          and the code it prints.
        </p>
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
            placeholder="XXXX-XXXX"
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
        {linked && (
          <p className="rounded-lg bg-surface-2 p-3 text-sm text-muted">
            Linked to <b className="text-text">{linked.name}</b>. Its fingerprint is{" "}
            <span className="font-mono text-text">{linked.fingerprint}</span>: <code className="font-mono">nebula-remote pair</code> printed
            the same one there, unless someone was in between.
          </p>
        )}
        {me?.machine && (
          <p className="text-xs text-muted">
            This machine is <b className="text-text">{me.machine.name}</b>, fingerprint{" "}
            <span className="font-mono">{me.machine.fingerprint}</span>. Its address is the one in this tab's address bar.
          </p>
        )}
      </form>
    </Card>
  );
}

function MachineRow({ machine: m }: { machine: Machine }) {
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const unlink = async () => {
    setBusy(true);
    setError(null);
    try {
      await api(`/api/machines/${m.id}/unlink`, { method: "POST" });
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };

  const status = !m.online ? (m.error ?? "Can't be reached") : m.connected ? "Connected" : "Reached, but nebula isn't running there";
  return (
    <div className="py-3">
      <div className="flex items-center gap-3">
        <MachineIcon className={`size-5 shrink-0 ${m.online ? "text-muted" : "text-amber"}`} />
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
      {error && <p className="mt-1.5 text-sm text-red">{error}</p>}
    </div>
  );
}
