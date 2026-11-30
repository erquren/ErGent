import { useEffect, useState } from "react";
import { RotateCw } from "lucide-react";
import { api } from "./api";
import { t } from "./i18n";
import { ChatSettingChoices, type SettingChoice } from "./ChatSettingChoices";
import {
  usesAppServer,
  permissionLabels,
  providerNames,
  type ChatSettings,
  type ChatProvider,
  type PermissionMode,
} from "./chats";

interface Permissions {
  currentMode: string | null;
  modes: { id: string; label: string; description?: string | null }[];
  details?: string | null;
}

const descriptions: Record<PermissionMode, string> = {
  default: "遵循此设备上的 {tool} 沙盒和审批设置。",
  onRequest: "在工作区沙盒中执行，需要提升权限时在会话里请求审批。",
  alwaysAllow: "自动执行工作区沙盒允许的操作。超出沙盒的操作会被阻止。",
  fullAccess:
    "以设备用户的权限执行命令、访问网络和读写工作区以外的文件，无需逐次审批。",
};

export function ChatPermissionFields({
  provider,
  machineId,
  cwd,
  permissionControls,
  value,
  onChange,
  autoFocus,
}: {
  provider: ChatProvider;
  machineId: string;
  cwd: string;
  permissionControls: boolean;
  value: ChatSettings;
  onChange: (next: ChatSettings) => void;
  autoFocus: boolean;
}) {
  const [permissions, setPermissions] = useState<Permissions | null>(null);
  const [error, setError] = useState("");
  const [attempt, setAttempt] = useState(0);
  const lookup = permissionControls && !!cwd.trim();
  useEffect(() => {
    setPermissions(null);
    setError("");
    if (!lookup) return;
    let cancelled = false;
    const timer = setTimeout(() => {
      const params = new URLSearchParams({ provider, cwd });
      api<Permissions>(`/machines/${machineId}/chat-permissions?${params}`)
        .then((result) => {
          if (!cancelled) setPermissions(result);
        })
        .catch((e) => {
          if (!cancelled) setError((e as Error).message);
        });
    }, 250);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [provider, machineId, cwd, lookup, attempt]);

  const appServer = usesAppServer(provider);
  const mode = appServer ? value.permissionMode : (value.providerMode ?? "");
  const reported = permissions?.modes.find(
    (m) => m.id === permissions.currentMode,
  );
  const choices: SettingChoice[] = [];
  if (appServer) {
    for (const id of Object.keys(permissionLabels) as PermissionMode[]) {
      const available = permissions?.modes.length
        ? permissions.modes.some((m) => m.id === id)
        : id !== "fullAccess" || permissionControls;
      if (available || mode === id) {
        choices.push({
          id,
          label: t(permissionLabels[id]),
          disabled:
            !available ||
            (lookup && !permissions && !error && id !== "default"),
          description: t(descriptions[id], { tool: providerNames[provider] }),
        });
      }
    }
  } else {
    choices.push({ id: "", label: t("设备默认") });
    for (const option of permissions?.modes ?? []) {
      choices.push({
        id: option.id,
        label: t(option.label),
        description: option.description ? t(option.description) : undefined,
      });
    }
    if (mode && !choices.some((c) => c.id === mode)) {
      choices.push({ id: mode, label: mode, disabled: true });
    }
  }
  const description = choices.find((choice) => choice.id === mode)?.description;
  return (
    <>
      <ChatSettingChoices
        label="执行权限"
        choices={choices}
        current={mode}
        autoFocus={autoFocus}
        onSelect={(id) =>
          onChange(
            appServer
              ? { ...value, permissionMode: id as PermissionMode }
              : { ...value, providerMode: id || null },
          )
        }
      />
      {description && <small>{description}</small>}
      {lookup && !permissions && !error && (
        <small role="status">{t("正在读取设备权限…")}</small>
      )}
      {permissions && (
        <small>
          {permissions.currentMode
            ? t("此目录的设备默认权限：{mode}", {
                mode: t(reported?.label ?? permissions.currentMode),
              })
            : t("此工具未报告此目录的默认权限。")}
          {permissions.details && <> {t(permissions.details)}</>}
        </small>
      )}
      {error && (
        <div className="chat-model-error">
          <span>{t(error)}</span>
          <button
            type="button"
            aria-label={t("重新读取权限")}
            onClick={() => setAttempt((n) => n + 1)}
          >
            <RotateCw size={15} />
          </button>
        </div>
      )}
    </>
  );
}
