import { HelpCircle } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import { cn } from "./cn";

export function HelpTip({
  label,
  content,
  className,
}: {
  label: string;
  content: string;
  className?: string;
}) {
  const [open, setOpen] = useState(false);
  const [pinned, setPinned] = useState(false);
  const rootRef = useRef<HTMLSpanElement>(null);
  const tipId = useId();
  const visible = open || pinned;

  useEffect(() => {
    if (!pinned) return;
    const onPointerDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setPinned(false);
        setOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setPinned(false);
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [pinned]);

  return (
    <span
      ref={rootRef}
      className={cn("relative inline-flex shrink-0 items-center", className)}
      onMouseEnter={() => setOpen(true)}
      onMouseLeave={() => setOpen(false)}
    >
      <button
        type="button"
        aria-label={label}
        aria-expanded={visible}
        aria-describedby={visible ? tipId : undefined}
        onClick={(e) => {
          e.stopPropagation();
          setPinned((prev) => !prev);
        }}
        onFocus={() => setOpen(true)}
        onBlur={() => {
          if (!pinned) setOpen(false);
        }}
        className="inline-flex h-4 w-4 cursor-pointer items-center justify-center rounded-full text-text-muted transition-colors hover:bg-grey-100 hover:text-text-main focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary-200"
      >
        <HelpCircle className="h-3.5 w-3.5" aria-hidden />
      </button>
      {visible && (
        <span
          id={tipId}
          role="tooltip"
          className="absolute left-0 top-full z-30 mt-1.5 w-64 max-w-[min(18rem,calc(100vw-2rem))] rounded-lg border border-border bg-surface px-2.5 py-2 text-xs font-normal leading-relaxed text-text-main shadow-md"
        >
          {content}
        </span>
      )}
    </span>
  );
}
