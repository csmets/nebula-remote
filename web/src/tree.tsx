import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import type { Tree } from "./api";

interface Live {
  tree: Tree | null;
  /** The event stream is open (the server may still be cut off from nebula: `tree.connected`). */
  online: boolean;
}

const LiveContext = createContext<Live>({ tree: null, online: false });

/** Holds the server's event stream for the whole app, so moving between pages never reconnects. */
export function TreeProvider({ children }: { children: ReactNode }) {
  const [live, setLive] = useState<Live>({ tree: null, online: false });

  useEffect(() => {
    let source: EventSource | null = null;
    const open = () => {
      source?.close();
      source = new EventSource("/api/events");
      source.addEventListener("state", (e) => {
        setLive({ tree: JSON.parse((e as MessageEvent).data), online: true });
      });
      source.onerror = () => setLive((l) => ({ ...l, online: false }));
    };
    // A phone that slept can come back to a stream the browser gave up on.
    const wake = () => {
      if (document.visibilityState === "visible" && source?.readyState === EventSource.CLOSED) open();
    };
    open();
    document.addEventListener("visibilitychange", wake);
    return () => {
      document.removeEventListener("visibilitychange", wake);
      source?.close();
    };
  }, []);

  return <LiveContext.Provider value={live}>{children}</LiveContext.Provider>;
}

export const useLive = () => useContext(LiveContext);
