//! VPN state shared through context. The provider owns the event
//! subscriptions; views only read `useVpn()`.

import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import type { UnlistenFn } from "@tauri-apps/api/event";

import { api, events } from "../lib/api";
import type { AuthFormView, Message, StateEvent } from "../types";

/// Log lines kept in memory. The panel shows only the newest ones.
const MAX_LOGS = 200;

interface VpnContextValue {
  /** Last reported state, `null` before the first report. */
  state: StateEvent | null;
  /** Newest last. */
  logs: Message[];
  /** The form waiting for input, if any. */
  authForm: AuthFormView | null;
  connect: (profileId: string) => Promise<void>;
  disconnect: () => void;
  submitAuth: (formId: number, values: Record<string, string>) => Promise<void>;
  cancelAuth: () => void;
}

const VpnContext = createContext<VpnContextValue | null>(null);

export function VpnProvider({ children }: { children: ReactNode }) {
  const [state, setState] = useState<StateEvent | null>(null);
  const [logs, setLogs] = useState<Message[]>([]);
  const [authForm, setAuthForm] = useState<AuthFormView | null>(null);

  useEffect(() => {
    let disposed = false;
    const unlisteners: UnlistenFn[] = [];
    // Subscriptions resolve asynchronously; a provider that unmounted in the
    // meantime (StrictMode's rehearsal) releases them as soon as they do.
    const subscriptions = [
      events.onState(setState),
      events.onLog((message) =>
        setLogs((previous) => [...previous.slice(1 - MAX_LOGS), message]),
      ),
      events.onAuthForm(setAuthForm),
      events.onAuthDone(() => setAuthForm(null)),
    ];
    void api.vpnState().then(setState).catch(() => undefined);
    void Promise.all(subscriptions).then((fns) => {
      if (disposed) fns.forEach((unlisten) => unlisten());
      else unlisteners.push(...fns);
    });
    return () => {
      disposed = true;
      unlisteners.forEach((unlisten) => unlisten());
    };
  }, []);

  const connect = useCallback(async (profileId: string) => {
    await api.connect(profileId);
  }, []);
  const disconnect = useCallback(() => {
    void api.disconnect();
  }, []);
  // The backend announces the end of a form with its own event, before the
  // next form (if any) arrives. Clearing it here as well would swallow that
  // next form whenever it arrives before this command returns.
  const submitAuth = useCallback(async (formId: number, values: Record<string, string>) => {
    await api.submitAuth({ formId, values });
  }, []);
  const cancelAuth = useCallback(() => {
    void api.cancelAuth();
  }, []);

  const value = useMemo<VpnContextValue>(
    () => ({ state, logs, authForm, connect, disconnect, submitAuth, cancelAuth }),
    [state, logs, authForm, connect, disconnect, submitAuth, cancelAuth],
  );

  return <VpnContext.Provider value={value}>{children}</VpnContext.Provider>;
}

export function useVpn(): VpnContextValue {
  const value = useContext(VpnContext);
  if (!value) throw new Error("useVpn must be used inside <VpnProvider>");
  return value;
}
