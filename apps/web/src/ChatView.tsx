import { useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  ArrowUp,
  Layers3,
  Check,
  CircleAlert,
  Folder,
  FileText,
  Loader,
  MessagesSquare,
  ShieldCheck,
  Square,
  Terminal,
} from "lucide-react";
import { api } from "./api";
import type { ReactNode } from "react";
import type { SessionInfo } from "../../../packages/protocol-ts";
import { randomId } from "./browser";
import { t } from "./i18n";
import {
  providerNames,
  reasoningLabel,
  usesAppServer,
  type ChatEvent,
  type ChatSummary,
  type ChatSettings,
} from "./chats";
import {
  effectiveChatModel,
  useChatModelCatalog,
  type ChatSettingsTarget,
} from "./ChatSettings";
import {
  ChatComposerToolbar,
  ChatComposerSettingsDialog,
} from "./ChatComposerToolbar";
import { ChatSlashMenu } from "./ChatSlashMenu";
import { ChatActionDialog, type DialogAction } from "./ChatActionDialog";
import { ModalDialog } from "./ModalDialog";
import { ChatStatusDialog } from "./ChatStatusDialog";
import { useChatSlashCommands, type SlashEntry } from "./useChatSlashCommands";
import { ChatQuestions } from "./ChatQuestions";
import { AssistantText } from "./AssistantText";
import { ChatDraftAttachments } from "./ChatDraftAttachments";
import {
  attachmentLimit,
  prepareAttachments,
  type DraftFile,
  type DraftImage,
} from "./chat-images";

const statusLabels: Record<ChatSummary["status"], string> = {
  creating: "正在连接 {tool}",
  idle: "就绪",
  running: "执行中",
  approval: "等待审批",
  question: "等待回答",
  failed: "执行失败",
  interrupted: "已中断",
};
const eventLabels: Partial<Record<ChatEvent["kind"], string>> = {
  steer_failed: "追加未送达",
  question: "{tool} 提问",
  question_resolved: "已回答",
  approval: "请求审批",
  approval_resolved: "审批已处理",
  completed: "本轮已完成",
  interrupted: "已中断",
  failed: "执行失败",
};
interface ChatPageData {
  chat: ChatSummary;
  events: ChatEvent[];
  hasMore: boolean;
}

function appendEvents(previous: ChatEvent[], events: ChatEvent[]) {
  const merged = previous.slice();
  for (const event of events) {
    const last = merged.at(-1);
    if (last?.kind === "assistant_delta" && event.kind === "assistant_delta")
      merged[merged.length - 1] = { ...last, text: last.text + event.text };
    else if (last?.kind === "user" && event.kind === "user_delta")
      merged[merged.length - 1] = { ...last, text: last.text + event.text };
    else if (event.kind === "assistant_message")
      merged.push({ ...event, kind: "assistant_delta" });
    else if (event.kind !== "ready") merged.push(event);
  }
  return merged;
}

export interface InitialChatDraft {
  text: string;
  images: DraftImage[];
  files: DraftFile[];
  requestId: string;
  autoSend?: boolean;
}

export default function ChatView({
  initial,
  online,
  onUpdate,
  onSnapshot,
  onNewChat,
  onResumeChat,
  onOpenChat,
  inSideChat = false,
  renderTerminal,
  initialDraft,
  onDraftChange,
  onDraftSent,
}: {
  initial: ChatSummary;
  online: boolean;
  onUpdate: (chat: ChatSummary) => void;
  onSnapshot: (chat: ChatSummary) => void;
  onNewChat?: (
    provider: "codex" | "ercode",
    cwd: string,
    settings: ChatSettings,
    createKey: string,
  ) => void;
  onResumeChat?: (provider: "codex" | "ercode") => void;
  onOpenChat?: (child: ChatSummary) => void;
  inSideChat?: boolean;
  renderTerminal?: (session: SessionInfo) => ReactNode;
  initialDraft?: InitialChatDraft;
  onDraftChange?: (draft: InitialChatDraft) => void;
  onDraftSent?: (requestId: string) => void;
}) {
  const [chat, setChat] = useState(initial);
  const [events, setEvents] = useState<ChatEvent[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [syncError, setSyncError] = useState("");
  const [error, setError] = useState("");
  const [text, setText] = useState(initialDraft?.text ?? "");
  const [images, setImages] = useState<DraftImage[]>(
    initialDraft?.images ?? [],
  );
  const [files, setFiles] = useState<DraftFile[]>(initialDraft?.files ?? []);
  const [draggingFiles, setDraggingFiles] = useState(false);
  const [settingsTarget, setSettingsTarget] =
    useState<ChatSettingsTarget | null>(null);
  const [info, setInfo] = useState<
    "status" | "mcp" | "usage" | "skills" | null
  >(null);
  const [dialogAction, setDialogAction] = useState<DialogAction | null>(null);
  const [terminal, setTerminal] = useState<SessionInfo | null>(null);
  const [sideChat, setSideChat] = useState<ChatSummary | null>(null);
  const [busy, setBusy] = useState(false);
  const [preparing, setPreparing] = useState(false);
  const lock = useRef(false);
  const imageLock = useRef(false);
  const draftId = useRef(initialDraft?.requestId ?? "");
  const [newChatKey] = useState(randomId);
  const keepingFirstDraft = useRef(!!initialDraft);
  const previousFirstDraft = useRef(initialDraft?.requestId);
  const pendingFirstTurn = useRef(
    initialDraft?.autoSend === false ? null : initialDraft?.requestId,
  );
  const settingsRevision = useRef(0);
  const fileInput = useRef<HTMLInputElement>(null);
  const log = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  const refresh = useRef(() => {});
  const path = `/chats/${chat.id}`;
  const provider = chat.provider ?? "codex";
  const appServer = usesAppServer(provider);
  const catalogState = useChatModelCatalog(
    chat.machineId,
    provider,
    chat.cwd,
    online && appServer && chat.advanced === true,
  );
  const hasSettings =
    appServer || chat.permissionControls === true || !!chat.providerMode;
  const tool = providerNames[provider];
  const statusLabel = t(statusLabels[chat.status], { tool });

  useEffect(() => {
    let disposed = false;
    let cursor = 0;
    let pending = false;
    let again = false;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      if (disposed) return;
      if (pending) {
        again = true;
        return;
      }
      clearTimeout(timer);
      pending = true;
      let delay = 3000;
      const revision = settingsRevision.current;
      try {
        const data = await api<ChatPageData>(`${path}?after=${cursor}`);
        if (disposed) return;
        if (revision === settingsRevision.current) {
          setChat(data.chat);
          onSnapshot(data.chat);
        }
        setSyncError("");
        if (data.events.length) {
          cursor = data.events[data.events.length - 1].id;
          setEvents((prev) => appendEvents(prev, data.events));
        }
        setLoaded(!data.hasMore);
        delay = data.hasMore
          ? 0
          : data.chat.status === "running" || data.chat.status === "creating"
            ? 450
            : 2000;
      } catch (err) {
        if (!disposed) setSyncError((err as Error).message);
      } finally {
        pending = false;
        if (!disposed) {
          timer = setTimeout(poll, again ? 0 : delay);
          again = false;
        }
      }
    };
    refresh.current = poll;
    void poll();
    window.addEventListener("focus", poll);
    return () => {
      disposed = true;
      clearTimeout(timer);
      window.removeEventListener("focus", poll);
    };
  }, [path, onSnapshot]);

  useEffect(() => {
    if (follow.current && log.current)
      log.current.scrollTop = log.current.scrollHeight;
  }, [events, chat.approval?.requestId]);

  const canEdit = !busy && !preparing;
  const active = ["running", "approval", "question"].includes(chat.status);
  const settings: ChatSettings = {
    model: chat.model ?? null,
    permissionMode: chat.permissionMode ?? "default",
    providerMode: chat.providerMode ?? null,
    reasoningEffort: chat.reasoningEffort ?? null,
    serviceTier: chat.serviceTier ?? null,
  };
  const canSteer =
    appServer &&
    !keepingFirstDraft.current &&
    chat.status === "running" &&
    !!chat.activeTurnId &&
    chat.advanced === true;
  const canSend =
    online &&
    loaded &&
    !syncError &&
    (chat.canSend || canSteer) &&
    canEdit &&
    (!!text.trim() || images.length > 0 || files.length > 0);
  function openSettings(target: ChatSettingsTarget) {
    setError("");
    setSettingsTarget(target);
  }
  async function saveSettings(next: ChatSettings) {
    if (lock.current) return false;
    lock.current = true;
    setBusy(true);
    setError("");
    try {
      const changes = Object.fromEntries(
        (Object.keys(next) as (keyof ChatSettings)[])
          .filter((key) => settings[key] !== next[key])
          .map((key) => [key, next[key]]),
      );
      if (!Object.keys(changes).length) return true;
      const updated = await api<ChatSummary>(path, "PATCH", changes);
      settingsRevision.current++;
      setChat(updated);
      onUpdate(updated);
      refresh.current();
      return true;
    } catch (err) {
      setError((err as Error).message);
      return false;
    } finally {
      lock.current = false;
      setBusy(false);
    }
  }
  const {
    name: modelName,
    model,
    effort,
    tier,
  } = effectiveChatModel(
    settings,
    catalogState.catalog?.models,
    catalogState.catalog?.defaults,
  );
  const modelDescription = [modelName, effort && t(reasoningLabel(effort))]
    .filter(Boolean)
    .join(" · ");
  const controls: SlashEntry[] = [];
  function addCommand(
    name: string,
    label: string,
    description: string,
    run: () => void,
    disabledReason?: string,
  ) {
    controls.push({ name, label: t(label), description, run, disabledReason });
  }
  if (appServer) {
    if (chat.cliCommands && online) {
      addCommand("/mcp", "MCP", t("显示 MCP 服务器状态"), () => setInfo("mcp"));
      addCommand(
        "/usage",
        provider === "codex" ? "使用情况和计费" : "用量",
        t(
          provider === "codex"
            ? "查看用量和账单设置"
            : "查看账号用量和速率限制",
        ),
        () => setInfo("usage"),
      );
      addCommand("/skills", "技能", t("浏览当前目录可用的技能"), () =>
        setInfo("skills"),
      );
    }
    if (chat.advanced && online) {
      addCommand(
        "/model",
        "模型",
        modelDescription || t("选择模型和思考强度"),
        () => openSettings("model"),
      );
      if (catalogState.catalog?.inferenceControls && model?.supportsFast)
        addCommand(
          "/fast",
          "快速",
          t(
            tier === "fast" || tier === "priority"
              ? "当前使用 Fast"
              : "当前使用标准速度",
          ),
          () => openSettings("speed"),
        );
      addCommand(
        "/permissions",
        "执行权限",
        t("选择 {tool} 可以执行的操作", { tool }),
        () => openSettings("permissions"),
      );
    }
    if (provider === "codex") {
      const unavailable = !online
        ? t("设备离线")
        : !chat.cliActions
          ? t("更新设备 Agent 后可使用此命令")
          : undefined;
      const whenIdle =
        unavailable ??
        (!chat.canSend || busy || !loaded ? t("会话就绪后可用") : undefined);
      function startAction(action: "review" | "init" | "compact") {
        void mutate("turn", {
          requestId: randomId(),
          text: "/" + action,
          action,
        });
      }
      addCommand(
        "/review",
        "代码审查",
        t("审查当前工作区未提交的更改"),
        () => startAction("review"),
        whenIdle,
      );
      if (!inSideChat)
        addCommand(
          "/side",
          "侧边",
          t("发起侧边聊天"),
          () => setDialogAction("side"),
          whenIdle,
        );
      addCommand("/share", "分享聊天", t("创建此聊天快照的链接"), () =>
        setDialogAction("share"),
      );
      addCommand(
        "/fork",
        "创建聊天分支",
        t("在当前或新工作树中创建分支"),
        () => setDialogAction("fork"),
        whenIdle,
      );
      addCommand(
        "/init",
        "初始化",
        t("创建或更新项目的 AGENTS.md 文件"),
        () => startAction("init"),
        whenIdle,
      );
      const percent =
        chat.contextTokens != null && chat.contextWindow
          ? Math.round((100 * chat.contextTokens) / chat.contextWindow)
          : null;
      addCommand(
        "/compact",
        "压缩",
        percent === null
          ? t("压缩此聊天的上下文")
          : t("压缩此聊天的上下文（已使用 {percent}%）", { percent }),
        () => startAction("compact"),
        whenIdle ??
          (!chat.cliThreadId ? t("发送第一条消息后即可压缩上下文") : undefined),
      );
      addCommand(
        "/feedback",
        "反馈",
        t("发送有关此聊天的反馈"),
        () => setDialogAction("feedback"),
        unavailable,
      );
      addCommand(
        "/archive",
        "归档",
        t("归档当前聊天"),
        () => setDialogAction("archive"),
        active || chat.status === "creating" ? t("会话就绪后可用") : undefined,
      );
      const order = [
        "/mcp",
        "/review",
        "/usage",
        "/fast",
        "/side",
        "/share",
        "/fork",
        "/init",
        "/compact",
        "/feedback",
        "/archive",
        "/skills",
        "/model",
        "/permissions",
      ];
      controls.sort((a, b) => order.indexOf(a.name) - order.indexOf(b.name));
    }
    addCommand("/status", "状态", t("查看会话 ID、模型和用量"), () =>
      setInfo("status"),
    );
    if (onNewChat)
      addCommand(
        "/new",
        "新建会话",
        t("在当前目录新建 {tool} 会话", { tool }),
        () => onNewChat(provider, chat.cwd, settings, newChatKey),
      );
    if (onResumeChat)
      addCommand(
        "/resume",
        "恢复会话",
        t("继续已保存的 {tool} 会话", { tool }),
        () => onResumeChat(provider),
      );
  }
  async function openNative(draft: string) {
    if (!renderTerminal || lock.current) return;
    lock.current = true;
    setBusy(true);
    setError("");
    try {
      setTerminal(
        await api<SessionInfo>(path + "/native-cli", "POST", {
          requestId: randomId(),
          draft,
        }),
      );
    } catch (err) {
      setError((err as Error).message);
    } finally {
      lock.current = false;
      setBusy(false);
    }
  }
  const slash = useChatSlashCommands(
    text,
    (next) => {
      draftId.current = "";
      setText(next);
    },
    chat,
    online,
    controls,
    (message) => void send(message),
    (draft) => void openNative(draft),
  );
  async function attach(incoming: File[]) {
    if (!incoming.length || lock.current || imageLock.current) return;
    setError("");
    imageLock.current = true;
    setPreparing(true);
    try {
      const next = await prepareAttachments(
        incoming,
        images,
        files,
        chat.advanced === true,
      );
      draftId.current = "";
      setImages((previous) => [...previous, ...next.images]);
      setFiles((previous) => [...previous, ...next.files]);
    } catch (err) {
      setError((err as Error).message);
    } finally {
      imageLock.current = false;
      setPreparing(false);
    }
  }

  async function mutate(action: string, body: unknown) {
    if (lock.current) return false;
    lock.current = true;
    setBusy(true);
    setError("");
    try {
      await api(`${path}/${action}`, "POST", body);
      if (action === "turn")
        setChat((current) => ({
          ...current,
          status: "running",
          canSend: false,
        }));
      return true;
    } catch (err) {
      setError((err as Error).message);
      return false;
    } finally {
      lock.current = false;
      setBusy(false);
      refresh.current();
    }
  }
  async function send(message = text) {
    if (!canSend || lock.current || imageLock.current) return;
    if (new TextEncoder().encode(message).byteLength > 16 * 1024) {
      setError("消息过长，请缩短后再发送");
      return;
    }
    if (message !== text) {
      setText(message);
      draftId.current = "";
    }
    draftId.current ||= randomId();
    const requestId = draftId.current;
    const accepted = await mutate(canSteer ? "steer" : "turn", {
      requestId,
      text: message,
      images: images.map((i) => i.url),
      ...(files.length
        ? { files: files.map(({ name, mime, data }) => ({ name, mime, data })) }
        : {}),
      ...(canSteer ? { expectedTurnId: chat.activeTurnId } : {}),
    });
    if (accepted && keepingFirstDraft.current) {
      keepingFirstDraft.current = false;
      onDraftSent?.(requestId);
    }
    if (accepted && draftId.current === requestId) {
      draftId.current = "";
      follow.current = true;
      setImages([]);
      setFiles([]);
      setText("");
    }
  }

  // Preserve edits while the device is opening the chat or a send is retried.
  // An edit replaces the original request, so returning to the page cannot
  // auto-send content the user has changed.
  useLayoutEffect(() => {
    if (!keepingFirstDraft.current || draftId.current) return;
    pendingFirstTurn.current = null;
    draftId.current = randomId();
    onDraftChange?.({
      text,
      images,
      files,
      requestId: draftId.current,
      autoSend: false,
    });
  }, [text, images, files, onDraftChange]);

  // A prior mount can finish sending while this chat is being reopened.
  // Clear only the exact draft accepted by the server.
  useEffect(() => {
    const previous = previousFirstDraft.current;
    previousFirstDraft.current = initialDraft?.requestId;
    if (
      previous &&
      !initialDraft &&
      keepingFirstDraft.current &&
      previous === draftId.current
    ) {
      keepingFirstDraft.current = false;
      pendingFirstTurn.current = null;
      draftId.current = "";
      setText("");
      setImages([]);
      setFiles([]);
    }
  }, [initialDraft]);

  // The create request returns before the device finishes opening the chat.
  // Claim the queued turn before issuing the POST, including in Strict Mode.
  useEffect(() => {
    const pendingId = pendingFirstTurn.current;
    if (!pendingId) return;
    const failed =
      loaded && (chat.status === "failed" || chat.status === "interrupted");
    const ready =
      chat.status === "idle" && canSend && !lock.current && !imageLock.current;
    if (failed || ready) {
      pendingFirstTurn.current = null;
      onDraftChange?.({
        text,
        images,
        files,
        requestId: pendingId,
        autoSend: false,
      });
      if (ready) void send();
    }
  });

  return (
    <section className="chat-page" aria-label={t("AI 会话")}>
      <header className="chat-heading">
        <div className="chat-identity">
          <span className="chat-emblem chat-heading-emblem" aria-hidden="true">
            <MessagesSquare size={22} strokeWidth={1.6} />
          </span>
          <div className="chat-title-stack">
            <h1 title={chat.title}>{chat.title}</h1>
            <div className="chat-path">
              <Folder size={12} />
              <span title={chat.cwd}>{chat.cwd}</span>
            </div>
          </div>
        </div>
        <span className="chat-status" role="status">
          <i className={`dot ${online ? "green" : ""}`} />
          {online ? statusLabel : t("离线")}
        </span>
      </header>
      <div
        className="chat-log"
        ref={log}
        onScroll={(e) => {
          const node = e.currentTarget;
          follow.current =
            node.scrollHeight - node.scrollTop - node.clientHeight < 72;
        }}
      >
        {chat.nativeThreadId && chat.status === "creating" && (
          <p role="status">{t("正在读取 {tool} 历史消息", { tool })}</p>
        )}
        {!events.length &&
          loaded &&
          !(chat.nativeThreadId && chat.status === "creating") && (
            <div className="chat-empty">
              <span
                className="chat-emblem chat-start-emblem"
                aria-hidden="true"
              >
                <Layers3 size={36} strokeWidth={1.3} />
              </span>
              <h2>{t("和 {tool} 开始对话", { tool })}</h2>
              <p>{t("描述任务，或添加文件。")}</p>
            </div>
          )}
        {!loaded && !events.length && !syncError && (
          <div className="chat-empty">
            <Loader size={20} />
            {t("正在载入会话")}
          </div>
        )}
        {events.map((e) => {
          if (e.kind === "user" || e.kind === "assistant_delta")
            return (
              <article
                className={`chat-message ${e.kind === "user" ? "from-user" : "from-agent"}`}
                key={e.id}
              >
                <div className="chat-author">
                  {e.kind === "user" ? (
                    t("你")
                  ) : (
                    <>
                      <span
                        className="chat-emblem chat-author-emblem"
                        aria-hidden="true"
                      >
                        <Layers3 size={16} strokeWidth={1.7} />
                      </span>{" "}
                      {tool}
                    </>
                  )}
                </div>
                {e.text &&
                  (e.kind === "assistant_delta" ? (
                    <AssistantText text={e.text} />
                  ) : (
                    <p>{e.text}</p>
                  ))}
                {!!e.images?.length && (
                  <div className="chat-image-grid">
                    {e.images.map((src, i) => (
                      <a href={src} key={src} target="_blank" rel="noreferrer">
                        <img
                          src={src}
                          loading="lazy"
                          alt={t("附图 {number}", { number: i + 1 })}
                        />
                      </a>
                    ))}
                  </div>
                )}
                {!!e.files?.length && (
                  <div className="chat-file-grid">
                    {e.files.map((file) => (
                      <a key={file.url} href={file.url} download={file.name}>
                        <FileText size={16} />
                        <span>{file.name}</span>
                      </a>
                    ))}
                  </div>
                )}
              </article>
            );
          const Icon =
            e.kind === "failed" || e.kind === "steer_failed"
              ? CircleAlert
              : e.kind === "activity"
                ? Terminal
                : e.kind === "approval"
                  ? ShieldCheck
                  : Check;
          return (
            <div className={`chat-step chat-step-${e.kind}`} key={e.id}>
              <Icon size={15} />
              <span>
                {eventLabels[e.kind] && (
                  <strong>{t(eventLabels[e.kind]!, { tool })}</strong>
                )}
                {e.text}
              </span>
            </div>
          );
        })}
      </div>
      {chat.question && (
        <ChatQuestions
          tool={tool}
          key={chat.question.requestId}
          questions={chat.question.questions}
          disabled={!online || busy || !!syncError}
          onAnswer={(answers) =>
            void mutate("answer", {
              requestId: chat.question!.requestId,
              answers,
            })
          }
        />
      )}
      {!!chat.approval && (
        <div className="chat-approval" role="alert">
          <ShieldCheck size={17} />
          <div>
            <strong>{t("等待审批")}</strong>
            <p>{chat.approval.text}</p>
            <div className="chat-approval-actions">
              {[false, true].map((allow) => (
                <button
                  key={String(allow)}
                  className={allow ? "primary" : undefined}
                  disabled={!online || busy || !!syncError}
                  onClick={() =>
                    void mutate("approval", {
                      requestId: chat.approval!.requestId,
                      allow,
                    })
                  }
                >
                  {t(allow ? "允许本次操作" : "拒绝")}
                </button>
              ))}
            </div>
          </div>
        </div>
      )}
      {(error || syncError) && (
        <div role="alert" className="chat-error">
          <CircleAlert size={15} />
          {t(error || syncError)}
        </div>
      )}
      <form
        className={`chat-composer compact-chat-composer${draggingFiles ? " chat-file-target" : ""}`}
        onDragOver={(e) => {
          if (e.dataTransfer.types.includes("Files")) {
            e.preventDefault();
            e.dataTransfer.dropEffect = canEdit ? "copy" : "none";
            setDraggingFiles(canEdit);
          }
        }}
        onDragLeave={(e) => {
          if (
            !(e.relatedTarget instanceof Node) ||
            !e.currentTarget.contains(e.relatedTarget)
          )
            setDraggingFiles(false);
        }}
        onDrop={(e) => {
          if (!e.dataTransfer.types.includes("Files")) return;
          e.preventDefault();
          setDraggingFiles(false);
          void attach(Array.from(e.dataTransfer.files));
        }}
        onSubmit={(e) => {
          e.preventDefault();
          if (!slash.submit()) void send();
        }}
      >
        {slash.open && (
          <ChatSlashMenu
            tool={tool}
            id={slash.id}
            entries={slash.entries}
            activeIndex={slash.activeIndex}
            onChoose={slash.choose}
            onDismiss={slash.dismiss}
            emptyMessage={slash.emptyMessage}
            nativeStatus={slash.nativeStatus}
            onOpenNative={
              chat.cliActions && chat.canSend && online
                ? () => {
                    slash.dismiss();
                    void openNative("/");
                  }
                : undefined
            }
          />
        )}
        <ChatDraftAttachments
          files={files}
          images={images}
          disabled={!canEdit}
          onRemoveFile={(i) => {
            draftId.current = "";
            setFiles((previous) => previous.filter((_, index) => i !== index));
          }}
          onRemoveImage={(i) => {
            draftId.current = "";
            setImages((previous) => previous.filter((_, index) => i !== index));
          }}
        />
        <textarea
          aria-label={t("消息")}
          enterKeyHint="send"
          title={t("Enter 发送，Shift+Enter 换行")}
          aria-haspopup="listbox"
          aria-autocomplete="list"
          aria-controls={slash.open ? slash.id : undefined}
          aria-activedescendant={
            slash.open && slash.entries.length
              ? slash.id + "-" + slash.activeIndex
              : undefined
          }
          placeholder={t(
            canSteer
              ? "补充当前任务，或输入 / 查看命令"
              : "给 {tool} 发消息，或输入 / 查看命令",
            { tool },
          )}
          rows={2}
          maxLength={16 * 1024}
          value={text}
          disabled={busy}
          onChange={(e) => slash.change(e.target.value)}
          onFocus={() => slash.setFocused(true)}
          onBlur={() => slash.setFocused(false)}
          onCompositionStart={() => slash.setComposing(true)}
          onCompositionEnd={() => slash.setComposing(false)}
          onPaste={(e) => {
            const files = Array.from(e.clipboardData.files);
            if (files.length) {
              e.preventDefault();
              void attach(files);
            }
          }}
          onKeyDown={(e) => {
            if (slash.keyDown(e)) return;
            if (e.key === "Enter" && !e.shiftKey && !e.altKey) {
              e.preventDefault();
              if (!e.repeat) void send();
            }
          }}
        />
        <input
          hidden
          ref={fileInput}
          aria-label={t("选择文件")}
          type="file"
          multiple
          onChange={(e) => {
            const files = Array.from(e.target.files ?? []);
            e.target.value = "";
            void attach(files);
          }}
        />
        <ChatComposerToolbar
          provider={provider}
          settings={settings}
          catalog={catalogState.catalog?.models}
          defaults={catalogState.catalog?.defaults}
          attachment={{
            onClick: () => fileInput.current?.click(),
            disabled:
              !canEdit || images.length + files.length >= attachmentLimit,
            preparing,
          }}
          onPermissions={
            hasSettings ? () => openSettings("permissions") : undefined
          }
          onModel={appServer ? () => openSettings("model") : undefined}
          actions={
            <>
              {active && (
                <button
                  type="button"
                  disabled={!online || busy || !!syncError}
                  aria-label={t("停止生成")}
                  title={t("停止生成")}
                  onClick={() => void mutate("interrupt", {})}
                >
                  <Square size={17} />
                </button>
              )}
              {(!active || canSteer || slash.pending) && (
                <button
                  type="submit"
                  className="primary"
                  disabled={
                    slash.pending ? !canEdit || !slash.entries.length : !canSend
                  }
                  aria-label={t(
                    slash.pending
                      ? "执行命令"
                      : canSteer
                        ? "追加到当前任务"
                        : "发送消息",
                  )}
                  title={t(
                    slash.pending
                      ? "执行命令"
                      : canSteer
                        ? "追加到当前任务"
                        : "发送消息",
                  )}
                >
                  <ArrowUp size={20} />
                </button>
              )}
            </>
          }
        />
      </form>
      {terminal && renderTerminal && (
        <ModalDialog
          className="modal native-cli-dialog"
          labelledBy="native-cli-title"
          onClose={() => setTerminal(null)}
        >
          <header className="modal-heading">
            <h2 id="native-cli-title">{tool} CLI</h2>
            <button onClick={() => setTerminal(null)}>{t("返回聊天")}</button>
          </header>
          <p>{t("在原生输入框按 Enter 执行。关闭面板后可在终端列表继续。")}</p>
          {renderTerminal(terminal)}
        </ModalDialog>
      )}
      {dialogAction && (
        <ChatActionDialog
          action={dialogAction}
          chat={chat}
          onClose={() => setDialogAction(null)}
          onArchive={(archived) => {
            setDialogAction(null);
            onUpdate(archived);
          }}
          onChild={(child, side) => {
            setDialogAction(null);
            if (side) {
              onUpdate(child);
              setSideChat(child);
            } else onOpenChat?.(child);
          }}
        />
      )}
      {sideChat && (
        <ModalDialog
          className="modal chat-side-dialog"
          labelledBy="side-chat-title"
          onClose={() => setSideChat(null)}
        >
          <header className="modal-heading">
            <h2 id="side-chat-title">{t("侧边聊天")}</h2>
            <button onClick={() => setSideChat(null)}>{t("返回主聊天")}</button>
          </header>
          <ChatView
            key={sideChat.id}
            initial={sideChat}
            online={online}
            inSideChat
            renderTerminal={renderTerminal}
            onSnapshot={onSnapshot}
            onUpdate={(updated) => {
              onUpdate(updated);
              if (updated.archived) setSideChat(null);
            }}
            onOpenChat={(child) => {
              setSideChat(null);
              onOpenChat?.(child);
            }}
          />
        </ModalDialog>
      )}
      {info && (
        <ChatStatusDialog
          info={info}
          chat={chat}
          canRead={online && chat.cliCommands === true}
          model={modelName}
          effort={effort}
          tier={tier}
          onSkill={(name) => {
            slash.change("$" + name + " ");
            setInfo(null);
          }}
          onClose={() => setInfo(null)}
        />
      )}
      {hasSettings && settingsTarget && (
        <ChatComposerSettingsDialog
          target={settingsTarget}
          permissionControls={chat.permissionControls === true}
          provider={provider}
          machineId={chat.machineId}
          cwd={chat.cwd}
          catalogState={catalogState}
          value={settings}
          busy={busy}
          disabled={
            busy ||
            !online ||
            !chat.advanced ||
            active ||
            chat.status === "creating"
          }
          disabledReason={
            !online
              ? "设备离线"
              : !chat.advanced
                ? "更新设备 Agent 后可更改会话设置"
                : active
                  ? "本轮任务结束后可更改会话设置"
                  : undefined
          }
          error={error}
          onChange={saveSettings}
          onClose={() => {
            setSettingsTarget(null);
            setError("");
          }}
        />
      )}
    </section>
  );
}
