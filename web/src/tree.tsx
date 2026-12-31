import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import type { Tree } from "./api";

interface Live {
  tree: Tree | null;
  /** The event stream is open (the server may still be cut off from nebula: `tree.connected`). */
  online: boolean;
}

const RETRY_MS = 15_000;

const LiveContext = createContext<Live>({ tree: null, online: false });

/** Holds the server's event stream for the whole app, so moving between pages never reconnects. */
export function TreeProvider({ children }: { children: ReactNode }) {
  const [live, setLive] = useState<Live>({ tree: null, online: false });

  useEffect(() => {
    let source: EventSource | null = null;
    let retry: ReturnType<typeof setTimeout> | undefined;
    const open = () => {
      clearTimeout(retry);
      source?.close();
      source = new EventSource("/api/events");
      source.addEventListener("state", (e) => {
        setLive({ tree: JSON.parse((e as MessageEvent).data), online: true });
      });
      source.onerror = () => {
        setLive((l) => ({ ...l, online: false }));
        // The browser gives up on an answer that isn't a stream. A screen
        // left on the kitchen has nobody there to wake it.
        clearTimeout(retry);
        if (source?.readyState === EventSource.CLOSED) retry = setTimeout(open, RETRY_MS);
      };
    };
    // A phone that slept can come back to a stream the browser gave up on.
    const wake = () => {
      if (document.visibilityState === "visible" && source?.readyState === EventSource.CLOSED) open();
    };
    open();
    document.addEventListener("visibilitychange", wake);
    return () => {
      document.removeEventListener("visibilitychange", wake);
      clearTimeout(retry);
      source?.close();
    };
  }, []);

  return <LiveContext.Provider value={live}>{children}</LiveContext.Provider>;
}

export const useLive = () => useContext(LiveContext);
