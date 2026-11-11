import { api } from "./api";

export type PushState = "unsupported" | "untrusted" | "blocked" | "off" | "on";

let registration: Promise<ServiceWorkerRegistration | null> | null = null;
let registrationError: unknown = null;

/** Registers the service worker once. It fails on a page whose certificate the phone doesn't trust yet. */
export function serviceWorker() {
  registration ??= "serviceWorker" in navigator
    ? navigator.serviceWorker.register("/sw.js").catch((e) => {
        registrationError = e;
        return null;
      })
    : Promise.resolve(null);
  return registration;
}

/** Chrome refuses a service worker over a certificate it doesn't trust — the sign the CA isn't installed. */
export async function certTrusted() {
  const reg = await serviceWorker();
  if (reg) return true;
  return !(registrationError instanceof Error && /SSL|certificate|Security/i.test(String(registrationError)));
}

export async function pushState(): Promise<PushState> {
  if (!("PushManager" in window) || !("Notification" in window)) return "unsupported";
  const reg = await serviceWorker();
  if (!reg) return (await certTrusted()) ? "unsupported" : "untrusted";
  if (Notification.permission === "denied") return "blocked";
  const sub = await reg.pushManager.getSubscription();
  return sub && Notification.permission === "granted" ? "on" : "off";
}

function keyBytes(base64url: string) {
  const b64 = base64url.replace(/-/g, "+").replace(/_/g, "/").padEnd(Math.ceil(base64url.length / 4) * 4, "=");
  return Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
}

/** Asks for permission (must run from a tap), subscribes, and tells the server. */
export async function enablePush() {
  if (!(await serviceWorker())) throw new Error("Service worker unavailable");
  // Subscribing needs an active worker, which a first visit may not have yet.
  const reg = await navigator.serviceWorker.ready;
  if ((await Notification.requestPermission()) !== "granted") throw new Error("Notifications were not allowed");
  const { public_key } = await api<{ public_key: string }>("/api/push/key");
  let sub = await reg.pushManager.getSubscription();
  // A subscription made with another server key can't receive this one's pushes.
  if (sub && !sameKey(sub, public_key)) {
    await sub.unsubscribe();
    sub = null;
  }
  sub ??= await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: keyBytes(public_key) });
  await api("/api/push/subscribe", { body: sub.toJSON() });
}

export async function disablePush() {
  const reg = await serviceWorker();
  const sub = await reg?.pushManager.getSubscription();
  if (!sub) return;
  await api("/api/push/unsubscribe", { body: { endpoint: sub.endpoint } });
  await sub.unsubscribe();
}

/** Re-sends an existing subscription, so a server whose data was reset still has it. */
export async function refreshPush() {
  const reg = await serviceWorker();
  const sub = await reg?.pushManager.getSubscription();
  if (sub && Notification.permission === "granted") {
    await api("/api/push/subscribe", { body: sub.toJSON() }).catch(() => {});
  }
}

function sameKey(sub: PushSubscription, publicKey: string) {
  const key = sub.options.applicationServerKey;
  if (!key) return false;
  const want = keyBytes(publicKey);
  const have = new Uint8Array(key);
  return have.length === want.length && have.every((b, i) => b === want[i]);
}
