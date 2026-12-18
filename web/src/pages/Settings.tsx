import { useEffect, useState } from "react";
import { api, errorText, machineById, projectsByActivity, setProjectMuted, type Desk, type Me, type Prefs, type PrefsView } from "../api";
import { Segmented, Switch } from "../components/form";
import { Button, Card, Header } from "../components/ui";
import { disablePush, enablePush, pushState, type PushState } from "../push";
import { useLive } from "../tree";
import { TidySettingsCard } from "../tidy/Tidy";
import { MachinesCard } from "../machines/Machines";
import { CertSteps } from "./Pair";

const DESK_TEXT: Record<Desk, string> = {
  here: "You're at your PC now, so notifications are waiting.",
  away: "You're away from your PC now, so notifications go straight out.",
  unknown: "Your PC can't tell whether you're there, so every notification is sent.",
};

/** Holding notifications while you're at the PC, where the desktop shows them anyway. */
function AtDesk() {
  const [prefs, setPrefs] = useState<PrefsView | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    const load = () => api<PrefsView>("/api/prefs").then(setPrefs).catch(() => {});
    load();
    const t = setInterval(() => document.visibilityState === "visible" && load(), 5000);
    return () => clearInterval(t);
  }, []);
  if (!prefs) return null;

  const save = async (change: Partial<Prefs>) => {
    setError(null);
    try {
      setPrefs(await api<PrefsView>("/api/prefs", { body: { ...prefs, ...change } }));
    } catch (e) {
      setError(errorText(e));
    }
  };

  return (
    <div className="mt-4 space-y-3 border-t border-line pt-4">
      <div className="flex items-start gap-3">
        <div className="flex-1">
          <div className="text-sm font-medium">Wait while I'm at my PC</div>
          <p className="mt-0.5 text-sm text-muted">
            Sent once you've left the keyboard for {prefs.away_after_mins} min or locked the screen, and only if the session still
            needs you.
          </p>
        </div>
        <Switch label="Wait while I'm at my PC" checked={prefs.quiet_at_desk} onChange={(on) => save({ quiet_at_desk: on })} />
      </div>
      {prefs.quiet_at_desk && (
        <>
          <div>
            <div className="mb-1.5 text-xs font-semibold tracking-wide text-muted uppercase">Away after</div>
            <Segmented
              value={String(prefs.away_after_mins)}
              options={[
                ["1", "1 min"],
                ["2", "2 min"],
                ["5", "5 min"],
                ["10", "10 min"],
              ]}
              onChange={(mins) => save({ away_after_mins: Number(mins) })}
            />
          </div>
          <p className="text-sm text-muted">{DESK_TEXT[prefs.desk]}</p>
        </>
      )}
      <div className="flex items-start gap-3">
        <div className="flex-1">
          <div className="text-sm font-medium">Say it out loud at my PC</div>
          <p className="mt-0.5 text-sm text-muted">
            While you're there, the PC says when a session needs you or finishes a turn you weren't watching.
          </p>
        </div>
        <Switch label="Say it out loud at my PC" checked={prefs.speak_at_desk} onChange={(on) => save({ speak_at_desk: on })} />
      </div>
      <div className="flex items-start gap-3">
        <div className="flex-1">
          <div className="text-sm font-medium">Read the orchestrator's answers aloud</div>
          <p className="mt-0.5 text-sm text-muted">When you talk to it by holding Super + Z.</p>
        </div>
        <Switch
          label="Read the orchestrator's answers aloud"
          checked={prefs.speak_replies}
          onChange={(on) => save({ speak_replies: on })}
        />
      </div>
      {error && <p className="text-sm text-red">{error}</p>}
    </div>
  );
}

/** Moving this phone to the PC's Tailscale address, which works anywhere. */
function AwayFromHome({ tailnetUrl }: { tailnetUrl: string | null }) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const here = tailnetUrl !== null && location.origin === tailnetUrl;
  const host = tailnetUrl && new URL(tailnetUrl).hostname;

  const move = async () => {
    if (!confirm(`Open ${host} and pair there? This address stops working on this phone once you do.`)) return;
    setBusy(true);
    setError(null);
    try {
      const { url } = await api<{ url: string }>("/api/handoff", { method: "POST" });
      location.href = url;
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };

  return (
    <Card>
      <h2 className="font-medium">Away from home</h2>
      {here ? (
        <p className="mt-1 text-sm text-muted">
          You're on your PC's Tailscale address, so this works anywhere while Tailscale is on on this phone.
        </p>
      ) : tailnetUrl ? (
        <>
          <p className="mt-1 text-sm text-muted">
            Your PC is on Tailscale as <b className="font-mono text-text">{host}</b>. Switch this phone to that address to use
            nebula-remote away from home. It works at home too, as long as Tailscale is on on this phone.
          </p>
          <p className="mt-2 text-sm text-muted">
            Afterwards: turn notifications on again, add the new page to your home screen, and remove the old icon.
          </p>
          <div className="mt-3">
            <Button onClick={move} disabled={busy}>
              {busy ? "Switching…" : "Switch to Tailscale"}
            </Button>
          </div>
          {error && <p className="mt-2 text-sm text-red">{error}</p>}
        </>
      ) : (
        <p className="mt-1 text-sm text-muted">
          This only works on your home Wi-Fi. Install Tailscale on your PC and this phone, and this card offers to switch over.
        </p>
      )}
    </Card>
  );
}

const PUSH_TEXT: Record<PushState, string> = {
  on: "On. You'll be notified when a session needs you or finishes.",
  off: "Off.",
  blocked: "Blocked in Chrome. Tap the icon left of the address, then Permissions → Notifications → Allow.",
  untrusted: "Needs the certificate below first.",
  unsupported: "This browser can't receive push notifications.",
};

export function Settings() {
  const { tree, online } = useLive();
  const [state, setState] = useState<PushState | null>(null);
  const [device, setDevice] = useState<Me | null>(null);
  const [note, setNote] = useState<string | null>(null);

  useEffect(() => {
    pushState().then(setState);
    api<Me>("/api/me").then(setDevice).catch(() => {});
  }, []);

  const run = (action: () => Promise<unknown>, done?: string) => async () => {
    setNote(null);
    try {
      await action();
      if (done) setNote(done);
    } catch (e) {
      setNote(String(e instanceof Error ? e.message : e));
    }
    setState(await pushState());
  };

  return (
    <>
      <Header back title={<span className="text-lg font-semibold">Settings</span>} />
      <main className="mx-auto max-w-2xl space-y-4 px-4 py-4">
        <Card>
          <h2 className="font-medium">Notifications</h2>
          <p className="mt-1 text-sm text-muted">{state ? PUSH_TEXT[state] : "…"}</p>
          <div className="mt-3 flex gap-2">
            {state === "off" && <Button onClick={run(enablePush)}>Turn on</Button>}
            {state === "on" && (
              <>
                <Button onClick={run(() => api("/api/push/test", { method: "POST" }), "Test sent — it should arrive in a few seconds.")}>
                  Send a test
                </Button>
                <Button kind="quiet" onClick={run(disablePush)}>
                  Turn off
                </Button>
              </>
            )}
          </div>
          {note && <p className="mt-2 text-sm text-muted">{note}</p>}
          <AtDesk />
        </Card>

        <MachinesCard me={device} />

        {tree && tree.projects.length > 0 && (
          <Card>
            <h2 className="font-medium">Muted projects</h2>
            <p className="mt-1 text-sm text-muted">A muted project's sessions still show here, but never notify.</p>
            <div className="mt-2 divide-y divide-line">
              {projectsByActivity(tree).map((p) => (
                <div key={p.id} className="flex items-center gap-3 py-2.5">
                  <span className={`flex-1 truncate text-sm ${p.muted ? "text-muted" : ""}`}>
                    {p.name}
                    {p.machine && <span className="text-muted"> on {machineById(tree, p.machine)?.name}</span>}
                  </span>
                  <Switch label={`Mute ${p.name}`} checked={p.muted} onChange={(muted) => setProjectMuted(p.id, muted, p.machine).catch(() => {})} />
                </div>
              ))}
            </div>
          </Card>
        )}

        <TidySettingsCard />

        {device && <AwayFromHome tailnetUrl={device.tailnet_url} />}

        <Card>
          <h2 className="font-medium">Certificate</h2>
          <CertSteps />
        </Card>

        <Card>
          <h2 className="font-medium">This device</h2>
          {device && (
            <p className="mt-1 text-sm text-muted">
              Paired as <b className="text-text">{device.name}</b>. To unpair it, run{" "}
              <code className="rounded bg-surface-2 px-1 font-mono">nebula-remote revoke {device.id}</code> on your PC.
            </p>
          )}
        </Card>

        <Card>
          <h2 className="font-medium">Connection</h2>
          <p className="mt-1 text-sm text-muted">
            {!online ? "Reconnecting to your PC…" : tree?.connected ? "Connected to nebula." : "Your PC is up, but nebula isn't running."}
          </p>
        </Card>
      </main>
    </>
  );
}
