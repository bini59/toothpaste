import type { ReactNode } from "react";
import { cn } from "./cn";

export type SegmentedOption<T extends string | number> = {
  value: T;
  label: ReactNode;
  disabled?: boolean;
};

export type SegmentedControlProps<T extends string | number> = {
  options: readonly SegmentedOption<T>[];
  value: T;
  onChange: (value: T) => void;
  "aria-label": string;
  size?: "xs" | "sm";
  className?: string;
};

export function SegmentedControl<T extends string | number>({
  options,
  value,
  onChange,
  "aria-label": ariaLabel,
  size = "sm",
  className,
}: SegmentedControlProps<T>) {
  return (
    <div role="group" aria-label={ariaLabel} className={cn("ui-segmented", className)}>
      {options.map((opt) => {
        const active = opt.value === value;
        return (
          <button
            key={String(opt.value)}
            type="button"
            aria-pressed={active}
            disabled={opt.disabled}
            onClick={() => onChange(opt.value)}
            className={cn(
              "ui-segmented-item",
              `ui-segmented-item-${size}`,
              active ? "ui-segmented-item-active" : "ui-segmented-item-inactive",
            )}
          >
            {opt.label}
          </button>
        );
      })}
    </div>
  );
}
