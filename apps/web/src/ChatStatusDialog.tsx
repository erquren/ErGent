import { X } from "lucide-react";
import { ModalDialog } from "./ModalDialog";
import { permissionLabels, providerNames, reasoningLabel, type ChatSummary } from "./chats";
import { useCliData, type CliCommand } from "./chat-cli";
import { t } from "./i18n";
import "./chat-status.css";

interface LimitWindow {
  usedPercent: number;
  windowDurationMins: number | null;
  resetsAt: number | null;
}
interface CliInfo {
  usage?: {
    limitName: string | null;
    primary: LimitWindow | null;
    secondary: LimitWindow | null;
  }[];
  mcp?: {
    name: string;
    runtimeStatus: string | null;
    authStatus: string | null;
    toolCount: number;
  }[];
  skills?: CliCommand[];
}

const titles = {
  status: "会话状态",
  mcp: "MCP",
  usage: "用量",
  skills: "技能",
};

export function ChatStatusDialog({
  info,
  chat,
  canRead,
  model,
  effort,
  tier,
  onSkill,
  onClose,
}: {
  info: keyof typeof titles;
  chat: ChatSummary;
  canRead: boolean;
  model?: string | null;
  effort?: string | null;
  tier?: string | null;
  onSkill: (name: string) => void;
  onClose: () => void;
}) {
  const query = info === "status" ? "usage" : info;
  const result = useCliData<CliInfo>(
    canRead ? `/chats/${chat.id}/cli/${query}` : undefined,
  );
  const data = result?.data;
  const limits = data?.usage?.flatMap((bucket) =>
    [bucket.primary, bucket.secondary].flatMap((window) =>
      window ? [{ name: bucket.limitName, ...window }] : [],
    ),
  );
  return (
    <ModalDialog
      className="modal chat-status-dialog"
      labelledBy="chat-status-title"
      onClose={onClose}
    >
      <header className="modal-heading">
        <h2 id="chat-status-title">
          {providerNames[chat.provider ?? "codex"]} · {t(titles[info])}
        </h2>
        <button
          type="button"
          data-dialog-autofocus
          aria-label={t("关闭弹窗")}
          onClick={onClose}
        >
          <X size={18} />
        </button>
      </header>
      {info === "usage" && (chat.provider ?? "codex") === "codex" && (
        <p><a href="https://chatgpt.com/codex/settings/usage" target="_blank" rel="noreferrer">{t("打开 Codex 用量和计费设置")}</a></p>
      )}
      <dl>
        {info === "status" && (
          <>
            {chat.cliThreadId !== undefined && (
              <div>
                <dt>{t("会话 ID")}</dt>
                <dd>
                  <code>{chat.cliThreadId ?? t("尚未创建")}</code>
                </dd>
              </div>
            )}
            {chat.contextTokens != null && (
              <div>
                <dt>{t("上下文用量")}</dt>
                <dd>
                  {chat.contextTokens.toLocaleString()}
                  {chat.contextWindow
                    ? " / " + chat.contextWindow.toLocaleString()
                    : ""}{" "}
                  tokens
                </dd>
              </div>
            )}
            <div>
              <dt>{t("工作目录")}</dt>
              <dd>
                <code>{chat.cwd}</code>
              </dd>
            </div>
            <div>
              <dt>{t("模型")}</dt>
              <dd>{model || t("设备默认")}</dd>
            </div>
            <div>
              <dt>{t("执行权限")}</dt>
              <dd>{t(permissionLabels[chat.permissionMode ?? "default"])}</dd>
            </div>
            {effort && (
              <div>
                <dt>{t("思考强度")}</dt>
                <dd>{t(reasoningLabel(effort))}</dd>
              </div>
            )}
            {tier && (
              <div>
                <dt>{t("响应速度")}</dt>
                <dd>
                  {tier === "fast" || tier === "priority" ? "Fast" : t("标准")}
                </dd>
              </div>
            )}
          </>
        )}
        {limits?.map((limit, i) => (
          <div key={i}>
            <dt>
              {[
                limit.name ?? t("用量"),
                limit.windowDurationMins &&
                  t("{count} 分钟", { count: limit.windowDurationMins }),
              ]
                .filter(Boolean)
                .join(" · ")}
            </dt>
            <dd>
              {t("已用 {percent}%", { percent: limit.usedPercent })}
              {limit.resetsAt != null && (
                <small>
                  {t("重置时间")} ·{" "}
                  {new Date(limit.resetsAt * 1000).toLocaleString(
                    document.documentElement.lang,
                  )}
                </small>
              )}
            </dd>
          </div>
        ))}
        {data?.mcp?.map((server, i) => (
          <div key={i}>
            <dt>{server.name}</dt>
            <dd>
              {[
                server.runtimeStatus,
                server.authStatus,
                t("{count} 个工具", { count: server.toolCount }),
              ]
                .filter(Boolean)
                .join(" · ")}
            </dd>
          </div>
        ))}
      </dl>
      {data?.skills?.map((skill, i) => (
        <button
          type="button"
          className="chat-cli-skill"
          key={i}
          onClick={() => onSkill(skill.name)}
        >
          <strong>{skill.name}</strong>
          <small>{skill.description}</small>
        </button>
      ))}
      {canRead && !result && <p role="status">{t("正在加载")}</p>}
      {result?.error && (
        <p className="error" role="alert">
          {t(result.error)}
        </p>
      )}
      {limits?.length === 0 && <p>{t("CLI 未报告用量")}</p>}
      {data?.mcp?.length === 0 && <p>{t("此目录没有 MCP 服务器")}</p>}
      {data?.skills?.length === 0 && <p>{t("此目录没有可用技能")}</p>}
    </ModalDialog>
  );
}
