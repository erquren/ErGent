import { Check } from "lucide-react";
import { useEffect, useRef } from "react";
import { t } from "./i18n";

export interface SettingChoice {
  id: string;
  label: string;
  description?: string;
  disabled?: boolean;
}

export function ChatSettingChoices({
  label,
  choices,
  current,
  onSelect,
  compact = false,
  autoFocus = false,
  disabled = false,
}: {
  label: string;
  choices: SettingChoice[];
  current: string;
  onSelect: (id: string) => void;
  compact?: boolean;
  autoFocus?: boolean;
  disabled?: boolean;
}) {
  const focusId =
    choices.find((choice) => choice.id === current && !choice.disabled)?.id ??
    choices.find((choice) => !choice.disabled)?.id;
  const group = useRef<HTMLDivElement>(null);
  const previousFocusId = useRef(focusId);
  useEffect(() => {
    const previous = previousFocusId.current;
    previousFocusId.current = focusId;
    const active = document.activeElement;
    if (!autoFocus || disabled || !group.current) return;
    // Keep keyboard focus on the requested control as its device options arrive.
    if (
      active === group.current ||
      (previous !== focusId &&
        active instanceof HTMLButtonElement &&
        group.current.contains(active) &&
        active.dataset.choiceId === previous)
    ) {
      group.current
        .querySelector<HTMLElement>("button[data-dialog-autofocus]")
        ?.focus();
    }
  }, [autoFocus, disabled, focusId]);
  return (
    <div
      className="chat-setting-group"
      role="group"
      aria-label={t(label)}
      ref={group}
      tabIndex={autoFocus ? -1 : undefined}
      data-dialog-autofocus={(autoFocus && disabled) || undefined}
    >
      <div className="chat-setting-label" aria-hidden="true">
        {t(label)}
      </div>
      <div className={compact ? "chat-setting-pills" : "chat-setting-list"}>
        {choices.map((choice) => {
          const selected = current === choice.id;
          return (
            <button
              key={choice.id}
              type="button"
              className="chat-setting-choice"
              aria-pressed={selected}
              disabled={disabled || choice.disabled}
              data-choice-id={choice.id}
              data-dialog-autofocus={
                (autoFocus && !disabled && choice.id === focusId) || undefined
              }
              title={choice.description}
              onClick={() => onSelect(choice.id)}
            >
              {choice.label}
              {!compact && selected && <Check size={15} aria-hidden="true" />}
            </button>
          );
        })}
      </div>
    </div>
  );
}
