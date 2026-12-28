//! Shapes exchanged with the Rust backend. Field names are camelCase on both
//! sides; optional fields are absent rather than null.

export type Phase = "disconnected" | "connecting" | "connected" | "error";

export type Locale = "zh-CN" | "en";

/** A translation key plus its arguments, resolved by the interface. */
export interface Message {
  key: string;
  args?: Record<string, string>;
}

export interface StateEvent {
  phase: Phase;
  profileId?: string;
  message?: Message;
}

export type FieldKind = "text" | "password" | "otp" | "select";

export interface AuthChoice {
  name: string;
  label: string;
}

export interface AuthField {
  name: string;
  kind: FieldKind;
  label?: string;
  choices?: AuthChoice[];
  value?: string;
}

export interface AuthFormView {
  id: number;
  banner?: string;
  message?: string;
  error?: string;
  fields: AuthField[];
}

export interface AuthFormReply {
  formId: number;
  values: Record<string, string>;
}

/** Images live as file names inside the app's images directory. */
export interface Profile {
  id: string;
  title: string;
  subtitle?: string;
  gateway: string;
  themeColor?: string;
  backgroundColor?: string;
  backgroundImage?: string;
  logo?: string;
  username?: string;
  /** `op://vault/item/field`; the password is typed when absent. */
  passwordRef?: string;
  otpRef?: string;
  authGroup?: string;
  serverCertHash?: string;
}

export interface Settings {
  language?: Locale;
  socks5Host: string;
  socks5Port: number;
  accentColor: string;
  /** Clients of the local proxy have to present these; absent leaves it open. */
  socks5User?: string;
  socks5Password?: string;
  /** Closing the window hides it and keeps the connection up; the app then ends from the tray menu. */
  closeToTray: boolean;
}

export interface AppConfig {
  settings: Settings;
  profile: Profile[];
}

export interface OpStatus {
  installed: boolean;
  version?: string;
}

/** Wording of the tray menu, in the language on screen. */
export interface TrayText {
  show: string;
  disconnect: string;
  cancel: string;
  quit: string;
}
