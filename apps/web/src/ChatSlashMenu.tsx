import { useLayoutEffect, useRef } from "react";
import {
  Archive,
  ClipboardCheck,
  FilePlus2,
  GitFork,
  MessageCirclePlus,
  MessageSquareText,
  Minimize2,
  Share2,
  Activity,
  BookOpen,
  Box,
  FolderPlus,
  Gauge,
  History,
  Plug,
  ShieldCheck,
  Terminal,
  X,
  Zap,
} from "lucide-react";
import { t } from "./i18n";
import type { SlashEntry } from "./useChatSlashCommands";

const icons = {
  "/review": ClipboardCheck,
  "/side": MessageCirclePlus,
  "/share": Share2,
  "/fork": GitFork,
  "/init": FilePlus2,
  "/compact": Minimize2,
  "/feedback": MessageSquareText,
  "/archive": Archive,
  "/mcp": Plug,
  "/usage": Gauge,
  "/skills": BookOpen,
  "/model": Box,
  "/fast": Zap,
  "/permissions": ShieldCheck,
  "/status": Activity,
  "/new": FolderPlus,
  "/resume": History,
};

export function ChatSlashMenu({
  id,
  tool,
  entries,
  activeIndex,
  onChoose,
  onDismiss,
  emptyMessage,
  nativeStatus,
  onOpenNative,
}: {
  id: string;
  tool: string;
  entries: readonly SlashEntry[];
  activeIndex: number;
  onChoose: (name: string) => void;
  onDismiss: () => void;
  emptyMessage?: string;
  nativeStatus?: string;
  onOpenNative?: () => void;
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
        <span aria-hidden="true">{tool}</span>
        {nativeStatus && <small role="status">{nativeStatus}</small>}
        {onOpenNative && (
          <button
            type="button"
            className="cli-launch"
            onMouseDown={(e) => e.preventDefault()}
            onClick={onOpenNative}
            title={t("打开原生 CLI 菜单")}
            aria-label={t("打开原生 CLI 菜单")}
          >
            <Terminal size={16} />
          </button>
        )}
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
        {entries.map((entry, index) => {
          const Icon = icons[entry.name as keyof typeof icons] ?? Terminal;
          return (
            <button
              key={entry.name}
              id={`${id}-${index}`}
              type="button"
              role="option"
              className="chat-slash-option"
              aria-disabled={!!entry.disabledReason}
              title={entry.disabledReason ?? entry.description}
              aria-selected={index === activeIndex}
              ref={index === activeIndex ? activeOption : undefined}
              tabIndex={-1}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => onChoose(entry.name)}
            >
              <Icon size={15} aria-hidden="true" />
              <strong>{entry.label ?? entry.name}</strong>
              <span>
                {[entry.disabledReason ?? entry.description, entry.argumentHint]
                  .filter(Boolean)
                  .join(" · ")}
              </span>
              {entry.label && <code>{entry.name}</code>}
            </button>
          );
        })}
      </div>
      {entries.length === 0 && (
        <p role="status" className="chat-slash-empty">
          {emptyMessage ?? t("没有匹配的命令")}
        </p>
      )}
    </div>
  );
}
