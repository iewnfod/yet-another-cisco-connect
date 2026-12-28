//! Typed wrappers over the Tauri commands and events.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type {
  AppConfig,
  AuthFormReply,
  AuthFormView,
  Message,
  OpStatus,
  Profile,
  Settings,
  StateEvent,
  TrayText,
} from "../types";

/** Every backend command. Errors arrive as strings. */
export const api = {
  getConfig: () => invoke<AppConfig>("get_config"),
  saveProfile: (profile: Profile) => invoke<AppConfig>("save_profile", { profile }),
  deleteProfile: (profileId: string) => invoke<AppConfig>("delete_profile", { profileId }),
  saveSettings: (settings: Settings) => invoke<AppConfig>("save_settings", { settings }),
  importImage: (source: string) => invoke<string>("import_image", { source }),
  imagesDir: () => invoke<string>("images_dir"),
  opStatus: () => invoke<OpStatus>("op_status"),
  opVerify: (reference: string, otp: boolean) => invoke<void>("op_verify", { reference, otp }),
  connect: (profileId: string) => invoke<void>("connect", { profileId }),
  disconnect: () => invoke<void>("disconnect"),
  vpnState: () => invoke<StateEvent | null>("vpn_state"),
  submitAuth: (reply: AuthFormReply) => invoke<void>("submit_auth", { reply }),
  cancelAuth: () => invoke<void>("cancel_auth"),
  setTrayText: (text: TrayText) => invoke<void>("set_tray_text", { text }),
};

/** Event names emitted by the backend. */
export const EVENTS = {
  state: "yacc:state",
  log: "yacc:log",
  authForm: "yacc:auth-form",
  authDone: "yacc:auth-done",
} as const;

function on<T>(name: string, handler: (payload: T) => void): Promise<UnlistenFn> {
  return listen<T>(name, (event) => handler(event.payload));
}

export const events = {
  onState: (handler: (state: StateEvent) => void) => on<StateEvent>(EVENTS.state, handler),
  onLog: (handler: (message: Message) => void) => on<Message>(EVENTS.log, handler),
  onAuthForm: (handler: (form: AuthFormView) => void) => on<AuthFormView>(EVENTS.authForm, handler),
  onAuthDone: (handler: () => void) => on<null>(EVENTS.authDone, handler),
};

/** Reads an error thrown by `invoke` into text. */
export function describeError(error: unknown): string {
  return typeof error === "string" ? error : String(error);
}
