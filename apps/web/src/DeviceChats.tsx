import { useEffect, useState } from "react";
import {
  Archive,
  ArchiveRestore,
  Check,
  MessageSquare,
  Pencil,
  Plus,
  X,
} from "lucide-react";
import type { MachineInfo } from "../../../packages/protocol-ts";
import { ModalDialog } from "./ModalDialog";
import { api } from "./api";
import type { ChatSummary } from "./chats";
import { t } from "./i18n";
import { normalizeName, nameValidationMessage } from "./names";

export function DeviceChats({
  machine,
  chats,
  onClose,
  onCreate,
  onSelect,
  onUpdate,
}: {
  machine: MachineInfo;
  chats: ChatSummary[];
  onClose: () => void;
  onCreate: () => void;
  onSelect: (chat: ChatSummary) => void;
  onUpdate: (chat: ChatSummary) => void;
}) {
  const [archived, setArchived] = useState(false);
  const [archiveItems, setArchiveItems] = useState<ChatSummary[]>([]);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [rename, setRename] = useState("");
  const [title, setTitle] = useState("");
  useEffect(() => {
    if (!archived) return;
    let closed = false;
    setLoading(true);
    api<{ items: ChatSummary[] }>(`/machines/${machine.id}/chats?archived=true`)
      .then((r) => {
        if (!closed) setArchiveItems(r.items);
      })
      .catch((e) => {
        if (!closed) setError(e.message);
      })
      .finally(() => {
        if (!closed) setLoading(false);
      });
    return () => {
      closed = true;
    };
  }, [archived, machine.id]);
  async function update(
    id: string,
    patch: { title?: string; archived?: boolean },
  ) {
    setBusy(true);
    setError("");
    try {
      const chat = await api<ChatSummary>(`/chats/${id}`, "PATCH", patch);
      onUpdate(chat);
      setArchiveItems((items) =>
        chat.archived
          ? [chat, ...items.filter((item) => item.id !== id)]
          : items.filter((item) => item.id !== id),
      );
      setRename("");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  const visible = archived ? archiveItems : chats;
  return (
    <ModalDialog
      className="device-manager chat-manager"
      labelledBy="chat-manager-title"
      busy={busy}
      onClose={onClose}
    >
      <header className="device-manager-heading">
        <div>
          <h2 id="chat-manager-title">{t("会话管理")}</h2>
          <small>{machine.name}</small>
        </div>
        <div className="device-heading-actions">
          <button
            type="button"
            aria-label={t("新建会话")}
            disabled={busy || !machine.online}
            onClick={onCreate}
          >
            <Plus size={20} />
          </button>
          <button
            type="button"
            data-dialog-autofocus
            aria-label={t("关闭弹窗")}
            disabled={busy}
            onClick={onClose}
          >
            <X size={20} />
          </button>
        </div>
      </header>
      <div className="chat-section-switch">
        {[false, true].map((a) => (
          <button
            key={String(a)}
            type="button"
            aria-pressed={archived === a}
            disabled={busy}
            onClick={() => {
              setArchived(a);
              setRename("");
              setError("");
            }}
          >
            {t(a ? "已归档" : "当前会话")}
          </button>
        ))}
      </div>
      {error && (
        <p role="alert" className="error">
          {t(error)}
        </p>
      )}
      <div className="device-manager-list">
        {loading && archived ? (
          <p>{t("正在载入会话")}</p>
        ) : visible.length === 0 ? (
          <p className="device-manager-empty">{t("暂无会话")}</p>
        ) : (
          <ul>
            {visible.map((chat) => (
              <li key={chat.id} className="chat-manage-row">
                {rename === chat.id ? (
                  <form
                    onSubmit={(e) => {
                      e.preventDefault();
                      void update(chat.id, { title: normalizeName(title) });
                    }}
                  >
                    <input
                      aria-label={t("会话名称")}
                      required
                      autoFocus
                      value={title}
                      onChange={(e) => {
                        setTitle(e.target.value);
                        e.target.setCustomValidity(
                          t(nameValidationMessage(e.target.value)),
                        );
                      }}
                    />
                    <button aria-label={t("保存名称")} disabled={busy}>
                      <Check size={16} />
                    </button>
                    <button
                      type="button"
                      aria-label={t("取消")}
                      disabled={busy}
                      onClick={() => setRename("")}
                    >
                      <X size={16} />
                    </button>
                  </form>
                ) : (
                  <>
                    <button
                      type="button"
                      className="device-terminal-row"
                      disabled={busy || archived}
                      onClick={() => onSelect(chat)}
                    >
                      <MessageSquare size={16} />
                      <span>{chat.title}</span>
                    </button>
                    <button
                      type="button"
                      aria-label={t("重命名 {name}", { name: chat.title })}
                      disabled={busy}
                      onClick={() => {
                        setTitle(chat.title);
                        setRename(chat.id);
                      }}
                    >
                      <Pencil size={15} />
                    </button>
                    <button
                      type="button"
                      aria-label={t(archived ? "恢复 {name}" : "归档 {name}", {
                        name: chat.title,
                      })}
                      disabled={
                        busy ||
                        [
                          "creating",
                          "running",
                          "approval",
                          "question",
                        ].includes(chat.status)
                      }
                      onClick={() =>
                        void update(chat.id, { archived: !archived })
                      }
                    >
                      {archived ? (
                        <ArchiveRestore size={16} />
                      ) : (
                        <Archive size={16} />
                      )}
                    </button>
                  </>
                )}
              </li>
            ))}
          </ul>
        )}
      </div>
    </ModalDialog>
  );
}
