import { useId, useRef, useState } from "react";
import { X } from "lucide-react";
import { api } from "./api";
import { randomId } from "./browser";
import { useCliData } from "./chat-cli";
import type { ChatSummary } from "./chats";
import { t } from "./i18n";
import { ModalDialog } from "./ModalDialog";

const titles = {
  side: "侧边聊天",
  fork: "创建聊天分支",
  share: "分享聊天",
  feedback: "反馈",
  archive: "归档",
};
export type DialogAction = keyof typeof titles;

export function ChatActionDialog({
  action,
  chat,
  onClose,
  onArchive,
  onChild,
}: {
  action: DialogAction;
  chat: ChatSummary;
  onClose: () => void;
  onArchive: (chat: ChatSummary) => void;
  onChild: (child: ChatSummary, side: boolean) => void;
}) {
  const titleId = useId();
  const [reason, setReason] = useState("");
  const [worktree, setWorktree] = useState(false);
  const [token, setToken] = useState<string | null>();
  const [error, setError] = useState("");
  const [sent, setSent] = useState(false);
  const [busy, setBusy] = useState(false);
  const lock = useRef(false);
  const [requestId, setRequestId] = useState(randomId);
  const path = "/chats/" + chat.id;
  const previous = useCliData<{ token: string | null }>(
    action === "share" ? path + "/share" : undefined,
  );
  const currentToken = token === undefined ? previous?.data?.token : token;
  const shareUrl = currentToken
    ? location.origin + "/#/shared/" + currentToken
    : "";
  async function submit(revoke = false) {
    if (lock.current) return;
    lock.current = true;
    setBusy(true);
    setError("");
    try {
      switch (action) {
        case "side":
        case "fork": {
          const child = await api<ChatSummary>(path + "/fork", "POST", {
            requestId,
            newWorktree: worktree,
            side: action === "side",
          });
          onChild(child, action === "side");
          break;
        }
        case "share":
          if (revoke) {
            await api(path + "/share", "DELETE");
            setToken(null);
          } else {
            const result = await api<{ token: string }>(
              path + "/share",
              "POST",
            );
            setToken(result.token);
          }
          break;
        case "archive":
          onArchive(await api<ChatSummary>(path, "PATCH", { archived: true }));
          break;
        case "feedback":
          await api(path + "/feedback", "POST", { reason });
          setSent(true);
          break;
      }
    } catch (err) {
      setError((err as Error).message);
    } finally {
      lock.current = false;
      setBusy(false);
    }
  }
  const prompt = {
    fork: "新聊天会继承当前聊天记录。",
    side: "在侧边窗口继续当前话题，回复保存在独立聊天中。",
    share:
      "快照只包含当前的文字消息。能访问此服务并持有链接的人都可以阅读。你可以随时撤销链接。",
    feedback: "将反馈和当前会话 ID 发送给 Codex。设备日志默认关闭。",
    archive: "归档后可在设备的已归档会话中恢复。",
  };
  const button = {
    fork: "创建分支",
    side: "打开侧边聊天",
    share: "创建分享链接",
    feedback: "发送反馈",
    archive: "归档当前聊天",
  };
  return (
    <ModalDialog
      className="modal chat-action-dialog"
      labelledBy={titleId}
      busy={busy}
      onClose={onClose}
    >
      <header className="modal-heading">
        <h2 id={titleId}>{t(titles[action])}</h2>
        <button
          type="button"
          disabled={busy}
          aria-label={t("关闭弹窗")}
          onClick={onClose}
        >
          <X size={18} />
        </button>
      </header>
      <p>{t(prompt[action])}</p>
      {action === "fork" && (
        <label>
          {t("工作目录")}
          <select
            disabled={busy}
            value={worktree ? "new" : "current"}
            onChange={(e) => {
              setWorktree(e.target.value === "new");
              setRequestId(randomId());
            }}
          >
            <option value="current">
              {t("当前工作树")} · {chat.cwd}
            </option>
            <option value="new">{t("从 HEAD 新建独立工作树")}</option>
          </select>
        </label>
      )}
      {action === "feedback" && !sent && (
        <label>
          {t("反馈内容")}
          <textarea
            rows={4}
            maxLength={2000}
            value={reason}
            onChange={(e) => setReason(e.target.value)}
            disabled={busy}
            data-dialog-autofocus
          />
        </label>
      )}
      {sent && <p role="status">{t("反馈已发送")}</p>}
      {shareUrl && (
        <label>
          {t("快照链接")}
          <input readOnly value={shareUrl} onFocus={(e) => e.target.select()} />
        </label>
      )}
      {(error || previous?.error) && (
        <p role="alert" className="error">
          {t(error || previous!.error!)}
        </p>
      )}
      <footer>
        {shareUrl && (
          <>
            <a href={shareUrl} target="_blank" rel="noreferrer">
              {t("查看快照")}
            </a>
            <button disabled={busy} onClick={() => void submit(true)}>
              {t("撤销链接")}
            </button>
          </>
        )}
        {!shareUrl && !sent && (
          <button
            className="primary"
            onClick={() => void submit()}
            disabled={
              busy ||
              (action === "feedback" && !reason.trim()) ||
              (action === "share" && !previous?.data)
            }
          >
            {t(button[action])}
          </button>
        )}
      </footer>
    </ModalDialog>
  );
}
