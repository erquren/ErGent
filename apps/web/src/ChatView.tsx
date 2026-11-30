import { memo, useEffect, useRef, useState } from "react";
import {
  ArrowUp,
  Layers3,
  ChevronDown,
  Check,
  CircleAlert,
  Folder,
  FileText,
  Paperclip,
  Settings2,
  Loader,
  MessagesSquare,
  ShieldCheck,
  Square,
  Terminal,
  X,
} from "lucide-react";
import { api } from "./api";
import { randomId } from "./browser";
import { t } from "./i18n";
import {
  permissionLabels,
  reasoningLabel,
  type ChatEvent,
  type ChatSummary,
  type ChatSettings,
} from "./chats";
import { ChatSettingsFields, type ChatSettingsTarget } from "./ChatSettings";
import { ChatSlashMenu } from "./ChatSlashMenu";
import { ChatStatusDialog } from "./ChatStatusDialog";
import {
  useChatSlashCommands,
  type ChatSlashCommand,
} from "./useChatSlashCommands";
import { ChatQuestions } from "./ChatQuestions";
import { ModalDialog } from "./ModalDialog";
import {
  imageLimit,
  attachmentLimit,
  totalAttachmentBytes,
  isChatImage,
  prepareFile,
  type DraftFile,
  prepareImage,
  totalImageBytes,
  type DraftImage,
} from "./chat-images";
import "./chat.css";

const statusLabels: Record<ChatSummary["status"], string> = {
  creating: "正在连接 Codex",
  idle: "就绪",
  running: "执行中",
  approval: "等待审批",
  question: "等待回答",
  failed: "执行失败",
  interrupted: "已中断",
};
const eventLabels: Partial<Record<ChatEvent["kind"], string>> = {
  steer_failed: "追加未送达",
  question: "Codex 提问",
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

// Keep an unfinished fence open while a streamed reply is arriving.
const AssistantText = memo(function AssistantText({ text }: { text: string }) {
  const blocks: { code: boolean; value: string; language: string }[] = [];
  let fence = "";
  let language = "";
  let lines: string[] = [];
  const flush = () => {
    if (lines.length)
      blocks.push({ code: !!fence, value: lines.join("\n"), language });
    lines = [];
  };
  for (const line of text.split(/\r?\n/)) {
    const marker = /^ {0,3}(`{3,}|~{3,})(.*)$/.exec(line);
    if (!fence && marker) {
      flush();
      fence = marker[1];
      language = marker[2].trim().split(/\s+/, 1)[0];
    } else if (
      marker &&
      marker[1][0] === fence[0] &&
      marker[1].length >= fence.length &&
      !marker[2].trim()
    ) {
      flush();
      fence = "";
      language = "";
    } else lines.push(line);
  }
  flush();
  return blocks.map((block, i) =>
    block.code ? (
      <figure className="chat-code" key={i}>
        {block.language && <figcaption>{block.language}</figcaption>}
        <pre tabIndex={0}>
          <code>{block.value}</code>
        </pre>
      </figure>
    ) : (
      <p key={i}>{block.value}</p>
    ),
  );
});

export function ChatView({
  initial,
  online,
  onUpdate,
  onSnapshot,
  onNewChat,
  onResumeChat,
}: {
  initial: ChatSummary;
  online: boolean;
  onUpdate: (chat: ChatSummary) => void;
  onSnapshot: (chat: ChatSummary) => void;
  onNewChat?: (cwd: string) => void;
  onResumeChat?: () => void;
}) {
  const [chat, setChat] = useState(initial);
  const [events, setEvents] = useState<ChatEvent[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [syncError, setSyncError] = useState("");
  const [error, setError] = useState("");
  const [text, setText] = useState("");
  const [images, setImages] = useState<DraftImage[]>([]);
  const [files, setFiles] = useState<DraftFile[]>([]);
  const [draggingFiles, setDraggingFiles] = useState(false);
  const [options, setOptions] = useState<ChatSettings | null>(null);
  const [settingsTarget, setSettingsTarget] = useState<ChatSettingsTarget>();
  const [showStatus, setShowStatus] = useState(false);
  const [busy, setBusy] = useState(false);
  const [preparing, setPreparing] = useState(false);
  const lock = useRef(false);
  const imageLock = useRef(false);
  const draftId = useRef("");
  const fileInput = useRef<HTMLInputElement>(null);
  const log = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  const refresh = useRef(() => {});
  const path = `/chats/${chat.id}`;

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
      try {
        const data = await api<ChatPageData>(`${path}?after=${cursor}`);
        if (disposed) return;
        setChat(data.chat);
        onSnapshot(data.chat);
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
  const modelDetails = [
    chat.reasoningEffort && t(reasoningLabel(chat.reasoningEffort)),
    chat.serviceTier && (chat.serviceTier === "fast" ? "Fast" : t("标准")),
    t(permissionLabels[chat.permissionMode ?? "default"]),
  ]
    .filter(Boolean)
    .join(" · ");
  const canSteer =
    chat.status === "running" && !!chat.activeTurnId && chat.advanced === true;
  const canSend =
    online &&
    loaded &&
    !syncError &&
    (chat.canSend || canSteer) &&
    canEdit &&
    (!!text.trim() || images.length > 0 || files.length > 0);
  function openSettings(target?: ChatSettingsTarget) {
    setError("");
    setSettingsTarget(target);
    setOptions({
      model: chat.model ?? null,
      permissionMode: chat.permissionMode ?? "default",
      reasoningEffort: chat.reasoningEffort ?? null,
      serviceTier: chat.serviceTier ?? null,
    });
  }
  function runCommand(command: ChatSlashCommand) {
    switch (command) {
      case "/model":
        return openSettings("model");
      case "/permissions":
        return openSettings("permissions");
      case "/fast":
        return openSettings("speed");
      case "/status":
        return setShowStatus(true);
      case "/new":
        return onNewChat?.(chat.cwd);
      case "/resume":
        return onResumeChat?.();
    }
  }
  const slash = useChatSlashCommands(
    text,
    (next) => {
      draftId.current = "";
      setText(next);
    },
    runCommand,
    !!onNewChat,
    !!onResumeChat,
  );
  async function attach(incoming: File[]) {
    if (!incoming.length || lock.current || imageLock.current) return;
    setError("");
    const photos = incoming.filter(isChatImage);
    const documents = incoming.filter((file) => !isChatImage(file));
    if (documents.length && !chat.advanced) {
      setError("请更新设备上的 Agent 以发送文件");
      return;
    }
    if (incoming.length + files.length + images.length > attachmentLimit) {
      setError("每条消息最多添加 8 个附件");
      return;
    }
    if (photos.length + images.length > imageLimit) {
      setError("每条消息最多添加 4 张图片");
      return;
    }
    imageLock.current = true;
    setPreparing(true);
    try {
      const documentBytes =
        files.reduce((sum, f) => sum + f.bytes, 0) +
        documents.reduce((sum, f) => sum + f.size, 0);
      const imageBytes = images.reduce((sum, i) => sum + i.bytes, 0);
      if (
        documentBytes + imageBytes > totalAttachmentBytes ||
        (photos.length && documentBytes + imageBytes === totalAttachmentBytes)
      )
        throw new Error("附件总大小超过 20 MiB");
      let remaining = Math.min(
        totalImageBytes - imageBytes,
        totalAttachmentBytes - documentBytes - imageBytes,
      );
      const next: DraftImage[] = [];
      for (let index = 0; index < photos.length; index++) {
        const image = await prepareImage(
          photos[index],
          Math.floor(remaining / (photos.length - index)),
        );
        remaining -= image.bytes;
        next.push(image);
      }
      const newFiles = await Promise.all(documents.map(prepareFile));
      draftId.current = "";
      setImages((previous) => [...previous, ...next]);
      setFiles((previous) => [...previous, ...newFiles]);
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
  async function send() {
    if (slash.submit()) return;
    if (!canSend || lock.current || imageLock.current) return;
    if (new TextEncoder().encode(text).byteLength > 16 * 1024) {
      setError("消息过长，请缩短后再发送");
      return;
    }
    draftId.current ||= randomId();
    const accepted = await mutate(canSteer ? "steer" : "turn", {
      requestId: draftId.current,
      text,
      images: images.map((i) => i.url),
      ...(files.length
        ? { files: files.map(({ name, mime, data }) => ({ name, mime, data })) }
        : {}),
      ...(canSteer ? { expectedTurnId: chat.activeTurnId } : {}),
    });
    if (accepted) {
      draftId.current = "";
      follow.current = true;
      setImages([]);
      setFiles([]);
      setText("");
    }
  }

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
          {t(online ? statusLabels[chat.status] : "离线")}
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
          <p role="status">{t("正在读取 Codex 历史消息")}</p>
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
              <h2>{t("和 Codex 开始对话")}</h2>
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
                      Codex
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
                  <strong>{t(eventLabels[e.kind]!)}</strong>
                )}
                {e.text}
              </span>
            </div>
          );
        })}
      </div>
      {chat.question && (
        <ChatQuestions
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
        className={`chat-composer${draggingFiles ? " chat-file-target" : ""}`}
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
          void send();
        }}
      >
        {slash.open && (
          <ChatSlashMenu
            id={slash.id}
            entries={slash.entries}
            activeIndex={slash.activeIndex}
            onChoose={slash.choose}
            onDismiss={slash.dismiss}
            emptyMessage={slash.emptyMessage}
          />
        )}
        {!!files.length && (
          <div className="chat-draft-files">
            {files.map((file, i) => (
              <div key={i}>
                <FileText size={15} />
                <span>{file.name}</span>
                <button
                  type="button"
                  disabled={!canEdit}
                  aria-label={t("移除文件 {name}", { name: file.name })}
                  onClick={() => {
                    draftId.current = "";
                    setFiles((prev) => prev.filter((_, idx) => idx !== i));
                  }}
                >
                  <X size={15} />
                </button>
              </div>
            ))}
          </div>
        )}
        {!!images.length && (
          <div className="chat-attachments">
            {images.map((image, i) => (
              <div key={i}>
                <img alt={image.name} src={image.url} />
                <button
                  type="button"
                  aria-label={t("移除图片 {name}", { name: image.name })}
                  disabled={!canEdit}
                  onClick={() => {
                    draftId.current = "";
                    setImages((prev) => prev.filter((_, idx) => idx !== i));
                  }}
                >
                  <X size={14} />
                </button>
              </div>
            ))}
          </div>
        )}
        <textarea
          aria-label={t("消息")}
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
              : "给 Codex 发消息，或输入 / 查看命令",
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
            if (
              e.key === "Enter" &&
              (e.metaKey || e.ctrlKey) &&
              !e.nativeEvent.isComposing
            ) {
              e.preventDefault();
              void send();
            }
          }}
        />
        <div className="chat-compose-tools">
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
          <button
            type="button"
            className="chat-add-image"
            onClick={() => fileInput.current?.click()}
            aria-label={t(preparing ? "正在处理文件" : "添加文件")}
            title={t("添加文件")}
            disabled={
              !canEdit || images.length + files.length >= attachmentLimit
            }
          >
            {preparing ? <Loader size={19} /> : <Paperclip size={19} />}
            <span>{t(preparing ? "正在处理文件" : "添加文件")}</span>
          </button>
          <button
            type="button"
            className="chat-settings-trigger"
            aria-label={t("会话设置")}
            title={t("会话设置")}
            onClick={() => openSettings()}
          >
            <Settings2 size={16} aria-hidden="true" />
            <span className="chat-settings-copy">
              <span className="chat-model-name">
                {(chat.model ?? t("默认模型")).toUpperCase()}
              </span>
              <span className="chat-policy-label" title={modelDetails}>
                {modelDetails}
              </span>
            </span>
            <ChevronDown size={12} aria-hidden="true" />
          </button>
          <div className="chat-send-actions">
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
          </div>
        </div>
      </form>
      {showStatus && (
        <ChatStatusDialog
          chat={chat}
          online={online}
          statusLabel={statusLabels[chat.status]}
          onClose={() => setShowStatus(false)}
        />
      )}
      {options && (
        <ModalDialog
          className="modal chat-settings-modal"
          labelledBy="settings-title"
          busy={busy}
          onClose={() => {
            setOptions(null);
            setError("");
          }}
        >
          <header className="modal-heading">
            <h2 id="settings-title">{t("会话设置")}</h2>
            <button
              aria-label={t("关闭弹窗")}
              disabled={busy}
              onClick={() => {
                setOptions(null);
                setError("");
              }}
            >
              <X size={18} />
            </button>
          </header>
          <form
            onSubmit={async (e) => {
              e.preventDefault();
              if (lock.current) return;
              lock.current = true;
              setBusy(true);
              setError("");
              try {
                const updated = await api<ChatSummary>(path, "PATCH", {
                  model: options.model,
                  permissionMode: options.permissionMode,
                  ...(options.reasoningEffort !== (chat.reasoningEffort ?? null)
                    ? { reasoningEffort: options.reasoningEffort }
                    : {}),
                  ...(options.serviceTier !== (chat.serviceTier ?? null)
                    ? { serviceTier: options.serviceTier }
                    : {}),
                });
                setChat(updated);
                onUpdate(updated);
                setOptions(null);
                refresh.current();
              } catch (err) {
                setError((err as Error).message);
              } finally {
                lock.current = false;
                setBusy(false);
              }
            }}
          >
            <ChatSettingsFields
              machineId={chat.machineId}
              cwd={chat.cwd}
              value={options}
              initialTarget={settingsTarget}
              onChange={setOptions}
              disabled={
                busy ||
                !online ||
                !chat.advanced ||
                active ||
                chat.status === "creating"
              }
            />
            {(!online || !chat.advanced || active) && (
              <small>
                {t(
                  !online
                    ? "设备离线"
                    : !chat.advanced
                      ? "更新设备 Agent 后可更改会话设置"
                      : "本轮任务结束后可更改会话设置",
                )}
              </small>
            )}
            {error && (
              <div className="error" role="alert">
                {t(error)}
              </div>
            )}
            <button
              className="primary full"
              disabled={
                busy ||
                !online ||
                !chat.advanced ||
                active ||
                chat.status === "creating"
              }
            >
              {t("保存设置")}
            </button>
          </form>
        </ModalDialog>
      )}
    </section>
  );
}
