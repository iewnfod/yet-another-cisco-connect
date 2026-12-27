import { ChevronRight, Plus } from "lucide-react";

import { ProfileHeading } from "../components/ProfileHeading";
import { CARD_OPACITY, GlassCard, Material, PillButton } from "../components/controls";
import { useI18n } from "../i18n";
import { cx } from "../lib/cx";
import { withAlpha } from "../lib/color";
import { AppearanceProvider, useAppearance } from "../state/AppearanceContext";
import { useConfig } from "../state/ConfigContext";
import { useNavigation } from "../state/NavigationContext";
import type { Profile } from "../types";

/** The list of profiles and the button that adds one. */
export function HomeView() {
  const { config } = useConfig();
  const { navigate } = useNavigation();
  const { t } = useI18n();
  const profiles = config?.profile ?? [];

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-4">
            {/* A little free space lets the card shadows show; the negative margins
          keep the cards aligned with the bar above and the button below. */}
      <div className="-mx-2 -mt-1 -mb-2 flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-2 pt-1 pb-2">
        {profiles.length === 0 ? (
          <EmptyHint />
        ) : (
          profiles.map((profile) => (
            // Each card carries its own colors.
            <AppearanceProvider key={profile.id} profile={profile}>
              <ProfileCard profile={profile} />
            </AppearanceProvider>
          ))
        )}
      </div>
      <div className="flex shrink-0 flex-col pt-1">
        {/* Belongs to no profile, so it follows the application-wide accent color. */}
        <PillButton translucent accent onClick={() => navigate({ name: "edit" })}>
          <Plus className="size-5" aria-hidden />
          {t("home.newProfile")}
        </PillButton>
      </div>
    </div>
  );
}

/** One entry of the list, colored by its profile. */
function ProfileCard({ profile }: { profile: Profile }) {
  const { navigate } = useNavigation();
  const { cardColor, ink } = useAppearance();

  return (
    <button
      type="button"
      onClick={() => navigate({ name: "profile", profileId: profile.id })}
      className={cx(
        "group relative isolate flex w-full shrink-0 items-center rounded-2xl p-5 text-left",
        "transition duration-200 active:scale-[0.99]",
      )}
      style={{ color: ink }}
    >
      <Material
        tint={withAlpha(cardColor, CARD_OPACITY)}
        blur="backdrop-blur-xl"
        shadow="shadow-raised"
        tintClassName="group-hover:brightness-110"
      />
      <div className="min-w-0 flex-1">
        <ProfileHeading compact title={profile.title} subtitle={profile.subtitle} />
      </div>
      <ChevronRight
        className="size-5 shrink-0 opacity-60 transition-transform group-hover:translate-x-0.5"
        aria-hidden
      />
    </button>
  );
}

function EmptyHint() {
  const { t } = useI18n();
  return (
    <GlassCard className="flex flex-col gap-2 p-7">
      <h3 className="text-lg font-semibold">{t("home.empty.title")}</h3>
      <p className="text-sm leading-relaxed opacity-80">{t("home.empty.body")}</p>
    </GlassCard>
  );
}
