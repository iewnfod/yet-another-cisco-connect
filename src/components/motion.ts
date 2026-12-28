//! Transitions between the forms a card takes: a list card opens into its
//! detail card, the "new profile" button into an empty editor, the settings
//! button into the settings card.
//!
//! Two elements that carry the same `layoutId` are measured, and the one
//! that arrives is animated from the place and size of the one that left.
//! The leaving card is kept until that animation ends.

import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import { useIsPresent, type TargetAndTransition, type Transition } from "motion/react";

import type { View } from "../state/NavigationContext";
import type { AppConfig } from "../types";

/** The id shared by a profile's list card, detail card and edit card. */
export function cardLayoutId(profileId: string): string {
  return `card:${profileId}`;
}

/** The id shared by the settings button and the settings card. */
export const SETTINGS_CARD_LAYOUT_ID = "card:settings";

/// Tailwind's `md` breakpoint, where the top bar moves from above the card
/// to beside it.
export const MD = "(min-width: 48rem)";

/// How a card opens into another and closes back into it.
export const CARD_LAYOUT: Transition = { type: "spring", visualDuration: 0.45, bounce: 0.15 };

/**
 * How a shared card leaves when nothing takes its place, as a deleted one
 * does. Where another card takes its place, the shared transition sets the
 * opacity instead, and this must not be set: motion plays an exit animation
 * with precedence over that opacity, and both cards would fade at once.
 */
export const CARD_EXIT: TargetAndTransition = { opacity: 0, transition: { duration: 0.2 } };

/**
 * Whether the screen shows an element of the same shared id, which a card
 * that is leaving hands over to.
 *
 * The "new profile" button makes a new id every time the list mounts, so an
 * editor that made a profile and was left has nothing to hand over to.
 */
export function screenShowsCard(
  view: View,
  config: AppConfig | null,
  layoutId: string,
): boolean {
  switch (view.name) {
    case "home":
      return config?.profile.some((profile) => cardLayoutId(profile.id) === layoutId) ?? false;
    case "profile":
    case "edit":
      return view.profileId !== undefined && cardLayoutId(view.profileId) === layoutId;
    case "settings":
      return layoutId === SETTINGS_CARD_LAYOUT_ID;
  }
}

/** The three states of a fade that motion components spread over their props. */
interface Fade {
  initial: TargetAndTransition;
  animate: TargetAndTransition;
  exit: TargetAndTransition;
}

/**
 * What a card holds besides its heading: the gateway and the button, a form.
 * It arrives once the card has mostly opened, and leaves before the card
 * starts to close.
 */
export const CARD_CONTENT = {
  initial: { opacity: 0, y: 8 },
  animate: { opacity: 1, y: 0, transition: { delay: 0.12, duration: 0.25, ease: "easeOut" } },
  exit: { opacity: 0, transition: { duration: 0.15 } },
} as const satisfies Fade;

/** A list card other than the one opening or closing, and the rest of the list. */
export const LIST_ITEM = {
  initial: { opacity: 0, y: 6 },
  animate: { opacity: 1, y: 0, transition: { delay: 0.1, duration: 0.25, ease: "easeOut" } },
  exit: { opacity: 0, transition: { duration: 0.2 } },
} as const satisfies Fade;

/** Corner radius of every card, as `rounded-2xl` draws it. */
export const CARD_RADIUS = 16;
/** The radius the "new profile" button shows, 40px high and `rounded-full`. */
export const PILL_RADIUS = 20;
/** The radius a 36px icon button shows, `rounded-full`. */
export const ROUND_BUTTON_RADIUS = 18;

/**
 * Keeps a shared element's corners round while motion scales it from one
 * size to another.
 *
 * A radius in pixels is stretched along with the element: a list card that
 * grows seven times taller gets corners sweeping over a hundred pixels. For
 * as long as the shared transition runs, the radius is set to the corner's
 * size divided by the element's own scale on each axis, which comes out even
 * on screen. Motion's own correction goes by the scale of whichever element
 * arrived, the wrong one for the element that leaves; here each element reads
 * its own transform.
 *
 * The transform is read whenever motion writes the element's style, which it
 * does every frame of the transition; the observer's callback runs in the
 * same frame, before the page is painted, so no frame goes by uncorrected.
 *
 * The element that arrives starts with motion's layout callbacks. The one
 * that leaves follows the other's transition without one of its own, so it
 * gets no callback: it starts when it is told to leave. `shared` keeps an
 * element with no id to share from starting then.
 *
 * Takes the element's `ref` and gives what to spread over the motion
 * component that holds it.
 */
export function useRoundCorners<T extends HTMLElement>(
  radius: number,
  ref: RefObject<T | null>,
  shared: boolean,
) {
  const isPresent = useIsPresent();
  const observer = useRef<MutationObserver | null>(null);

  const stop = useCallback(() => {
    observer.current?.disconnect();
    observer.current = null;
    // Back to the radius the element's class draws.
    if (ref.current) ref.current.style.borderRadius = "";
  }, [ref]);

  const start = useCallback(() => {
    const element = ref.current;
    if (!element || observer.current) return;
    // The transform as last corrected for; writing the radius changes the
    // style too, and that is not a new transform.
    let seen = "";
    const correct = () => {
      const { transform } = getComputedStyle(element);
      if (transform === seen) return;
      seen = transform;
      // The scale is where the element's own transform stretches it: the
      // first and fourth of the six numbers of a `matrix()`.
      const [x, , , y] =
        transform === "none" ? [1, 0, 0, 1] : transform.slice(7, -1).split(",").map(Number);
      element.style.borderRadius = `${radius / x}px / ${radius / y}px`;
    };
    observer.current = new MutationObserver(correct);
    observer.current.observe(element, { attributes: true, attributeFilter: ["style"] });
    correct();
  }, [radius, ref]);

  useEffect(() => {
    if (shared && !isPresent) start();
  }, [shared, isPresent, start]);

  // On unmounting too, as a leaving element is taken away without notice.
  useEffect(() => stop, [stop]);

  return { onLayoutAnimationStart: start, onLayoutAnimationComplete: stop };
}

/** Whether a media query holds, kept current as the window changes. */
export function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() => window.matchMedia(query).matches);
  useEffect(() => {
    const list = window.matchMedia(query);
    const update = () => setMatches(list.matches);
    update();
    list.addEventListener("change", update);
    return () => list.removeEventListener("change", update);
  }, [query]);
  return matches;
}
