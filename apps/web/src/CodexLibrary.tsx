import { useEffect, useState } from "react";
import { ChevronRight, FolderOpen, MessageSquare, X } from "lucide-react";
import type { MachineInfo } from "../../../packages/protocol-ts";
import { api } from "./api";
import {
  providerNames,
  type AppServerProvider,
  type ChatSummary,
} from "./chats";
import { t } from "./i18n";
import { ModalDialog } from "./ModalDialog";

interface Entry {
  id: string;
  title: string;
  cwd: string;
}
interface Page {
  items: Entry[];
  cursor: string | null;
}

function usePage(path: string) {
  const [page, setPage] = useState<Page>({ items: [], cursor: null });
  const [cursor, setCursor] = useState<string | null>(null);
  const [retry, setRetry] = useState(0);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  useEffect(() => {
    let current = true;
    setLoading(true);
    setError("");
    const url =
      path +
      (cursor
        ? (path.includes("?") ? "&" : "?") + new URLSearchParams({ cursor })
        : "");
    api<Page>(url)
      .then((result) => {
        if (!current) return;
        setPage((previous) => {
          const entries = new Map(
            (cursor ? previous.items : []).map((e) => [e.id, e]),
          );
          for (const item of result.items) entries.set(item.id, item);
          return { items: Array.from(entries.values()), cursor: result.cursor };
        });
      })
      .catch((e) => {
        if (current) setError(e.message);
      })
      .finally(() => {
        if (current) setLoading(false);
      });
    return () => {
      current = false;
    };
  }, [path, cursor, retry]);
  return {
    ...page,
    loading,
    error,
    more: () => setCursor(page.cursor),
    retry: () => setRetry((v) => v + 1),
  };
}

function PageFooter({ page }: { page: ReturnType<typeof usePage> }) {
  if (page.loading) return <small role="status">{t("正在加载")}</small>;
  if (page.error)
    return (
      <div className="error" role="alert">
        {t(page.error)}{" "}
        <button type="button" onClick={page.retry}>
          {t("重试")}
        </button>
      </div>
    );
  if (page.cursor)
    return (
      <button type="button" className="library-more" onClick={page.more}>
        {t("加载更多")}
      </button>
    );
  return null;
}

function Threads({
  base,
  project,
  opening,
  onOpen,
}: {
  base: string;
  project: Entry | null;
  opening: string;
  onOpen: (id: string) => void;
}) {
  const page = usePage(
    base +
      "/threads" +
      (project ? "?" + new URLSearchParams({ project: project.id }) : ""),
  );
  return (
    <section className="library-threads" aria-label={t("会话")}>
      <h3>{project?.title ?? t("全部会话")}</h3>
      {project?.cwd && (
        <small className="library-path" title={project.cwd}>
          {project.cwd}
        </small>
      )}
      {page.items.map((entry) => (
        <button
          key={entry.id}
          type="button"
          className="library-thread"
          disabled={!!opening}
          onClick={() => onOpen(entry.id)}
        >
          <MessageSquare size={16} />
          <span>
            <strong>{entry.title}</strong>
            <small>
              {opening === entry.id ? t("正在打开会话") : entry.cwd}
            </small>
          </span>
          <ChevronRight size={14} />
        </button>
      ))}
      {!page.items.length && !page.loading && !page.error && !page.cursor && (
        <p>{t("暂无会话")}</p>
      )}
      <PageFooter page={page} />
    </section>
  );
}

export function CodexLibrary({
  provider,
  machine,
  onOpen,
  onClose,
}: {
  provider: AppServerProvider;
  machine: MachineInfo;
  onOpen: (chat: ChatSummary) => void;
  onClose: () => void;
}) {
  const base = `/machines/${machine.id}/${provider}`;
  const projects = usePage(base + "/projects");
  const [project, setProject] = useState<Entry | null>(null);
  const [opening, setOpening] = useState("");
  const [error, setError] = useState("");
  async function open(id: string) {
    setOpening(id);
    setError("");
    try {
      onOpen(
        await api<ChatSummary>(
          base + "/threads/" + encodeURIComponent(id),
          "POST",
        ),
      );
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setOpening("");
    }
  }
  return (
    <ModalDialog
      className="device-manager codex-library"
      labelledBy="codex-library-title"
      busy={!!opening}
      onClose={onClose}
    >
      <header className="device-manager-heading">
        <div>
          <h2 id="codex-library-title">
            {t("本机 {tool} 项目", { tool: providerNames[provider] })}
          </h2>
          <small>{machine.name}</small>
        </div>
        <button
          type="button"
          className="icon-button"
          data-dialog-autofocus
          disabled={!!opening}
          aria-label={t("关闭弹窗")}
          onClick={onClose}
        >
          <X size={18} />
        </button>
      </header>
      {error && (
        <p className="error" role="alert">
          {t(error)}
        </p>
      )}
      <div className="library-columns">
        <nav className="library-projects" aria-label={t("项目")}>
          <button
            type="button"
            aria-pressed={!project}
            onClick={() => setProject(null)}
          >
            <MessageSquare size={15} />
            <span>{t("全部会话")}</span>
          </button>
          {projects.items.map((item) => (
            <button
              type="button"
              key={item.id}
              title={item.cwd}
              aria-pressed={project?.id === item.id}
              onClick={() => setProject(item)}
            >
              <FolderOpen size={15} />
              <span>{item.title}</span>
            </button>
          ))}
          <PageFooter page={projects} />
        </nav>
        <Threads
          key={project?.id ?? ""}
          base={base}
          project={project}
          opening={opening}
          onOpen={open}
        />
      </div>
    </ModalDialog>
  );
}
