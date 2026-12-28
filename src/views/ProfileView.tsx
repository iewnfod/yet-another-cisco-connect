import { Check, Copy, Loader2 } from "lucide-react";
import { motion } from "motion/react";
import { useEffect, useState, type FormEvent } from "react";

import { GatewayField, ProfileHeading } from "../components/ProfileHeading";
import {
  GlassCard,
  PillButton,
  SecondaryButton,
  SelectField,
  TextField,
} from "../components/controls";
import { CARD_CONTENT, cardLayoutId } from "../components/motion";
import { useI18n } from "../i18n";
import { cx } from "../lib/cx";
import { AppearanceProvider, useAppearance } from "../state/AppearanceContext";
import { useConfig } from "../state/ConfigContext";
import { useNavigation } from "../state/NavigationContext";
import { useVpn } from "../state/VpnContext";
import type { AuthFormView, Profile } from "../types";

/**
 * One profile. As in the design file, the heading is followed by the gateway
 * and whatever the connection asks for, while the button stays at the bottom
 * of the card.
 *
 * The card is the list card of the same profile opened up, and closes back
 * into it.
 */
export function ProfileView() {
  const { view, previous, navigate } = useNavigation();
  const { config } = useConfig();
  // While the screen is leaving, the navigation has moved on. It keeps
  // showing the profile it was opened for, or its card would go at once.
  const open = view.name === "profile" ? view : previous;
  const profileId = open?.name === "profile" ? open.profileId : "";
  const profile = config?.profile.find((entry) => entry.id === profileId);

  // The profile went away while it was open: go back to the list.
  useEffect(() => {
    if (view.name === "profile" && config && !profile) navigate({ name: "home" });
  }, [view, config, profile, navigate]);
  if (!profile) return null;

  return (
    // The screen keeps the profile's colors while it is leaving; those of
    // the frame around it already follow the screen that arrives.
    <AppearanceProvider profile={profile}>
      <ProfileScreen profile={profile} />
    </AppearanceProvider>
  );
}

function ProfileScreen({ profile }: { profile: Profile }) {
  const { state, authForm } = useVpn();
  const id = cardLayoutId(profile.id);

  const mine = state?.profileId === profile.id;
  const phase = mine ? state.phase : "disconnected";
  const live = phase === "connecting" || phase === "connected";

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-4">
      {/* The card itself never scrolls: the blurred material is positioned
          against it and would scroll away. Content scrolls in an inner area
          whose free space keeps the focus rings of the inputs whole. */}
      <GlassCard layoutId={id} className="flex min-h-0 flex-1 flex-col px-8 pt-5 pb-[35px]">
        <div className="-mx-3 -my-1 flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-3 py-1">
          <ProfileHeading layoutId={id} title={profile.title} subtitle={profile.subtitle} />
          {/* Everything but the heading arrives once the card has mostly opened. */}
          <motion.div className="flex min-h-0 flex-1 flex-col gap-5" {...CARD_CONTENT}>
            {authForm && live ? (
              <AuthForm key={authForm.id} form={authForm} />
            ) : phase === "connected" ? (
              <ConnectedPanel />
            ) : phase === "connecting" ? (
              <ConnectingPanel />
            ) : phase === "error" ? (
              <ErrorPanel />
            ) : (
              <IdlePanel />
            )}
          </motion.div>
        </div>
      </GlassCard>
    </div>
  );
}

/** The gateway, dimmed while a connection is under way. */
function Gateway({ dimmed = false }: { dimmed?: boolean }) {
  const { profile } = useAppearance();
  // The design leaves a little more room between the heading and this label.
  return <GatewayField gateway={profile?.gateway ?? ""} dimmed={dimmed} className="mt-1" />;
}

/** Whether another profile currently holds the tunnel. */
function useTunnelBusy() {
  const { state } = useVpn();
  return state?.phase === "connecting" || state?.phase === "connected";
}

function IdlePanel() {
  const { t } = useI18n();
  const { connect } = useVpn();
  const { profile } = useAppearance();
  const busy = useTunnelBusy();
  return (
    <>
      <Gateway />
      <PillButton className="mt-auto" disabled={busy} onClick={() => void connect(profile?.id ?? "")}>
        {t("profile.connect")}
      </PillButton>
    </>
  );
}

/** Clicking the button cancels the attempt that is under way. */
function ConnectingPanel() {
  const { t } = useI18n();
  const { disconnect } = useVpn();
  return (
    <>
      <Gateway dimmed />
      <PillButton className="mt-auto" onClick={disconnect}>
        <Loader2 className="size-4 animate-spin" aria-hidden />
        {t("common.cancel")}
      </PillButton>
    </>
  );
}

function ConnectedPanel() {
  const { t } = useI18n();
  const { disconnect } = useVpn();
  return (
    <>
      <Gateway dimmed />
      <ProxyAddress />
      <PillButton className="mt-auto" onClick={disconnect}>
        {t("profile.disconnect")}
      </PillButton>
    </>
  );
}

/** The address other applications point at, with a copy button. */
function ProxyAddress() {
  const { t } = useI18n();
  const { config } = useConfig();
  const [copied, setCopied] = useState(false);
  const host = config?.settings.socks5Host ?? "";
  const port = config?.settings.socks5Port ?? 0;
  const bracketed = host.includes(":") && !host.startsWith("[");
  const address = `${bracketed ? `[${host}]` : host}:${port}`;

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(address);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    } catch {
      // Clipboard access is optional; the address stays visible either way.
    }
  };

  return (
    <div className="flex flex-col gap-1">
      <span className="text-sm">{t("profile.proxy")}</span>
      <button
        type="button"
        onClick={() => void copy()}
        title={t("common.copy")}
        className={cx(
          "flex h-10 w-full items-center justify-between gap-3 rounded-2xl bg-white px-3 text-sm",
          "text-neutral-950 shadow-raised ring-1 ring-black/5 transition active:scale-[0.99]",
        )}
      >
        <span className="truncate">{address}</span>
        {copied ? (
          <Check className="size-4 shrink-0 text-neutral-500" aria-hidden />
        ) : (
          <Copy className="size-4 shrink-0 text-neutral-500" aria-hidden />
        )}
      </button>
      <span className="text-xs leading-relaxed opacity-70">
        {config?.settings.socks5User ? t("profile.proxyAuth") : t("profile.proxyHint")}
      </span>
    </div>
  );
}

function ErrorPanel() {
  const { t, message } = useI18n();
  const { state, connect } = useVpn();
  const { profile, ink } = useAppearance();
  const busy = useTunnelBusy();
  return (
    <>
      <Gateway />
      {state?.message && (
        <p
          role="alert"
          className="text-sm leading-relaxed"
          style={{ color: ink === "#FFFFFF" ? "#FFCDD2" : "#B3261E" }}
        >
          {message(state.message)}
        </p>
      )}
      <PillButton className="mt-auto" disabled={busy} onClick={() => void connect(profile?.id ?? "")}>
        {t("common.retry")}
      </PillButton>
    </>
  );
}

/** The fields the gateway asks for. Reseeded for every form by its `key`. */
function AuthForm({ form }: { form: AuthFormView }) {
  const { t } = useI18n();
  const { submitAuth, cancelAuth } = useVpn();
  const [values, setValues] = useState<Record<string, string>>(() =>
    Object.fromEntries(
      form.fields.map((field) => [
        field.name,
        field.value ?? (field.kind === "select" ? (field.choices?.[0]?.name ?? "") : ""),
      ]),
    ),
  );
  // Set once submitted, until the backend takes the form away.
  const [submitting, setSubmitting] = useState(false);
  const set = (name: string, value: string) =>
    setValues((previous) => ({ ...previous, [name]: value }));
  const submit = (event: FormEvent) => {
    event.preventDefault();
    setSubmitting(true);
    // A refusal means the backend was no longer waiting; let the user retry.
    void submitAuth(form.id, values).catch(() => setSubmitting(false));
  };

  return (
    // The fields follow the heading; the actions stay at the bottom of the
    // card, where the connect button is.
    <form onSubmit={submit} className="flex min-h-0 flex-1 flex-col gap-4">
      <Gateway dimmed />
      {form.error && <p className="text-sm leading-relaxed opacity-90">{form.error}</p>}
      {form.fields.map((field, index) =>
        field.kind === "select" ? (
          <SelectField
            key={field.name}
            label={field.label ?? t("field.select")}
            value={values[field.name] ?? ""}
            options={field.choices ?? []}
            onChange={(value) => set(field.name, value)}
          />
        ) : (
          <TextField
            key={field.name}
            type={field.kind === "text" ? "text" : "password"}
            label={field.label ?? t(`field.${field.kind}`)}
            value={values[field.name] ?? ""}
            onChange={(event) => set(field.name, event.target.value)}
            autoComplete={field.kind === "otp" ? "one-time-code" : "off"}
            inputMode={field.kind === "otp" ? "numeric" : undefined}
            autoFocus={index === 0}
          />
        ),
      )}
      <div className="mt-auto flex items-center gap-3 pt-4">
        <SecondaryButton onClick={cancelAuth} disabled={submitting}>
          {t("common.cancel")}
        </SecondaryButton>
        <PillButton type="submit" busy={submitting} className="min-w-0 flex-1">
          {t("profile.submit")}
        </PillButton>
      </div>
    </form>
  );
}
