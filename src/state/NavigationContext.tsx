//! The current screen, shared through context so views navigate themselves.

import { useCallback, createContext, useContext, useMemo, useState, type ReactNode } from "react";

export type View =
  | { name: "home" }
  | { name: "profile"; profileId: string }
  | { name: "edit"; profileId?: string }
  | { name: "settings" };

interface Navigation {
  view: View;
  /** The screen shown before the current one, `null` until the first switch. */
  previous: View | null;
  navigate: (view: View) => void;
}

const NavigationContext = createContext<Navigation | null>(null);

export function NavigationProvider({ children }: { children: ReactNode }) {
  const [view, setView] = useState<View>({ name: "home" });
  const [previous, setPrevious] = useState<View | null>(null);

  // The screen being left is remembered in the same update as the switch.
  const navigate = useCallback(
    (next: View) => {
      setPrevious(view);
      setView(next);
    },
    [view],
  );

  const value = useMemo<Navigation>(
    () => ({ view, previous, navigate }),
    [view, previous, navigate],
  );
  return <NavigationContext.Provider value={value}>{children}</NavigationContext.Provider>;
}

export function useNavigation(): Navigation {
  const value = useContext(NavigationContext);
  if (!value) throw new Error("useNavigation must be used inside <NavigationProvider>");
  return value;
}
