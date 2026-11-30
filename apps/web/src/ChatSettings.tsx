import { useEffect, useState } from "react";
import { RotateCw } from "lucide-react";
import { api } from "./api";
import { t } from "./i18n";
import { ChatPermissionFields } from "./ChatPermissionFields";
import { ChatSettingChoices, type SettingChoice } from "./ChatSettingChoices";
import {
  usesAppServer,
  reasoningLabel,
  type ChatModel,
  type ChatProvider,
  type ChatSettings,
  type ServiceTier,
} from "./chats";
import "./chat-setting-choices.css";

export interface ModelCatalog {
  models: ChatModel[];
  inferenceControls?: boolean;
  defaults?: {
    model?: string | null;
    reasoningEffort?: string | null;
    serviceTier?: string | null;
    sandbox?: string | null;
    approvalPolicy?: string | null;
  };
}

export function effectiveChatModel(
  settings: ChatSettings,
  models?: ChatModel[],
  defaults?: ModelCatalog["defaults"] | null,
) {
  const id = settings.model ?? defaults?.model;
  const model = models?.find((m) => (id ? m.id === id : m.isDefault));
  const sameModel = !settings.model || settings.model === defaults?.model;
  const configuredEffort =
    settings.reasoningEffort ?? (sameModel ? defaults?.reasoningEffort : null);
  return {
    name: model?.displayName || id || model?.id,
    model,
    configuredEffort,
    effort: configuredEffort || model?.defaultReasoningEffort,
    tier:
      settings.serviceTier ??
      (sameModel || model?.supportsFast ? defaults?.serviceTier : null),
  };
}

export function useChatModelCatalog(
  machineId: string,
  provider: ChatProvider,
  cwd: string,
  enabled = true,
) {
  const [attempt, setAttempt] = useState(0);
  const [result, setResult] = useState<{
    url: string;
    attempt: number;
    catalog: ModelCatalog | null;
    error: string;
  } | null>(null);
  const url =
    enabled && usesAppServer(provider) && machineId && cwd.trim()
      ? `/machines/${machineId}/chat-models?cwd=${encodeURIComponent(cwd)}${provider === "codex" ? "" : "&provider=ercode"}`
      : "";
  useEffect(() => {
    if (!url) return;
    let cancelled = false;
    const timer = window.setTimeout(() => {
      api<ModelCatalog>(url)
        .then((catalog) => {
          if (!cancelled) setResult({ url, attempt, catalog, error: "" });
        })
        .catch((error: Error) => {
          if (!cancelled)
            setResult({ url, attempt, catalog: null, error: error.message });
        });
    }, 250);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [url, attempt]);
  const current =
    result?.url === url && result.attempt === attempt ? result : null;
  return {
    catalog: current?.catalog ?? null,
    error: current?.error ?? "",
    loading: !!url && !current,
    reload: () => setAttempt((n) => n + 1),
  };
}

export type ChatSettingsTarget = "model" | "speed" | "permissions";
type CatalogState = ReturnType<typeof useChatModelCatalog>;

interface SettingsProps {
  machineId: string;
  provider: ChatProvider;
  permissionControls: boolean;
  cwd: string;
  value: ChatSettings;
  disabled?: boolean;
  initialTarget?: ChatSettingsTarget;
  catalogState?: CatalogState;
  onChange: (value: ChatSettings) => void;
}

export function ChatSettingsFields(props: SettingsProps) {
  const permissions =
    props.initialTarget === "permissions" || !usesAppServer(props.provider);
  return (
    <fieldset
      className="chat-settings-fields chat-compact-settings"
      disabled={props.disabled}
    >
      {permissions ? (
        <ChatPermissionFields
          key={`${props.machineId}/${props.provider}/${props.cwd}`}
          {...props}
          autoFocus
        />
      ) : (
        <ChatModelFields {...props} />
      )}
    </fieldset>
  );
}

function ChatModelFields({
  provider,
  machineId,
  cwd,
  value,
  disabled,
  initialTarget,
  catalogState,
  onChange,
}: SettingsProps) {
  const localState = useChatModelCatalog(
    machineId,
    provider,
    cwd,
    !catalogState && !disabled,
  );
  const { catalog, error, loading, reload } = catalogState ?? localState;
  const models = catalog?.models ?? [];
  const findModel = (id: string | null) => {
    const effective = id ?? catalog?.defaults?.model;
    return models.find((model) =>
      effective ? model.id === effective : model.isDefault,
    );
  };
  const selected = findModel(value.model);
  const inferenceAvailable = !!catalog?.inferenceControls;
  const efforts = selected?.supportedReasoningEfforts ?? [];
  const canSetTier = inferenceAvailable && !!selected;
  const supportsFast = canSetTier && selected.supportsFast === true;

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

  const deviceDefault: SettingChoice = { id: "", label: t("设备默认") };
  const modelChoices: SettingChoice[] = [
    deviceDefault,
    ...models.map((m) => ({
      id: m.id,
      label: m.displayName || m.id,
    })),
  ];
  if (value.model && !models.some((model) => model.id === value.model)) {
    modelChoices.push({ id: value.model, label: value.model, disabled: true });
  }

  const effortChoices: SettingChoice[] = [
    deviceDefault,
    ...efforts.map((id) => ({
      id,
      label: t(reasoningLabel(id)),
      description:
        id === selected?.defaultReasoningEffort
          ? t("{effort}（模型默认）", { effort: t(reasoningLabel(id)) })
          : undefined,
    })),
  ];
  if (value.reasoningEffort && !efforts.includes(value.reasoningEffort)) {
    effortChoices.push({
      id: value.reasoningEffort,
      label: t(reasoningLabel(value.reasoningEffort)),
      disabled: true,
    });
  }
  const tierChoices: SettingChoice[] = [
    deviceDefault,
    { id: "default", label: t("标准") },
  ];
  if (supportsFast || value.serviceTier === "fast") {
    tierChoices.push({ id: "fast", label: "Fast", disabled: !supportsFast });
  }

  return (
    <>
      {initialTarget !== "speed" && (
        <ChatSettingChoices
          label="模型"
          choices={modelChoices}
          current={value.model ?? ""}
          onSelect={(id) => selectModel(id || null)}
          autoFocus
        />
      )}
      {loading && <small role="status">{t("正在读取设备模型…")}</small>}
      {error && (
        <div className="chat-model-error">
          <span>{t(error)}</span>
          <button type="button" aria-label={t("重新读取模型")} onClick={reload}>
            <RotateCw size={15} />
          </button>
        </div>
      )}
      {catalog && !inferenceAvailable && (
        <small>{t("更新设备 Agent 后可选择思考强度和 Fast。")}</small>
      )}
      {inferenceAvailable && !selected && (
        <small>
          {t("请选择设备列出的具体模型以查看思考强度和 Fast 选项。")}
        </small>
      )}
      {inferenceAvailable && selected && initialTarget !== "speed" && (
        <ChatSettingChoices
          label="思考强度"
          compact
          choices={effortChoices}
          current={value.reasoningEffort ?? ""}
          onSelect={(id) => onChange({ ...value, reasoningEffort: id || null })}
          disabled={effortChoices.length === 1}
        />
      )}
      {(initialTarget === "speed" || (inferenceAvailable && selected)) && (
        <ChatSettingChoices
          label="响应速度"
          compact
          disabled={!canSetTier}
          choices={tierChoices}
          current={value.serviceTier ?? ""}
          onSelect={(id) =>
            onChange({
              ...value,
              serviceTier: (id || null) as ServiceTier | null,
            })
          }
          autoFocus={initialTarget === "speed"}
        />
      )}
      {canSetTier && !supportsFast && <small>{t("此模型未提供 Fast。")}</small>}
    </>
  );
}
