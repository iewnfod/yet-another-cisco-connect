import { useI18n } from "../i18n";
import { useAppearance } from "../state/AppearanceContext";

/**
 * Full-window background: the profile's photo, or a gradient of its card
 * color. Always behind everything else.
 *
 * A photo is covered by the `.veil` tint, which keeps it clear behind the
 * card and darkens the area where text is shown.
 */
export function Backdrop() {
  const { backdropUrl, cardColor } = useAppearance();
  return (
    <div
      aria-hidden
      className="absolute inset-0 overflow-hidden bg-cover bg-center"
      style={{
        backgroundImage: backdropUrl
          ? `url("${backdropUrl}")`
          : `linear-gradient(160deg, ${cardColor}, color-mix(in srgb, ${cardColor} 78%, #000))`,
      }}
    >
      {backdropUrl && <div className="veil absolute inset-0" />}
    </div>
  );
}

/** The hand-written application name. Only shown next to the panel, never above it. */
export function BrandTitle() {
  const { t } = useI18n();
  const { backdropInk } = useAppearance();
  return (
    <h1
      className="hidden text-right text-[42px] leading-[1.15] font-script select-none md:block"
      style={{ color: backdropInk }}
    >
      <span className="block">{t("app.name.line1")}</span>
      <span className="block">{t("app.name.line2")}</span>
    </h1>
  );
}
