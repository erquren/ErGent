import { useId, type ComponentProps, type ReactNode } from "react";
import { Loader, Plus, X, Zap } from "lucide-react";
import {
  ChatSettingsFields,
  type ChatSettingsTarget,
  type ModelCatalog,
} from "./ChatSettings";
import {
  permissionLabels,
  providerNames,
  reasoningLabel,
  usesAppServer,
  type ChatModel,
  type ChatProvider,
  type ChatSettings,
} from "./chats";
import { t } from "./i18n";
import { ModalDialog } from "./ModalDialog";
import "./chat-composer-toolbar.css";

function defaultPermissionLabel(
  defaults: ModelCatalog["defaults"] | null | undefined,
) {
  switch (defaults?.sandbox) {
    case "readOnly":
      return "只读";
    case "workspaceWrite":
      if (defaults.approvalPolicy === "on-request") return "按需审批";
      if (defaults.approvalPolicy === "never") return "工作区自动执行";
      return "工作区可写";
    case "dangerFullAccess":
      if (defaults.approvalPolicy === "never") return "完全访问";
  }
  return "设备默认";
}

export function ChatComposerToolbar({
  provider,
  settings,
  catalog,
  defaults,
  attachment,
  onPermissions,
  onModel,
  actions,
  disabled,
}: {
  provider: ChatProvider;
  settings: ChatSettings;
  catalog?: ChatModel[];
  defaults?: ModelCatalog["defaults"] | null;
  attachment?: { onClick: () => void; disabled?: boolean; preparing?: boolean };
  onPermissions?: () => void;
  onModel?: () => void;
  actions?: ReactNode;
  disabled?: boolean;
}) {
  const appServer = usesAppServer(provider);
  const devicePermissions = appServer && settings.permissionMode === "default";
  const elevated =
    settings.permissionMode === "fullAccess" ||
    settings.providerMode === "bypassPermissions" ||
    (devicePermissions && defaults?.sandbox === "dangerFullAccess");
  const permission = t(
    devicePermissions
      ? defaultPermissionLabel(defaults)
      : (settings.providerMode ??
          (settings.permissionMode === "fullAccess"
            ? "完全访问"
            : permissionLabels[settings.permissionMode])),
  );
  const permissionTitle = devicePermissions
    ? [
        t("设备默认"),
        defaults?.sandbox && `sandbox=${defaults.sandbox}`,
        defaults?.approvalPolicy && `approval=${defaults.approvalPolicy}`,
      ]
        .filter(Boolean)
        .join(" · ")
    : permission;
  const effectiveModel = settings.model ?? defaults?.model;
  const model = catalog?.find((m) =>
    effectiveModel ? m.id === effectiveModel : m.isDefault,
  );
  const modelName = appServer
    ? model?.displayName || effectiveModel || model?.id || t("默认模型")
    : providerNames[provider];
  const sameDefaultModel =
    !settings.model || settings.model === defaults?.model;
  const effort =
    settings.reasoningEffort ??
    (sameDefaultModel ? defaults?.reasoningEffort : null);
  const resolvedEffort = effort || model?.defaultReasoningEffort;
  const effortName = resolvedEffort
    ? t(reasoningLabel(resolvedEffort))
    : t("默认强度");
  const effortTitle =
    !effort && model?.defaultReasoningEffort
      ? t("{effort}（模型默认）", { effort: effortName })
      : effortName;
  const tier =
    settings.serviceTier ??
    (sameDefaultModel || model?.supportsFast ? defaults?.serviceTier : null);
  const fast = appServer && (tier === "fast" || tier === "priority");
  const modelText = (
    <>
      {fast && (
        <Zap
          className="composer-fast"
          size={13}
          fill="currentColor"
          role="img"
          aria-label="Fast"
        />
      )}
      <span className="composer-model-name">{modelName}</span>
      {appServer && <span className="composer-effort">{effortName}</span>}
    </>
  );
  const modelTitle = [fast && "Fast", modelName, appServer && effortTitle]
    .filter(Boolean)
    .join(" · ");
  return (
    <div className="chat-compose-tools composer-toolbar">
      {attachment && (
        <button
          className="composer-attach"
          type="button"
          disabled={attachment.disabled}
          aria-label={t(attachment.preparing ? "正在处理文件" : "添加文件")}
          title={t("添加文件")}
          onClick={attachment.onClick}
        >
          {attachment.preparing ? (
            <Loader size={17} aria-hidden="true" />
          ) : (
            <Plus size={18} aria-hidden="true" />
          )}
        </button>
      )}
      {onPermissions ? (
        <button
          className="composer-permission"
          type="button"
          disabled={disabled}
          data-elevated={elevated || undefined}
          aria-label={t("执行权限")}
          aria-description={permissionTitle}
          aria-haspopup="dialog"
          title={permissionTitle}
          onClick={onPermissions}
        >
          <span>{permission}</span>
        </button>
      ) : (
        <span
          className="composer-permission"
          title={permissionTitle}
          data-elevated={elevated || undefined}
        >
          <span>{permission}</span>
        </span>
      )}
      {onModel ? (
        <button
          className="composer-model"
          type="button"
          disabled={disabled}
          aria-label={t("模型与思考强度")}
          aria-description={modelTitle}
          aria-haspopup="dialog"
          title={modelTitle}
          onClick={onModel}
        >
          {modelText}
        </button>
      ) : (
        <span className="composer-model" title={modelTitle}>
          {modelText}
        </span>
      )}
      {actions && <div className="chat-send-actions">{actions}</div>}
    </div>
  );
}

type SettingsDialogProps = Omit<
  ComponentProps<typeof ChatSettingsFields>,
  "onChange" | "initialTarget"
> & {
  target: ChatSettingsTarget;
  onChange: (value: ChatSettings) => boolean | void | Promise<boolean | void>;
  onClose: () => void;
  busy?: boolean;
  disabledReason?: string;
  error?: string;
};

export function ChatComposerSettingsDialog({
  target,
  onClose,
  onChange,
  busy,
  disabledReason,
  error,
  ...fields
}: SettingsDialogProps) {
  const heading = useId();
  const permissions = target === "permissions";
  return (
    <ModalDialog
      className="modal chat-settings-modal composer-settings-dialog"
      labelledBy={heading}
      busy={busy}
      onClose={onClose}
    >
      <header className="modal-heading">
        <h2 id={heading}>{t(permissions ? "执行权限" : "模型与思考强度")}</h2>
        <button
          type="button"
          aria-label={t("关闭弹窗")}
          disabled={busy}
          onClick={onClose}
        >
          <X size={18} aria-hidden="true" />
        </button>
      </header>
      <ChatSettingsFields
        {...fields}
        initialTarget={target}
        onChange={async (next) => {
          const saved = await onChange(next);
          if (saved !== false && permissions) onClose();
        }}
      />
      {disabledReason && <small>{t(disabledReason)}</small>}
      {error && (
        <div className="error" role="alert">
          {t(error)}
        </div>
      )}
      {!permissions && (
        <button
          className="composer-settings-done"
          type="button"
          onClick={onClose}
          disabled={busy}
        >
          {t("完成")}
        </button>
      )}
    </ModalDialog>
  );
}
