import { confirm, open } from "@tauri-apps/plugin-dialog";
import { ImagePlus, Loader2, Plus, Trash2, X } from "lucide-react";
import { motion } from "motion/react";
import { useState, type FormEvent, type ReactNode } from "react";

import { CardIconButton, GlassCard, PillButton, TextField } from "../components/controls";
import { CARD_CONTENT, cardLayoutId } from "../components/motion";
import { useI18n } from "../i18n";
import { api, describeError } from "../lib/api";
import { cx } from "../lib/cx";
import { DEFAULT_ACCENT, DEFAULT_CARD, normalizeHex, withAlpha } from "../lib/color";
import { newProfileId } from "../lib/id";
import { AppearanceProvider, useAppearance } from "../state/AppearanceContext";
import { useConfig } from "../state/ConfigContext";
import { useNavigation } from "../state/NavigationContext";
import type { Profile } from "../types";

const IMAGE_FILTERS = [{ name: "Image", extensions: ["png", "jpg", "jpeg", "webp", "svg"] }];

/** Fields of a profile the user may leave empty. */
type OptionalField =
  | "subtitle"
  | "username"
  | "passwordRef"
  | "otpRef"
  | "authGroup"
  | "serverCertHash"
  | "themeColor"
  | "backgroundColor"
  | "logo"
  | "backgroundImage";

/**
 * The editor. Its card is the detail card of the profile it edits, or the
 * "new profile" button it was opened from, and the detail card it saves to.
 */
export function ProfileEditView() {
  const { view, previous } = useNavigation();
  const { config } = useConfig();
  // While the screen is leaving, the navigation has moved on. It keeps the
  // profile it was opened for, or its colors would change under it.
  const open = view.name === "edit" ? view : previous;
  const profileId = open?.name === "edit" ? open.profileId : undefined;
  // `undefined` for a profile that is being made.
  const existing = profileId ? config?.profile.find((entry) => entry.id === profileId) : undefined;

  return (
    // The screen keeps the profile's colors while it is leaving; those of
    // the frame around it already follow the screen that arrives.
    <AppearanceProvider profile={existing}>
      <ProfileForm profileId={profileId} existing={existing} />
    </AppearanceProvider>
  );
}

/** Creates a profile or edits an existing one. */
function ProfileForm({ profileId, existing }: { profileId?: string; existing?: Profile }) {
  const { navigate } = useNavigation();
  const { saveProfile, deleteProfile } = useConfig();
  const { ink } = useAppearance();
  const { t } = useI18n();

  // A new profile takes the id it was opened under, so that its card is the
  // button's from the start and the detail card's after saving.
  const [draft, setDraft] = useState<Profile>(
    () => existing ?? { id: profileId ?? newProfileId(), title: "", gateway: "" },
  );
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const set = <K extends keyof Profile>(key: K, value: Profile[K]) =>
    setDraft((previous) => ({ ...previous, [key]: value }));
  const setOptional = (key: OptionalField, value: string) =>
    set(key, value.trim() === "" ? undefined : value);

  const pickImage = async (key: "logo" | "backgroundImage") => {
    try {
      const selected = await open({ multiple: false, filters: IMAGE_FILTERS });
      if (typeof selected !== "string") return;
      set(key, await api.importImage(selected));
    } catch (error) {
      setError(describeError(error));
    }
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setSaving(true);
    setError(null);
    try {
      await saveProfile(draft);
      navigate(draft.id ? { name: "profile", profileId: draft.id } : { name: "home" });
    } catch (error) {
      setError(describeError(error));
    } finally {
      setSaving(false);
    }
  };

  const remove = async () => {
    const approved = await confirm(t("edit.deleteConfirm"), { title: t("edit.delete") });
    if (!approved) return;
    try {
      await deleteProfile(draft.id);
      navigate({ name: "home" });
    } catch (error) {
      setError(describeError(error));
    }
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-4">
      <GlassCard
        layoutId={draft.id ? cardLayoutId(draft.id) : undefined}
        className="flex min-h-0 flex-1 flex-col px-8 pt-6 pb-8"
      >
        {/* Everything in the card arrives once the card has mostly opened. */}
        <motion.form
          onSubmit={(event) => void submit(event)}
          className="flex min-h-0 flex-1 flex-col gap-4"
          {...CARD_CONTENT}
        >
          {/* Free space on every side keeps the focus ring of the inputs whole;
              the negative margins leave the content where it was. */}
          <div className="-mx-3 -mt-1 flex min-h-0 flex-1 flex-col gap-6 overflow-y-auto px-3 pt-1 pb-2">
            <Group first>
              <TextField
                label={t("edit.title")}
                value={draft.title}
                onChange={(event) => set("title", event.target.value)}
                autoFocus
                required
              />
              <TextField
                label={t("edit.subtitle")}
                value={draft.subtitle ?? ""}
                onChange={(event) => setOptional("subtitle", event.target.value)}
              />
              <TextField
                label={t("edit.gateway")}
                hint={t("edit.gatewayHint")}
                value={draft.gateway}
                onChange={(event) => set("gateway", event.target.value)}
                spellCheck={false}
                required
              />
            </Group>

            <Group>
              <TextField
                label={`${t("edit.username")} (${t("common.optional")})`}
                value={draft.username ?? ""}
                onChange={(event) => setOptional("username", event.target.value)}
                autoComplete="off"
              />
              <RefField
                label={t("edit.passwordRef")}
                value={draft.passwordRef ?? ""}
                onChange={(value) => setOptional("passwordRef", value)}
              />
              <RefField
                label={t("edit.otpRef")}
                value={draft.otpRef ?? ""}
                otp
                onChange={(value) => setOptional("otpRef", value)}
              />
            </Group>

            <Group>
              <ColorField
                label={t("edit.themeColor")}
                value={normalizeHex(draft.themeColor, DEFAULT_ACCENT)}
                customized={draft.themeColor !== undefined}
                onChange={(value) => setOptional("themeColor", value)}
                onClear={() => set("themeColor", undefined)}
              />
              <ColorField
                label={t("edit.backgroundColor")}
                value={normalizeHex(draft.backgroundColor, DEFAULT_CARD)}
                customized={draft.backgroundColor !== undefined}
                onChange={(value) => setOptional("backgroundColor", value)}
                onClear={() => set("backgroundColor", undefined)}
              />
              <ImageField
                label={t("edit.logo")}
                value={draft.logo}
                onPick={() => void pickImage("logo")}
                onClear={() => set("logo", undefined)}
              />
              <ImageField
                label={t("edit.background")}
                value={draft.backgroundImage}
                onPick={() => void pickImage("backgroundImage")}
                onClear={() => set("backgroundImage", undefined)}
              />
            </Group>

            <Group>
              <TextField
                label={`${t("edit.authGroup")} (${t("common.optional")})`}
                value={draft.authGroup ?? ""}
                onChange={(event) => setOptional("authGroup", event.target.value)}
              />
              <TextField
                label={`${t("edit.certHash")} (${t("common.optional")})`}
                hint={t("edit.certHashHint")}
                value={draft.serverCertHash ?? ""}
                onChange={(event) => setOptional("serverCertHash", event.target.value)}
                spellCheck={false}
              />
            </Group>
          </div>

          {error && (
            <p
              role="alert"
              className="text-sm leading-relaxed"
              style={{ color: ink === "#FFFFFF" ? "#FFCDD2" : "#B3261E" }}
            >
              {t("error.save", { detail: error })}
            </p>
          )}
          <div className="flex shrink-0 items-center gap-3 pt-1">
            {existing && (
              <CardIconButton label={t("edit.delete")} onClick={() => void remove()}>
                <Trash2 className="size-5" aria-hidden />
              </CardIconButton>
            )}
            {/* The button takes what is left next to the delete button. */}
            <div className="min-w-0 flex-1">
              <PillButton type="submit" busy={saving}>
                {t("common.save")}
              </PillButton>
            </div>
          </div>
        </motion.form>
      </GlassCard>
    </div>
  );
}

/** A block of related fields, separated from the one above by a rule. */
function Group({
  children,
  className,
  first = false,
}: {
  children: ReactNode;
  className?: string;
  /** The group at the top of the card has nothing above it and gets no rule. */
  first?: boolean;
}) {
  const { ink } = useAppearance();
  return (
    <section
      className={cx("flex flex-col gap-5", className)}
      style={first ? undefined : { borderTop: `1px solid ${withAlpha(ink, 0.14)}`, paddingTop: 20 }}
    >
      {children}
    </section>
  );
}

/** A secret reference with a button that checks it can be read. */
function RefField({
  label,
  value,
  otp = false,
  onChange,
}: {
  label: string;
  value: string;
  otp?: boolean;
  onChange: (value: string) => void;
}) {
  const { t } = useI18n();
  const { ink } = useAppearance();
  const [status, setStatus] = useState<"idle" | "checking" | "ok" | "fail">("idle");

  const verify = async () => {
    setStatus("checking");
    try {
      await api.opVerify(value, otp);
      setStatus("ok");
    } catch {
      setStatus("fail");
    }
  };

  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-end gap-2">
        <TextField
          className="flex-1"
          label={label}
          value={value}
          placeholder="op://vault/item/field"
          spellCheck={false}
          autoComplete="off"
          onChange={(event) => {
            onChange(event.target.value);
            setStatus("idle");
          }}
        />
        <button
          type="button"
          disabled={!value || status === "checking"}
          onClick={() => void verify()}
          className={cx(
            "flex h-10 shrink-0 items-center gap-1.5 rounded-full px-4 text-sm font-normal transition",
            "active:scale-[0.98] disabled:cursor-not-allowed disabled:opacity-50",
          )}
          style={{ backgroundColor: withAlpha(ink, 0.12), color: ink }}
        >
          {status === "checking" && <Loader2 className="size-4 animate-spin" aria-hidden />}
          {t("edit.verify")}
        </button>
      </div>
      {status !== "idle" && (
        <span className="text-xs leading-relaxed opacity-70">
          {status === "ok"
            ? t("edit.verifyOk")
            : status === "fail"
              ? t("edit.verifyFail")
              : t("edit.verifyChecking")}
        </span>
      )}
    </div>
  );
}

/** A color swatch that opens the native picker; the cross returns to the default. */
function ColorField({
  label,
  value,
  customized,
  onChange,
  onClear,
}: {
  label: string;
  value: string;
  /** Whether the profile sets its own value instead of inheriting the default. */
  customized: boolean;
  onChange: (value: string) => void;
  onClear: () => void;
}) {
  const { t } = useI18n();
  const { ink } = useAppearance();
  return (
    <div className="flex items-center justify-between gap-3">
      <span className="text-sm">{label}</span>
      <div className="flex items-center gap-2">
        <label
          className="relative size-9 overflow-hidden rounded-full ring-1 ring-black/10 transition active:scale-95"
          style={{ backgroundColor: value }}
        >
          <input
            type="color"
            value={value}
            onChange={(event) => onChange(event.target.value)}
            aria-label={label}
            className="absolute inset-0 size-full cursor-pointer opacity-0"
          />
        </label>
        {customized && (
          <button
            type="button"
            onClick={onClear}
            aria-label={t("edit.resetToDefault")}
            title={t("edit.resetToDefault")}
            className="flex size-8 items-center justify-center rounded-full transition hover:opacity-80"
            style={{ color: ink }}
          >
            <X className="size-4" aria-hidden />
          </button>
        )}
      </div>
    </div>
  );
}

/** An image the user picked, with pick and remove actions. */
function ImageField({
  label,
  value,
  onPick,
  onClear,
}: {
  label: string;
  value?: string;
  onPick: () => void;
  onClear: () => void;
}) {
  const { t } = useI18n();
  const { ink } = useAppearance();
  const { imageUrl } = useConfig();
  const url = value ? imageUrl(value) : null;
  return (
    <div className="flex items-center justify-between gap-3">
      <span className="text-sm">{label}</span>
      <div className="flex items-center gap-2">
        {url && <img src={url} alt="" className="size-10 rounded-xl object-cover ring-1 ring-black/10" />}
        <button
          type="button"
          onClick={onPick}
          className="flex h-10 items-center gap-1.5 rounded-full px-4 text-sm font-medium transition active:scale-[0.98]"
          style={{ backgroundColor: withAlpha(ink, 0.12), color: ink }}
        >
          {url ? (
            <ImagePlus className="size-4" aria-hidden />
          ) : (
            <Plus className="size-4" aria-hidden />
          )}
          {t("edit.chooseImage")}
        </button>
        {url && (
          <button
            type="button"
            onClick={onClear}
            aria-label={t("edit.removeImage")}
            title={t("edit.removeImage")}
            className="flex size-8 items-center justify-center rounded-full transition hover:opacity-80"
            style={{ color: ink }}
          >
            <X className="size-4" aria-hidden />
          </button>
        )}
      </div>
    </div>
  );
}
