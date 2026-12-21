import type { ReactNode } from "react";
import { cn } from "./cn";

export type SwitchProps = {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label?: ReactNode;
  "aria-label"?: string;
  disabled?: boolean;
  className?: string;
  id?: string;
};

export function Switch({
  checked,
  onChange,
  label,
  "aria-label": ariaLabel,
  disabled,
  className,
  id,
}: SwitchProps) {
  return (
    <button
      id={id}
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={ariaLabel}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cn("ui-switch", className)}
    >
      <span
        aria-hidden
        className={cn("ui-switch-track", checked ? "ui-switch-track-on" : "ui-switch-track-off")}
      >
        <span
          aria-hidden
          className={cn("ui-switch-thumb", checked ? "ui-switch-thumb-on" : "ui-switch-thumb-off")}
        />
      </span>
      {label !== undefined && (
        <span className={cn("ui-switch-label", checked ? "ui-switch-label-on" : "ui-switch-label-off")}>
          {label}
        </span>
      )}
    </button>
  );
}
