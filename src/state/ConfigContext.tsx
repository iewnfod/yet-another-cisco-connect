//! Configuration state shared through context. Views call `useConfig()`
//! instead of receiving loaders and callbacks as props.

import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";

import { api, describeError } from "../lib/api";
import { assetUrl } from "../lib/images";
import type { AppConfig, Profile, Settings } from "../types";

interface ConfigContextValue {
  /** `null` until the first load finishes. */
  config: AppConfig | null;
  /** Text of a failed load; the configuration is unusable until a retry works. */
  loadError: string | null;
  /** Resolves an image stored by the app to a URL, or `null` when there is none. */
  imageUrl: (name?: string) => string | null;
  saveProfile: (profile: Profile) => Promise<AppConfig>;
  deleteProfile: (profileId: string) => Promise<AppConfig>;
  saveSettings: (settings: Settings) => Promise<AppConfig>;
  refresh: () => Promise<void>;
}

const ConfigContext = createContext<ConfigContextValue | null>(null);

export function ConfigProvider({ children }: { children: ReactNode }) {
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [imagesDirectory, setImagesDirectory] = useState("");

  const refresh = useCallback(async () => {
    try {
      setConfig(await api.getConfig());
      setLoadError(null);
    } catch (error) {
      setLoadError(describeError(error));
    }
    try {
      setImagesDirectory(await api.imagesDir());
    } catch {
      // Images stay unavailable; the configuration itself is still usable.
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  // Every mutation returns the stored configuration, so one state update follows.
  const update = useCallback(async (operation: () => Promise<AppConfig>) => {
    const next = await operation();
    setConfig(next);
    return next;
  }, []);

  const imageUrl = useCallback(
    (name?: string) => assetUrl(imagesDirectory, name),
    [imagesDirectory],
  );

  const value = useMemo<ConfigContextValue>(
    () => ({
      config,
      loadError,
      imageUrl,
      saveProfile: (profile) => update(() => api.saveProfile(profile)),
      deleteProfile: (profileId) => update(() => api.deleteProfile(profileId)),
      saveSettings: (settings) => update(() => api.saveSettings(settings)),
      refresh,
    }),
    [config, loadError, imageUrl, update, refresh],
  );

  return <ConfigContext.Provider value={value}>{children}</ConfigContext.Provider>;
}

export function useConfig(): ConfigContextValue {
  const value = useContext(ConfigContext);
  if (!value) throw new Error("useConfig must be used inside <ConfigProvider>");
  return value;
}
