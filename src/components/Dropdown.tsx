//! A dropdown drawn by the application: the popup is a list of its own, not
//! the menu the WebView shows for a native `<select>`.
//!
//! The popup is rendered into `document.body` and positioned against the
//! trigger. The fields sit in scrolling containers inside cards whose blur
//! would otherwise clip it or cover it.

import { Check, ChevronDown } from "lucide-react";
import {
  type CSSProperties,
  type FocusEvent,
  type KeyboardEvent,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";

import { cx } from "../lib/cx";

export interface Choice {
  name: string;
  label: string;
}

/// Space between the trigger and the popup.
const GAP = 4;
/// Space left between the popup and the edge of the window.
const EDGE = 8;
/// Padding of the popup around its list, on every side.
const PADDING = 4;
/// Longest the list gets before it scrolls.
const MAX_HEIGHT = 240;

interface DropdownProps {
  value: string;
  options: Choice[];
  onChange: (value: string) => void;
  disabled?: boolean;
  /// Size and colors of the trigger, shared with the text inputs.
  className?: string;
  style?: CSSProperties;
}

/// Where the popup goes on screen. Known once it is open and measured.
interface Placement {
  left: number;
  top: number;
  width: number;
  /// Height the list may take; the rest of it scrolls.
  maxHeight: number;
}

export function Dropdown({
  value,
  options,
  onChange,
  disabled = false,
  className,
  style,
}: DropdownProps) {
  const id = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const popup = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [placement, setPlacement] = useState<Placement | null>(null);

  // Shown when `value` names no option, as a native select shows its first.
  const current = options.find((option) => option.name === value) ?? options[0];

  /// Moves the focus to an option and scrolls it into view.
  const focusOption = (index: number) => {
    const element = list.current?.children.item(index);
    if (element instanceof HTMLElement) {
      element.focus();
      element.scrollIntoView({ block: "nearest" });
    }
  };

  /// Puts the popup below the trigger, or above it when below is too short.
  const place = () => {
    const anchor = trigger.current;
    const content = list.current;
    if (!anchor || !content) return;
    const rect = anchor.getBoundingClientRect();
    const needed = content.scrollHeight + 2 * PADDING;
    const below = window.innerHeight - rect.bottom - GAP - EDGE;
    const above = rect.top - GAP - EDGE;
    const upwards = needed > below && above > below;
    const maxHeight = Math.max(Math.min(upwards ? above : below, MAX_HEIGHT), 0);
    setPlacement({
      left: rect.left,
      width: rect.width,
      top: upwards ? rect.top - GAP - Math.min(needed, maxHeight) : rect.bottom + GAP,
      maxHeight,
    });
  };

  /// Closes the popup and returns the focus to the trigger.
  const close = () => {
    setOpen(false);
    trigger.current?.focus();
  };

  const choose = (name: string) => {
    close();
    // Picking the current option once more is no change, as with a native select.
    if (name !== value) onChange(name);
  };

  // Once the popup is in the document: measure it, place it and focus the
  // current option, all before the browser paints. `place` reads the DOM and
  // the refs alone, so it does not go stale.
  useLayoutEffect(() => {
    if (!open) return;
    place();
    focusOption(Math.max(options.findIndex((option) => option.name === value), 0));
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const outside = (event: PointerEvent) => {
      const target = event.target as Node | null;
      const anchor = trigger.current;
      // The label around the trigger forwards its clicks to the trigger.
      const inside =
        popup.current?.contains(target) ||
        anchor?.contains(target) ||
        anchor?.closest("label")?.contains(target);
      if (!inside) setOpen(false);
    };
    const onScroll = (event: Event) => {
      // The list scrolling under the focused option is not the page moving.
      if (event.target !== list.current) place();
    };
    // Unlike `close`, this leaves the focus alone: the window itself lost it.
    const dismiss = () => setOpen(false);
    document.addEventListener("pointerdown", outside);
    document.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", place);
    window.addEventListener("blur", dismiss);
    return () => {
      document.removeEventListener("pointerdown", outside);
      document.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", place);
      window.removeEventListener("blur", dismiss);
    };
  }, [open]);

  const onTriggerKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    // Enter and Space click the button already; the arrows only open it.
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    setOpen(true);
  };

  const onListKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const element = document.activeElement;
    const parent = list.current;
    if (!parent || !element || element.parentElement !== parent) return;
    const last = options.length - 1;
    const index = Array.prototype.indexOf.call(parent.children, element);
    let next: number;
    switch (event.key) {
      case "ArrowDown":
        next = index >= last ? 0 : index + 1;
        break;
      case "ArrowUp":
        next = index <= 0 ? last : index - 1;
        break;
      case "Home":
        next = 0;
        break;
      case "End":
        next = last;
        break;
      case "Enter":
      case " ":
        event.preventDefault();
        choose(options[index].name);
        return;
      case "Escape":
        event.preventDefault();
        close();
        return;
      case "Tab":
        // The browser moves on from wherever the focus is when it handles Tab.
        trigger.current?.focus();
        setOpen(false);
        return;
      default:
        return;
    }
    event.preventDefault();
    focusOption(next);
  };

  const onListBlur = (event: FocusEvent<HTMLDivElement>) => {
    // Focus that leaves the popup by other means closes it too. Moving
    // between the options, or back to the trigger, does not.
    const next = event.relatedTarget;
    if (next !== trigger.current && !event.currentTarget.contains(next)) setOpen(false);
  };

  return (
    <>
      <button
        ref={trigger}
        type="button"
        role="combobox"
        disabled={disabled || options.length === 0}
        aria-expanded={open}
        aria-haspopup="listbox"
        aria-controls={open ? id : undefined}
        onClick={() => setOpen((previous) => !previous)}
        onKeyDown={onTriggerKeyDown}
        className={cx("flex items-center gap-2 text-left disabled:opacity-60", className)}
        style={style}
      >
        <span className="min-w-0 flex-1 truncate">{current?.label}</span>
        <ChevronDown
          className={cx(
            "size-4 shrink-0 text-neutral-500 transition-transform duration-200",
            open && "rotate-180",
          )}
          aria-hidden
        />
      </button>
      {open &&
        createPortal(
          <div
            ref={popup}
            className="fixed z-50 animate-pop-in rounded-2xl bg-white p-1 text-sm shadow-raised ring-1 ring-black/5"
            style={{
              left: placement?.left,
              top: placement?.top,
              width: placement?.width,
              color: "#171717",
            }}
          >
            <div
              ref={list}
              id={id}
              role="listbox"
              onKeyDown={onListKeyDown}
              onBlur={onListBlur}
              className="overflow-y-auto"
              style={{ maxHeight: placement?.maxHeight }}
            >
              {options.map((option) => {
                const selected = option.name === value;
                return (
                  <div
                    key={option.name}
                    role="option"
                    aria-selected={selected}
                    tabIndex={-1}
                    onClick={() => choose(option.name)}
                    className="flex h-9 cursor-pointer items-center justify-between gap-2 rounded-xl px-3 outline-none hover:bg-black/5 focus:bg-black/5"
                  >
                    <span className="truncate">{option.label}</span>
                    {selected && <Check className="size-4 shrink-0" aria-hidden />}
                  </div>
                );
              })}
            </div>
          </div>,
          document.body,
        )}
    </>
  );
}
