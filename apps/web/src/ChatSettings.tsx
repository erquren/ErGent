import { useEffect, useRef, useState } from "react";
import { ChevronDown, RotateCw } from "lucide-react";
import { api } from "./api";
import { t } from "./i18n";
import {
  permissionLabels,
  reasoningLabel,
  type ChatModel,
  type ChatSettings,
  type PermissionMode,
  type ServiceTier,
} from "./chats";

interface ModelCatalog {
  models: ChatModel[];
  inferenceControls?: boolean;
}

const descriptions: Record<PermissionMode, string> = {
  default: "遵循此设备上的 Codex 沙盒和审批设置。",
  onRequest: "在工作区沙盒中执行，需要提升权限时在会话里请求审批。",
  alwaysAllow: "自动执行工作区沙盒允许的操作。超出沙盒的操作会被阻止。",
};

export type ChatSettingsTarget = "model" | "speed" | "permissions";

export function ChatSettingsFields({
  machineId,
  cwd,
  value,
  disabled = false,
  initialTarget,
  onChange,
}: {
  machineId: string;
  cwd: string;
  value: ChatSettings;
  disabled?: boolean;
  initialTarget?: ChatSettingsTarget;
  onChange: (value: ChatSettings) => void;
}) {
  const [catalog, setCatalog] = useState<ModelCatalog | null>(null);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const speedPicker = useRef<HTMLSpanElement>(null);
  // Look up models only when the settings form is visible. Wait for path edits to settle.
  useEffect(() => {
    let cancelled = false;
    setCatalog(null);
    setError("");
    if (disabled || !cwd.trim()) {
      setLoading(false);
      return;
    }
    setLoading(true);
    const timer = setTimeout(() => {
      api<ModelCatalog>(
        `/machines/${machineId}/chat-models?cwd=${encodeURIComponent(cwd)}`,
      )
        .then((result) => {
          if (!cancelled) setCatalog(result);
        })
        .catch((e) => {
          if (!cancelled) setError((e as Error).message);
        })
        .finally(() => {
          if (!cancelled) setLoading(false);
        });
    }, 450);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [machineId, cwd, disabled, attempt]);

  const models = catalog?.models ?? [];
  const findModel = (id: string | null) =>
    models.find((model) => (id ? model.id === id : model.isDefault));
  const selected = findModel(value.model);
  const inferenceAvailable = !!catalog?.inferenceControls;
  const efforts = inferenceAvailable
    ? (selected?.supportedReasoningEfforts ?? [])
    : [];
  const canSetTier = inferenceAvailable && !!selected;
  const supportsFast = canSetTier && !!selected?.supportsFast;
  useEffect(() => {
    // The speed control loads after the dialog opens. Transfer focus only
    // while the user is still waiting at that control.
    if (
      canSetTier &&
      initialTarget === "speed" &&
      document.activeElement === speedPicker.current
    ) {
      speedPicker.current?.querySelector("select")?.focus();
    }
  }, [canSetTier, initialTarget]);

  function selectModel(id: string | null) {
    const next = findModel(id);
    onChange({
      ...value,
      model: id,
      reasoningEffort:
        value.reasoningEffort &&
        next?.supportedReasoningEfforts?.includes(value.reasoningEffort)
          ? value.reasoningEffort
          : null,
      serviceTier:
        next && (value.serviceTier === "default" || next.supportsFast)
          ? value.serviceTier
          : null,
    });
  }

  return (
    <fieldset className="chat-settings-fields" disabled={disabled}>
      <label className="chat-model-field">
        {t("模型")}
        <span className="chat-model-picker">
          <select
            aria-label={t("模型")}
            data-dialog-autofocus={initialTarget === "model" || undefined}
            value={value.model ?? ""}
            onChange={(e) => selectModel(e.target.value || null)}
          >
            <option value="">{t("设备默认").toUpperCase()}</option>
            {value.model && !models.some((m) => m.id === value.model) && (
              <option value={value.model}>{value.model.toUpperCase()}</option>
            )}
            {models.map((model) => (
              <option key={model.id} value={model.id}>
                {(model.displayName || model.id).toUpperCase()}
              </option>
            ))}
          </select>
          <ChevronDown size={14} aria-hidden="true" />
        </span>
      </label>
      {loading && <span role="status">{t("正在读取设备模型…")}</span>}
      {error && (
        <div className="chat-model-error">
          <span>{t(error)}</span>
          <button
            type="button"
            aria-label={t("重新读取模型")}
            onClick={() => setAttempt((v) => v + 1)}
          >
            <RotateCw size={15} />
          </button>
        </div>
      )}
      <div className="chat-model-options">
        <label>
          {t("思考强度")}
          <span className="chat-model-picker">
            <select
              aria-label={t("思考强度")}
              value={value.reasoningEffort ?? ""}
              disabled={
                !inferenceAvailable ||
                !selected ||
                (!efforts.length && !value.reasoningEffort)
              }
              onChange={(e) =>
                onChange({ ...value, reasoningEffort: e.target.value || null })
              }
            >
              <option value="">{t("设备默认")}</option>
              {value.reasoningEffort &&
                !efforts.includes(value.reasoningEffort) && (
                  <option value={value.reasoningEffort} disabled>
                    {t(reasoningLabel(value.reasoningEffort))}
                  </option>
                )}
              {efforts.map((effort) => (
                <option key={effort} value={effort}>
                  {effort === selected?.defaultReasoningEffort
                    ? t("{effort}（模型默认）", {
                        effort: t(reasoningLabel(effort)),
                      })
                    : t(reasoningLabel(effort))}
                </option>
              ))}
            </select>
            <ChevronDown size={14} aria-hidden="true" />
          </span>
        </label>
        <label>
          {t("响应速度")}
          <span
            className="chat-model-picker"
            ref={speedPicker}
            tabIndex={initialTarget === "speed" ? -1 : undefined}
            data-dialog-autofocus={initialTarget === "speed" || undefined}
          >
            <select
              aria-label={t("响应速度")}
              value={value.serviceTier ?? ""}
              disabled={!canSetTier}
              onChange={(e) =>
                onChange({
                  ...value,
                  serviceTier: (e.target.value || null) as ServiceTier | null,
                })
              }
            >
              <option value="">{t("设备默认")}</option>
              {(canSetTier || value.serviceTier === "default") && (
                <option value="default">{t("标准")}</option>
              )}
              {(supportsFast || value.serviceTier === "fast") && (
                <option value="fast" disabled={!supportsFast}>
                  Fast
                </option>
              )}
            </select>
            <ChevronDown size={14} aria-hidden="true" />
          </span>
        </label>
      </div>
      {catalog && !inferenceAvailable && (
        <small>{t("更新设备 Agent 后可选择思考强度和 Fast。")}</small>
      )}
      {inferenceAvailable && !selected && (
        <small>
          {t("请选择设备列出的具体模型以查看思考强度和 Fast 选项。")}
        </small>
      )}
      {inferenceAvailable && selected && !efforts.length && (
        <small>{t("此模型未提供可选的思考强度。")}</small>
      )}
      {inferenceAvailable && selected && !supportsFast && (
        <small>{t("此模型未提供 Fast。")}</small>
      )}
      <label>
        {t("执行权限")}
        <select
          aria-label={t("执行权限")}
          data-dialog-autofocus={initialTarget === "permissions" || undefined}
          value={value.permissionMode}
          onChange={(e) =>
            onChange({
              ...value,
              permissionMode: e.target.value as PermissionMode,
            })
          }
        >
          {Object.entries(permissionLabels).map(([key, label]) => (
            <option value={key} key={key}>
              {t(label)}
            </option>
          ))}
        </select>
      </label>
      <small>{t(descriptions[value.permissionMode])}</small>
    </fieldset>
  );
}
