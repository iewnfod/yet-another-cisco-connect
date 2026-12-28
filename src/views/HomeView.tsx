import { ChevronRight, Plus } from "lucide-react";
import { motion } from "motion/react";
import { useMemo, useRef, useState } from "react";

import { CARD_LAYOUT, CARD_RADIUS, LIST_ITEM, cardLayoutId, useRoundCorners } from "../components/motion";
import { ProfileHeading } from "../components/ProfileHeading";
import { CARD_OPACITY, GlassCard, Material, PillButton, useCardExit } from "../components/controls";
import { useI18n } from "../i18n";
import { cx } from "../lib/cx";
import { withAlpha } from "../lib/color";
import { newProfileId } from "../lib/id";
import { AppearanceProvider, useAppearance } from "../state/AppearanceContext";
import { useConfig } from "../state/ConfigContext";
import { useNavigation } from "../state/NavigationContext";
import { type Profile } from "../types";

/** The list of profiles and the button that adds one. */
export function HomeView() {
  const { config } = useConfig();
  const { navigate, previous } = useNavigation();
  const { t } = useI18n();
  const profiles = config?.profile ?? [];
  // The button's id is fixed for as long as this list is on screen, so that
  // the editor it opens, and the profile saved from it, are the same card.
  const newId = useMemo(newProfileId, []);
  // The card last clicked, which opens while the list is still leaving.
  const [opened, setOpened] = useState<string | null>(null);
  // After leaving a profile's own screens, its card closes back into the
  // list. That card takes part in the shared transition; the rest fades in.
  const closing =
    previous?.name === "profile" || previous?.name === "edit" ? previous.profileId : undefined;

  const open = (profileId: string) => {
    setOpened(profileId);
    navigate({ name: "profile", profileId });
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-4">
      {/* A little free space lets the card shadows show; the negative margins
          keep the cards aligned with the bar above and the button below. */}
      <div className="-mx-2 -mt-1 -mb-2 flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-2 pt-1 pb-2">
        {profiles.length === 0 ? (
          <motion.div {...LIST_ITEM}>
            <EmptyHint />
          </motion.div>
        ) : (
          profiles.map((profile) => (
            // Each card carries its own colors.
            <AppearanceProvider key={profile.id} profile={profile}>
              <ProfileCard
                profile={profile}
                closing={profile.id === closing}
                raised={profile.id === opened || profile.id === closing}
                onOpen={open}
              />
            </AppearanceProvider>
          ))
        )}
      </div>
      {/* Fades the button in with the list. On the way out it stays as it is:
          the button fades by itself, or else opens into the editor. */}
      <motion.div className="flex shrink-0 flex-col pt-1" initial={LIST_ITEM.initial} animate={LIST_ITEM.animate}>
        {/* Belongs to no profile, so it follows the application-wide accent color. */}
        <PillButton
          translucent
          accent
          layoutId={newId ? cardLayoutId(newId) : undefined}
          onClick={() => navigate({ name: "edit", profileId: newId })}
        >
          <Plus className="size-5" aria-hidden />
          {t("home.newProfile")}
        </PillButton>
      </motion.div>
    </div>
  );
}

/**
 * One entry of the list, colored by its profile. It is the card that opens
 * into the profile's screen and that the screen closes back into.
 */
function ProfileCard({
  profile,
  closing,
  raised,
  onOpen,
}: {
  profile: Profile;
  /** Whether this is the card that a profile's screen closes back into. */
  closing: boolean;
  /** Whether it is drawn over the cards after it in the list. */
  raised: boolean;
  onOpen: (profileId: string) => void;
}) {
  const { cardColor, ink } = useAppearance();
  const id = cardLayoutId(profile.id);
  const exit = useCardExit(id);
  const ref = useRef<HTMLButtonElement>(null);
  // Only the card that opens, or closes back, takes part in the transition.
  const corners = useRoundCorners(CARD_RADIUS, ref, raised);

  return (
    <motion.button
      ref={ref}
      {...corners}
      type="button"
      onClick={() => onOpen(profile.id)}
      layoutId={id}
      transition={{ layout: CARD_LAYOUT }}
      // Fades only where no screen takes the card's place.
      exit={exit}
      // The closing card arrives through the shared transition. Its target
      // opacity is read off this element, so it must not start out transparent.
      initial={closing ? false : LIST_ITEM.initial}
      animate={LIST_ITEM.animate}
      className={cx(
        "group relative isolate flex w-full shrink-0 items-center rounded-2xl p-5 text-left",
        "transition-scale duration-200 active:scale-[0.99]",
        // While it opens, and again while it closes back, it grows over the
        // cards after it in the list, which are drawn above it by default.
        raised && "z-10",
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
        <ProfileHeading compact layoutId={id} title={profile.title} subtitle={profile.subtitle} />
      </div>
      {/* On the card that closes back into the list, the arrow waits until
          the card is near its list height: until then it would be drawn
          stretched along with the card. It leaves at once when a card opens. */}
      <motion.span
        className="flex shrink-0"
        initial={closing ? { opacity: 0 } : false}
        animate={{ opacity: 1 }}
        transition={closing ? { delay: 0.35, duration: 0.2 } : { duration: 0 }}
        exit={{ opacity: 0, transition: { duration: 0.12 } }}
      >
        <ChevronRight
          className="size-5 opacity-60 transition-transform group-hover:translate-x-0.5"
          aria-hidden
        />
      </motion.span>
    </motion.button>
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
