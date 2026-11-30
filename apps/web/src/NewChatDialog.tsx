import { useRef, useState } from "react";
import { ArrowUp, ChevronDown, FolderOpen, X } from "lucide-react";
import type { MachineInfo } from "../../../packages/protocol-ts";
import { randomId } from "./browser";
import {
  ChatComposerSettingsDialog,
  ChatComposerToolbar,
} from "./ChatComposerToolbar";
import { type ChatSettingsTarget, useChatModelCatalog } from "./ChatSettings";
import type { InitialChatDraft } from "./ChatView";
import { ChatDraftAttachments } from "./ChatDraftAttachments";
import {
  prepareAttachments,
  type DraftFile,
  type DraftImage,
} from "./chat-images";
import { lastChatLocation, readChatSettings } from "./chat-preferences";
import {
  nextChatTitle,
  providerNames,
  usesAppServer,
  type ChatCapabilities,
  type ChatProvider,
  type ChatSettings,
  type ChatSummary,
} from "./chats";
import { ModalDialog } from "./ModalDialog";
import { t } from "./i18n";
import { nameValidationMessage } from "./names";
import "./new-chat.css";

export interface NewChatRequest {
  machineId: string;
  provider: ChatProvider;
  cwd: string;
  title: string;
  settings: ChatSettings;
  draft?: InitialChatDraft;
  createKey: string;
}

export function NewChatDialog({
  user,
  machines,
  capabilities,
  chats,
  initial,
  busy,
  error,
  onCreate,
  onClose,
}: {
  user: string;
  machines: MachineInfo[];
  capabilities: Map<string, ChatCapabilities>;
  chats: ChatSummary[];
  initial: { machineId: string; cwd?: string; provider?: ChatProvider };
  busy: boolean;
  error: string;
  onCreate: (request: NewChatRequest) => void;
  onClose: () => void;
}) {
  function locationFor(
    id: string,
    requestedProvider?: ChatProvider,
    requestedCwd?: string,
  ) {
    const remembered = lastChatLocation(user, id);
    const candidate = requestedProvider ?? remembered.provider;
    const provider = capabilities.get(id)?.providers?.includes(candidate)
      ? candidate
      : "codex";
    const cwd =
      requestedCwd ??
      remembered.cwd ??
      machines.find((m) => m.id === id)?.defaultCwd ??
      "";
    return { machineId: id, provider, cwd };
  }
  const [location, setLocation] = useState(() =>
    locationFor(initial.machineId, initial.provider, initial.cwd),
  );
  const { machineId, provider, cwd } = location;
  const machine = machines.find((m) => m.id === machineId);
  const caps = capabilities.get(machineId);
  const providers = caps?.providers ?? ["codex"];
  const [expanded, setExpanded] = useState(!cwd);
  const [title, setTitle] = useState(() =>
    nextChatTitle(chats, machineId, provider),
  );
  const [settings, setSettings] = useState(() =>
    readChatSettings(user, machineId, provider, cwd),
  );
  const [target, setTarget] = useState<ChatSettingsTarget>();
  const [text, setText] = useState("");
  const [images, setImages] = useState<DraftImage[]>([]);
  const [files, setFiles] = useState<DraftFile[]>([]);
  const [preparing, setPreparing] = useState(false);
  const [draftError, setDraftError] = useState("");
  const fileInput = useRef<HTMLInputElement>(null);
  const preparingRef = useRef(false);
  const composing = useRef(false);
  const attempt = useRef({ signature: "", key: "" });
  const catalogState = useChatModelCatalog(machineId, provider, cwd, !!machine);
  const { catalog } = catalogState;
  const supportsFiles =
    caps?.advanced ??
    Boolean(caps?.codexLibrary || caps?.permissionControls || catalog);
  const hasMessage = !!(text.trim() || images.length || files.length);
  const disabled = busy || preparing;

  function changeLocation(next: typeof location) {
    if (title === nextChatTitle(chats, machineId, provider))
      setTitle(nextChatTitle(chats, next.machineId, next.provider));
    const remembered = readChatSettings(
      user,
      next.machineId,
      next.provider,
      next.cwd,
    );
    setSettings(
      next.machineId === machineId && next.provider === provider
        ? {
            ...settings,
            permissionMode: remembered.permissionMode,
            providerMode: remembered.providerMode,
          }
        : remembered,
    );
    setLocation(next);
    setDraftError("");
  }

  async function attach(incoming: File[]) {
    if (!incoming.length || preparingRef.current || busy) return;
    preparingRef.current = true;
    setPreparing(true);
    setDraftError("");
    try {
      const added = await prepareAttachments(
        incoming,
        images,
        files,
        supportsFiles,
      );
      setImages((previous) => [...previous, ...added.images]);
      setFiles((previous) => [...previous, ...added.files]);
    } catch (err) {
      setDraftError((err as Error).message);
    } finally {
      preparingRef.current = false;
      setPreparing(false);
    }
  }

  function submit() {
    if (disabled || !machine) return;
    if (!cwd.trim() || nameValidationMessage(title)) {
      setExpanded(true);
      setDraftError(nameValidationMessage(title) || "无效工作目录");
      return;
    }
    if (files.length && !supportsFiles) {
      setDraftError("请更新设备上的 Agent 以发送文件");
      return;
    }
    const signature = JSON.stringify([location, title, settings]);
    if (signature !== attempt.current.signature)
      attempt.current = { signature, key: randomId() };
    onCreate({
      ...location,
      title,
      settings,
      createKey: attempt.current.key,
      draft: hasMessage
        ? { text, images, files, requestId: randomId() }
        : undefined,
    });
  }
  const sendLabel = t(hasMessage ? "发送消息" : "创建会话");
  return (
    <>
      <ModalDialog
        className="modal new-chat-dialog"
        labelledBy="new-chat-title"
        busy={disabled}
        onClose={onClose}
      >
        <header className="modal-heading">
          <h2 id="new-chat-title">{t("新建会话")}</h2>
          <button
            aria-label={t("关闭弹窗")}
            onClick={onClose}
            disabled={disabled}
          >
            <X size={18} />
          </button>
        </header>
        <button
          type="button"
          className="new-chat-location"
          aria-label={t("会话位置")}
          aria-expanded={expanded}
          onClick={() => setExpanded(!expanded)}
          disabled={disabled}
          title={[machine?.name, cwd, providerNames[provider]].join(" · ")}
        >
          <FolderOpen size={15} aria-hidden="true" />
          <span>
            {machine?.name} · {cwd || t("工作目录")}
          </span>
          <span className="new-chat-tool">{providerNames[provider]}</span>
          <ChevronDown size={14} aria-hidden="true" />
        </button>
        {expanded && (
          <div className="new-chat-location-fields">
            <label>
              {t("设备")}
              <select
                value={machineId}
                onChange={(e) => changeLocation(locationFor(e.target.value))}
                disabled={disabled}
              >
                {machines.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.name}
                  </option>
                ))}
              </select>
            </label>
            {providers.length > 1 && (
              <label>
                {t("会话工具")}
                <select
                  value={provider}
                  disabled={disabled}
                  onChange={(e) =>
                    changeLocation({
                      ...location,
                      provider: e.target.value as ChatProvider,
                    })
                  }
                >
                  {providers.map((p) => (
                    <option key={p} value={p}>
                      {providerNames[p]}
                    </option>
                  ))}
                </select>
              </label>
            )}
            <label>
              {t("会话名称")}
              <input
                value={title}
                disabled={disabled}
                onChange={(e) => setTitle(e.target.value)}
              />
            </label>
            <label>
              {t("设备上的工作目录")}
              <input
                value={cwd}
                disabled={disabled}
                onChange={(e) =>
                  changeLocation({ ...location, cwd: e.target.value })
                }
              />
            </label>
          </div>
        )}
        {(draftError || error) && (
          <div className="error" role="alert">
            {t(draftError || error)}
          </div>
        )}
        <form
          className="chat-composer compact-chat-composer"
          onSubmit={(e) => {
            e.preventDefault();
            submit();
          }}
          onDragOver={(e) => {
            if (e.dataTransfer.types.includes("Files")) e.preventDefault();
          }}
          onDrop={(e) => {
            if (e.dataTransfer.files.length) {
              e.preventDefault();
              void attach(Array.from(e.dataTransfer.files));
            }
          }}
        >
          <ChatDraftAttachments
            files={files}
            images={images}
            disabled={disabled}
            onRemoveFile={(i) =>
              setFiles((previous) => previous.filter((_, idx) => idx !== i))
            }
            onRemoveImage={(i) =>
              setImages((previous) => previous.filter((_, idx) => idx !== i))
            }
          />
          <textarea
            data-dialog-autofocus
            enterKeyHint="send"
            rows={2}
            aria-label={t("消息")}
            placeholder={t("输入消息…")}
            value={text}
            disabled={busy}
            onChange={(e) => setText(e.target.value)}
            onCompositionStart={() => {
              composing.current = true;
            }}
            onCompositionEnd={() => {
              composing.current = false;
            }}
            onKeyDown={(e) => {
              if (
                e.key === "Enter" &&
                !e.shiftKey &&
                !composing.current &&
                !e.nativeEvent.isComposing &&
                e.nativeEvent.keyCode !== 229
              ) {
                e.preventDefault();
                if (hasMessage && !e.repeat) submit();
              }
            }}
            onPaste={(e) => {
              if (e.clipboardData.files.length) {
                e.preventDefault();
                void attach(Array.from(e.clipboardData.files));
              }
            }}
          />
          <input
            type="file"
            hidden
            multiple
            ref={fileInput}
            onChange={(e) => {
              const added = Array.from(e.target.files ?? []);
              e.target.value = "";
              void attach(added);
            }}
          />
          <ChatComposerToolbar
            provider={provider}
            settings={settings}
            catalog={catalog?.models}
            defaults={catalog?.defaults}
            disabled={disabled}
            attachment={{
              onClick: () => fileInput.current?.click(),
              disabled,
              preparing,
            }}
            onPermissions={
              usesAppServer(provider) || caps?.permissionControls
                ? () => setTarget("permissions")
                : undefined
            }
            onModel={
              usesAppServer(provider) ? () => setTarget("model") : undefined
            }
            actions={
              <button
                className="primary"
                type="submit"
                disabled={disabled || !machine}
                aria-label={sendLabel}
                title={sendLabel}
              >
                <ArrowUp size={18} />
              </button>
            }
          />
        </form>
      </ModalDialog>
      {target && (
        <ChatComposerSettingsDialog
          provider={provider}
          machineId={machineId}
          cwd={cwd}
          permissionControls={!!caps?.permissionControls}
          value={settings}
          target={target}
          catalogState={catalogState}
          onChange={setSettings}
          onClose={() => setTarget(undefined)}
        />
      )}
    </>
  );
}
