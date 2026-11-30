import { X } from "lucide-react";
import { ModalDialog } from "./ModalDialog";
import {
  permissionLabels,
  providerNames,
  reasoningLabel,
  type ChatSummary,
} from "./chats";
import { t } from "./i18n";
import "./chat-status.css";

export function ChatStatusDialog({
  chat,
  online,
  statusLabel,
  onClose,
}: {
  chat: ChatSummary;
  online: boolean;
  statusLabel: string;
  onClose: () => void;
}) {
  const deviceDefault = t("设备默认");
  const speed = chat.serviceTier === "fast" ? "Fast" : t("标准");
  return (
    <ModalDialog
      className="modal chat-status-dialog"
      labelledBy="chat-status-title"
      onClose={onClose}
    >
      <header className="modal-heading">
        <h2 id="chat-status-title">{t("会话状态")}</h2>
        <button
          type="button"
          data-dialog-autofocus
          aria-label={t("关闭弹窗")}
          onClick={onClose}
        >
          <X size={18} aria-hidden="true" />
        </button>
      </header>
      <dl>
        <div>
          <dt>{t("会话工具")}</dt>
          <dd>{providerNames[chat.provider ?? "codex"]}</dd>
        </div>
        <div>
          <dt>{t("状态")}</dt>
          <dd>
            <i className={`dot ${online ? "green" : ""}`} aria-hidden="true" />
            {online ? "" : t("离线 · 上次状态：")}
            {t(statusLabel)}
          </dd>
        </div>
        <div>
          <dt>{t("工作目录")}</dt>
          <dd>
            <code>{chat.cwd}</code>
          </dd>
        </div>
        <div>
          <dt>{t("模型")}</dt>
          <dd>{chat.model?.toUpperCase() ?? deviceDefault}</dd>
        </div>
        <div>
          <dt>{t("思考强度")}</dt>
          <dd>
            {chat.reasoningEffort
              ? t(reasoningLabel(chat.reasoningEffort))
              : deviceDefault}
          </dd>
        </div>
        <div>
          <dt>{t("响应速度")}</dt>
          <dd>{chat.serviceTier ? speed : deviceDefault}</dd>
        </div>
        <div>
          <dt>{t("执行权限")}</dt>
          <dd>
            {t(
              chat.providerMode ??
                permissionLabels[chat.permissionMode ?? "default"],
            )}
          </dd>
        </div>
      </dl>
    </ModalDialog>
  );
}
