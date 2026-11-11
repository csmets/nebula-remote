import { useEffect, useState, type FormEvent } from "react";
import { api } from "../api";
import { Button, Card } from "../components/ui";
import { certTrusted } from "../push";

export function Pair() {
  const [code, setCode] = useState(() => decodeURIComponent(location.hash.slice(1)));
  // Came with the code: from the QR, or a switch from another address.
  const [linked] = useState(() => location.hash.length > 1);
  const [name, setName] = useState(/Android/.test(navigator.userAgent) ? "Android phone" : "Browser");
  const [trusted, setTrusted] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    certTrusted().then(setTrusted);
  }, []);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await api("/api/pair", { body: { code, name } });
      location.replace("/");
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
      setBusy(false);
    }
  };

  return (
    <main className="mx-auto max-w-md space-y-4 px-4 py-10">
      <h1 className="text-2xl font-semibold tracking-tight">Pair this device</h1>
      {trusted === false && (
        <Card>
          <h2 className="font-medium">1. Trust your PC</h2>
          <CertSteps />
        </Card>
      )}
      <Card>
        <form onSubmit={submit} className="space-y-3">
          <h2 className="font-medium">{trusted === false ? "2. " : ""}Enter the pairing code</h2>
          {!linked && (
            <p className="text-sm text-muted">
              On your PC, run <code className="rounded bg-surface-2 px-1 font-mono">nebula-remote pair</code>.
            </p>
          )}
          <input
            value={code}
            onChange={(e) => setCode(e.target.value.toUpperCase())}
            placeholder="XXXX-XXXX"
            autoCapitalize="characters"
            autoComplete="one-time-code"
            className="h-12 w-full rounded-lg border border-line bg-surface-2 px-3 text-center font-mono text-xl tracking-widest outline-none focus:border-accent"
          />
          <label className="block text-sm">
            <span className="text-muted">Name this device</span>
            <input
              value={name}
              onChange={(e) => setName(e.target.value)}
              className="mt-1 h-10 w-full rounded-lg border border-line bg-surface-2 px-3 outline-none focus:border-accent"
            />
          </label>
          {error && <p className="text-sm text-red">{error}</p>}
          <Button type="submit" disabled={busy || code.replace(/[^A-Z0-9]/gi, "").length < 8}>
            {busy ? "Pairing…" : "Pair"}
          </Button>
        </form>
      </Card>
    </main>
  );
}

export function CertSteps() {
  return (
    <div className="mt-2 space-y-3 text-sm">
      <p className="text-muted">
        Install your PC's certificate once, so this phone trusts it. Notifications won't work until you do.
      </p>
      <a href="/ca.crt" className="inline-flex h-10 items-center rounded-lg bg-surface-2 px-4 font-medium active:bg-line">
        Download certificate
      </a>
      <ol className="list-decimal space-y-1 pl-5 text-muted">
        <li>
          Open Android <b className="text-text">Settings</b> and search for <b className="text-text">CA certificate</b>.
        </li>
        <li>
          Tap <b className="text-text">Install a certificate → CA certificate</b>, accept the warning, and pick{" "}
          <span className="font-mono">nebula-remote-ca.crt</span> from Downloads.
        </li>
        <li>Close Chrome completely and reopen this page.</li>
      </ol>
    </div>
  );
}
