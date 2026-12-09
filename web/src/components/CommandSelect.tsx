import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { Check, ChevronDown, Search, X } from "lucide-react";
import type { Status } from "../lib";
import { Badge, cn } from "../ui";

export type CommandSelectOption<T extends string | number> = {
  value: T;
  label: string;
  triggerLabel?: string;
  hint?: string;
  badge?: string;
  badgeStatus?: Status;
  keywords?: readonly string[];
  disabled?: boolean;
};

type CommandSelectBaseProps<T extends string | number> = {
  options: readonly CommandSelectOption<T>[];
  id?: string;
  size?: "sm" | "md";
  placeholder?: string;
  searchPlaceholder?: string;
  emptyText?: string;
  clearLabel?: string;
  disabled?: boolean;
  className?: string;
  panelClassName?: string;
  "aria-label"?: string;
  "aria-labelledby"?: string;
};

export type CommandSelectProps<T extends string | number> = CommandSelectBaseProps<T> & (
  | { clearable: true; value: T | null; onChange: (value: T | null) => void }
  | { clearable?: false; value: T | null; onChange: (value: T) => void }
);

export type PopoverRect = { top: number; bottom: number; left: number; right: number; width: number };
export type ViewportSize = { width: number; height: number };
export type PopoverPosition = {
  placement: "bottom" | "top";
  left: number;
  width: number;
  maxListHeight: number;
  top?: number;
  bottom?: number;
};

/** Guard Enter/Arrow keys while an IME (e.g. Korean) is still composing characters. */
export function isImeComposing(event: { nativeEvent?: { isComposing?: boolean }; isComposing?: boolean; keyCode?: number }): boolean {
  return Boolean(event.nativeEvent?.isComposing || event.isComposing || event.keyCode === 229);
}

/** Filter options by multi-term case-insensitive substring match across label, hint, badge, and keywords. */
export function filterCommandOptions<T extends string | number>(
  options: readonly CommandSelectOption<T>[],
  query: string,
): CommandSelectOption<T>[] {
  const normalized = query.trim().toLowerCase();
  if (!normalized) return [...options];
  const terms = normalized.split(/\s+/);
  const rank = (opt: CommandSelectOption<T>) => {
    const label = opt.label.toLowerCase();
    if (label.startsWith(normalized)) return 0;
    if (label.includes(normalized)) return 1;
    return 2;
  };
  return options
    .filter((opt) => {
      const haystack = [opt.label, opt.triggerLabel, opt.hint, opt.badge, ...(opt.keywords ?? [])]
        .filter(Boolean)
        .join(" ")
        .toLowerCase();
      return terms.every((term) => haystack.includes(term));
    })
    .sort((a, b) => rank(a) - rank(b));
}

export function initialActiveIndex<T extends string | number>(
  options: readonly CommandSelectOption<T>[],
  value: T | null,
): number {
  if (value !== null) {
    const selectedIdx = options.findIndex((opt) => opt.value === value && !opt.disabled);
    if (selectedIdx >= 0) return selectedIdx;
  }
  return options.findIndex((opt) => !opt.disabled);
}

export function nextEnabledIndex<T extends string | number>(
  options: readonly CommandSelectOption<T>[],
  currentIndex: number,
  delta: 1 | -1,
): number {
  const len = options.length;
  if (!len) return -1;
  const start = currentIndex >= 0 && currentIndex < len ? currentIndex : delta > 0 ? -1 : 0;
  for (let step = 1; step <= len; step++) {
    const idx = ((start + delta * step) % len + len) % len;
    if (!options[idx]?.disabled) return idx;
  }
  return -1;
}

export function computePopoverPosition(
  rect: PopoverRect,
  viewport: ViewportSize,
  preferredMinWidth = 280,
): PopoverPosition {
  const MARGIN = 8;
  const GAP = 4;
  const maxWidth = Math.max(0, viewport.width - MARGIN * 2);
  const width = Math.min(maxWidth, Math.max(rect.width, Math.min(preferredMinWidth, maxWidth)));
  let left = rect.left;
  if (left + width > viewport.width - MARGIN) {
    left = rect.right - width;
  }
  left = Math.max(MARGIN, Math.min(left, Math.max(MARGIN, viewport.width - MARGIN - width)));

  const spaceBelow = viewport.height - rect.bottom - GAP - MARGIN;
  const spaceAbove = rect.top - GAP - MARGIN;
  const placement: "bottom" | "top" = spaceBelow < 220 && spaceAbove > spaceBelow ? "top" : "bottom";
  const available = placement === "bottom" ? spaceBelow : spaceAbove;
  const maxListHeight = Math.max(120, Math.min(288, available - 96));

  return {
    placement,
    left,
    width,
    maxListHeight,
    top: placement === "bottom" ? rect.bottom + GAP : undefined,
    bottom: placement === "top" ? viewport.height - rect.top + GAP : undefined,
  };
}

export function CommandSelect<T extends string | number>(props: CommandSelectProps<T>) {
  const {
    options,
    value,
    id,
    size = "md",
    placeholder = "선택",
    searchPlaceholder = "검색…",
    emptyText = "일치하는 항목이 없어요",
    clearLabel = "선택 해제",
    disabled = false,
    className,
    panelClassName,
    "aria-label": ariaLabel,
    "aria-labelledby": ariaLabelledBy,
  } = props;

  const listId = useId();
  const containerRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(-1);
  const [pos, setPos] = useState<PopoverPosition | null>(null);

  const selectedOption = useMemo(
    () => (value === null ? undefined : options.find((opt) => opt.value === value)),
    [options, value],
  );
  const filtered = useMemo(() => filterCommandOptions(options, query), [options, query]);

  const resolvedActiveIndex = useMemo(() => {
    if (!filtered.length) return -1;
    if (activeIndex >= 0 && activeIndex < filtered.length && !filtered[activeIndex]?.disabled) {
      return activeIndex;
    }
    return initialActiveIndex(filtered, value);
  }, [filtered, activeIndex, value]);

  const activeOption = resolvedActiveIndex >= 0 ? filtered[resolvedActiveIndex] : undefined;
  const showClear = Boolean(props.clearable && value !== null && !disabled);

  const close = (restoreFocus: boolean) => {
    setOpen(false);
    setQuery("");
    setActiveIndex(-1);
    if (restoreFocus) {
      triggerRef.current?.focus({ preventScroll: true });
    }
  };

  const openMenu = () => {
    if (disabled) return;
    setQuery("");
    setActiveIndex(initialActiveIndex(options, value));
    setOpen(true);
  };

  const selectOption = (opt: CommandSelectOption<T>) => {
    if (opt.disabled) return;
    if (props.clearable) {
      props.onChange(opt.value);
    } else {
      props.onChange(opt.value);
    }
    close(true);
  };

  const clearSelection = (restoreFocus: boolean) => {
    if (!props.clearable) return;
    props.onChange(null);
    close(restoreFocus);
  };

  const panelMounted = open && pos !== null;

  useLayoutEffect(() => {
    if (!open) return;
    const updatePosition = () => {
      const trigger = triggerRef.current;
      if (!trigger) return;
      const rect = trigger.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) {
        setOpen(false);
        setQuery("");
        setActiveIndex(-1);
        return;
      }
      const viewport: ViewportSize = {
        width: window.visualViewport?.width ?? window.innerWidth,
        height: window.visualViewport?.height ?? window.innerHeight,
      };
      setPos(computePopoverPosition(rect, viewport));
    };
    const onScroll = (event: Event) => {
      if (event.target instanceof Node && panelRef.current?.contains(event.target)) return;
      updatePosition();
    };
    updatePosition();
    window.addEventListener("resize", updatePosition);
    window.addEventListener("scroll", onScroll, true);
    window.visualViewport?.addEventListener("resize", updatePosition);
    return () => {
      window.removeEventListener("resize", updatePosition);
      window.removeEventListener("scroll", onScroll, true);
      window.visualViewport?.removeEventListener("resize", updatePosition);
    };
  }, [open]);

  useEffect(() => {
    if (!panelMounted) return;
    inputRef.current?.focus({ preventScroll: true });
  }, [panelMounted]);

  useEffect(() => {
    if (!open) return;
    const isInside = (target: EventTarget | null) => {
      if (!(target instanceof Node)) return false;
      return Boolean(containerRef.current?.contains(target) || panelRef.current?.contains(target));
    };
    const onPointerDown = (event: PointerEvent) => {
      if (!isInside(event.target)) {
        setOpen(false);
        setQuery("");
        setActiveIndex(-1);
      }
    };
    const onFocusIn = (event: FocusEvent) => {
      if (!isInside(event.target)) {
        setOpen(false);
        setQuery("");
        setActiveIndex(-1);
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("focusin", onFocusIn);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("focusin", onFocusIn);
    };
  }, [open]);

  useEffect(() => {
    if (!open || resolvedActiveIndex < 0) return;
    document.getElementById(`${listId}-${resolvedActiveIndex}`)?.scrollIntoView({ block: "nearest" });
  }, [open, resolvedActiveIndex, listId]);

  const onTriggerKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (disabled) return;
    if (!open && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
      event.preventDefault();
      openMenu();
    }
  };

  const onInputKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (isImeComposing(event)) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      setActiveIndex(nextEnabledIndex(filtered, resolvedActiveIndex, event.key === "ArrowDown" ? 1 : -1));
    } else if (event.key === "Enter") {
      event.preventDefault();
      event.stopPropagation();
      if (activeOption) selectOption(activeOption);
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      close(true);
    }
  };

  const onPanelKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (isImeComposing(event)) return;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      close(true);
    }
  };

  const triggerTitle = selectedOption
    ? [selectedOption.badge, selectedOption.label, selectedOption.hint].filter(Boolean).join(" · ")
    : undefined;

  const portalHost = open && typeof document !== "undefined"
    ? (triggerRef.current?.closest("dialog") ?? document.body)
    : null;

  const panelStyle: CSSProperties | undefined = pos
    ? { left: pos.left, width: pos.width, ...(pos.top !== undefined ? { top: pos.top } : { bottom: pos.bottom }) }
    : undefined;

  return (
    <div ref={containerRef} className={cn("relative min-w-0", className)}>
      <button
        ref={triggerRef}
        id={id}
        type="button"
        disabled={disabled}
        title={triggerTitle}
        aria-label={ariaLabel}
        aria-labelledby={ariaLabelledBy}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        onClick={() => (open ? close(false) : openMenu())}
        onKeyDown={onTriggerKeyDown}
        className={cn(
          "ui-field ui-select flex w-full min-w-0 items-center justify-between gap-1.5 text-left",
          `ui-select-${size}`,
          open && "border-primary ring-2 ring-primary-200",
        )}
      >
        <span className={cn("flex min-w-0 flex-1 items-center gap-1.5", showClear && "pr-6")}>
          {selectedOption?.badge && (
            <Badge status={selectedOption.badgeStatus ?? "draft"} className="shrink-0 px-1.5 py-0 text-[11px]">
              {selectedOption.badge}
            </Badge>
          )}
          <span className={cn("min-w-0 flex-1 truncate", !selectedOption && "text-text-muted")}>
            {selectedOption ? (selectedOption.triggerLabel ?? selectedOption.label) : placeholder}
          </span>
        </span>
        <ChevronDown
          className={cn("h-3.5 w-3.5 shrink-0 text-text-muted transition-transform", open && "rotate-180")}
          aria-hidden="true"
        />
      </button>
      {showClear && (
        <button
          type="button"
          aria-label={clearLabel}
          title={clearLabel}
          onClick={(event) => {
            event.stopPropagation();
            clearSelection(true);
          }}
          className="absolute top-1/2 right-7 flex h-5 w-5 -translate-y-1/2 cursor-pointer items-center justify-center rounded text-text-muted transition-colors hover:bg-grey-100 hover:text-text-main focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary-200"
        >
          <X className="h-3.5 w-3.5" aria-hidden="true" />
        </button>
      )}
      {portalHost && pos && createPortal(
        <div
          ref={panelRef}
          style={panelStyle}
          onKeyDown={onPanelKeyDown}
          className={cn(
            "fixed z-50 flex flex-col overflow-hidden rounded-xl border border-border bg-surface text-text-main shadow-lg",
            panelClassName,
          )}
        >
          <div className="flex items-center gap-2 border-b border-border px-3">
            <Search className="h-4 w-4 shrink-0 text-text-muted" aria-hidden="true" />
            <input
              ref={inputRef}
              type="text"
              value={query}
              onChange={(event) => {
                setQuery(event.target.value);
                setActiveIndex(0);
              }}
              onKeyDown={onInputKeyDown}
              placeholder={searchPlaceholder}
              aria-label={ariaLabel ? `${ariaLabel} 검색` : searchPlaceholder}
              role="combobox"
              aria-expanded={open}
              aria-controls={listId}
              aria-autocomplete="list"
              aria-activedescendant={activeOption ? `${listId}-${resolvedActiveIndex}` : undefined}
              className="h-10 min-w-0 flex-1 bg-transparent text-sm text-text-main outline-none placeholder:text-text-muted"
            />
            {query ? (
              <button
                type="button"
                aria-label="검색어 지우기"
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => {
                  setQuery("");
                  setActiveIndex(0);
                  inputRef.current?.focus({ preventScroll: true });
                }}
                className="flex h-5 w-5 shrink-0 cursor-pointer items-center justify-center rounded text-text-muted transition-colors hover:bg-grey-100 hover:text-text-main"
              >
                <X className="h-3.5 w-3.5" aria-hidden="true" />
              </button>
            ) : (
              <kbd className="hidden rounded border border-border px-1.5 text-[11px] text-text-muted sm:inline">Esc</kbd>
            )}
          </div>
          {filtered.length > 0 ? (
            <ul
              id={listId}
              role="listbox"
              aria-label={ariaLabel}
              aria-labelledby={ariaLabelledBy}
              style={{ maxHeight: pos.maxListHeight }}
              className="overflow-y-auto p-1.5"
            >
              {filtered.map((opt, i) => {
                const isSelected = value !== null && opt.value === value;
                const isActive = i === resolvedActiveIndex;
                return (
                  <li
                    key={String(opt.value)}
                    id={`${listId}-${i}`}
                    role="option"
                    aria-selected={isSelected}
                    aria-disabled={opt.disabled || undefined}
                    onMouseDown={(event) => event.preventDefault()}
                    onMouseMove={() => {
                      if (!opt.disabled && i !== resolvedActiveIndex) setActiveIndex(i);
                    }}
                    onClick={() => selectOption(opt)}
                    className={cn(
                      "flex items-start gap-2 rounded-lg px-2.5 py-2 text-sm transition-colors",
                      opt.disabled ? "cursor-not-allowed opacity-50" : "cursor-pointer",
                      isActive ? "bg-primary-50 text-primary-700" : "text-text-main",
                    )}
                  >
                    <Check
                      className={cn("mt-0.5 h-3.5 w-3.5 shrink-0 text-primary", !isSelected && "opacity-0")}
                      aria-hidden="true"
                    />
                    <div className="min-w-0 flex-1">
                      <div className="flex min-w-0 items-center gap-1.5">
                        {opt.badge && (
                          <Badge status={opt.badgeStatus ?? "draft"} className="shrink-0 px-1.5 py-0 text-[11px]">
                            {opt.badge}
                          </Badge>
                        )}
                        <span className={cn("min-w-0 truncate", isSelected && "font-medium")}>{opt.label}</span>
                      </div>
                      {opt.hint && (
                        <span className="mt-0.5 block truncate text-xs text-text-muted">{opt.hint}</span>
                      )}
                    </div>
                  </li>
                );
              })}
            </ul>
          ) : (
            <ul id={listId} role="listbox" aria-label={ariaLabel} aria-labelledby={ariaLabelledBy} className="p-1.5">
              <li role="presentation">
                <p role="status" className="px-3 py-5 text-center text-xs text-text-muted">{emptyText}</p>
              </li>
            </ul>
          )}
          {props.clearable && value !== null && (
            <div className="border-t border-border p-1.5">
              <button
                type="button"
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => clearSelection(true)}
                className="flex w-full cursor-pointer items-center justify-center gap-1.5 rounded-lg px-2.5 py-1.5 text-xs font-medium text-text-muted transition-colors hover:bg-grey-100 hover:text-text-main"
              >
                <X className="h-3.5 w-3.5" aria-hidden="true" />
                {clearLabel}
              </button>
            </div>
          )}
        </div>,
        portalHost,
      )}
    </div>
  );
}
