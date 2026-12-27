//! The current screen, shared through context so views navigate themselves.

import { createContext, useContext, useMemo, useState, type ReactNode } from "react";

export type View =
  | { name: "home" }
  | { name: "profile"; profileId: string }
  | { name: "edit"; profileId?: string }
  | { name: "settings" };

interface Navigation {
  view: View;
  navigate: (view: View) => void;
}

const NavigationContext = createContext<Navigation | null>(null);

export function NavigationProvider({ children }: { children: ReactNode }) {
  const [view, setView] = useState<View>({ name: "home" });
  const value = useMemo<Navigation>(
    () => ({ view, navigate: setView }),
    [view],
  );
  return <NavigationContext.Provider value={value}>{children}</NavigationContext.Provider>;
}

export function useNavigation(): Navigation {
  const value = useContext(NavigationContext);
  if (!value) throw new Error("useNavigation must be used inside <NavigationProvider>");
  return value;
}
