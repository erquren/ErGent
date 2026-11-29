import { useLayoutEffect, useRef } from "react";
import { X } from "lucide-react";
import { t } from "./i18n";

export function ChatSlashMenu({
  id,
  entries,
  activeIndex,
  onChoose,
  onDismiss,
  emptyMessage,
}: {
  id: string;
  entries: readonly { name: string; description: string }[];
  activeIndex: number;
  onChoose: (name: string) => void;
  onDismiss: () => void;
  emptyMessage?: string;
}) {
  const list = useRef<HTMLDivElement>(null);
  const activeOption = useRef<HTMLButtonElement>(null);
  const activeName = entries[activeIndex]?.name;
  useLayoutEffect(() => {
    const panel = list.current;
    const row = activeOption.current;
    if (!panel || !row) return;
    const keepVisible = () => {
      const top = panel.getBoundingClientRect().top + panel.clientTop;
      const bottom = top + panel.clientHeight;
      const bounds = row.getBoundingClientRect();
      if (bounds.top < top) panel.scrollTop += bounds.top - top;
      else if (bounds.bottom > bottom)
        panel.scrollTop += bounds.bottom - bottom;
    };
    keepVisible();
    const observer = new ResizeObserver(keepVisible);
    observer.observe(panel);
    return () => observer.disconnect();
  }, [activeIndex, activeName]);

  return (
    <div className="chat-slash-menu">
      <div className="chat-slash-heading">
        <span aria-hidden="true">{t("斜杠命令")}</span>
        <button
          type="button"
          aria-label={t("关闭命令菜单")}
          onMouseDown={(e) => e.preventDefault()}
          onClick={onDismiss}
        >
          <X size={16} aria-hidden="true" />
        </button>
      </div>
      <div
        id={id}
        className="chat-slash-options"
        role="listbox"
        aria-label={t("斜杠命令")}
        ref={list}
      >
        {entries.map((entry, index) => (
          <button
            key={entry.name}
            id={`${id}-${index}`}
            type="button"
            role="option"
            className="chat-slash-option"
            aria-selected={index === activeIndex}
            ref={index === activeIndex ? activeOption : undefined}
            tabIndex={-1}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => onChoose(entry.name)}
          >
            <code>{entry.name}</code>
            <span>{entry.description}</span>
          </button>
        ))}
      </div>
      {entries.length === 0 && (
        <p role="status" className="chat-slash-empty">
          {emptyMessage ?? t("没有匹配的命令")}
        </p>
      )}
    </div>
  );
}
