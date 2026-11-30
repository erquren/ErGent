import { useId, useState, type KeyboardEvent } from "react";
import { t } from "./i18n";
import { useCliData, type CliCommand } from "./chat-cli";
import { providerNames, usesAppServer, type ChatSummary } from "./chats";

export type SlashEntry = CliCommand & {
  label?: string;
  disabledReason?: string;
  run?: () => void;
};

export function useChatSlashCommands(
  text: string,
  setDraft: (next: string) => void,
  chat: ChatSummary,
  online: boolean,
  controls: SlashEntry[],
  sendNative: (message: string) => void,
  openNative: (draft: string) => void,
) {
  const id = useId();
  const [index, setIndex] = useState(0);
  const [focused, setFocused] = useState(false);
  const [composing, setComposing] = useState(false);
  const [dismissed, setDismissed] = useState(false);
  // A command starts at the beginning of a single-line draft. Leave paths,
  // prose and pasted multiline input to the normal message composer.
  const provider = chat.provider ?? "codex";
  const native = !usesAppServer(provider);
  const match = native
    ? /^\/([^\s/]*)(?:[ \t]+([^\r\n]*))?$/u.exec(text)
    : /^\/([\p{L}\p{N}:._-]*)(?:[ \t]+([^\r\n]*))?$/u.exec(text);
  const token = match?.[1].toLowerCase() ?? "";
  const name = "/" + token;
  const hasArgs = !!match?.[2]?.trim();
  const browsing = !dismissed && !!match;
  const available = chat.canSend;
  const remote = useCliData<{ commands: CliCommand[] }>(
    (native || chat.cliActions) &&
      available &&
      online &&
      chat.cliCommands &&
      browsing &&
      match[2] === undefined
      ? `/chats/${chat.id}/cli/commands`
      : undefined,
    JSON.stringify([provider, chat.cliThreadId, chat.providerMode]),
  );
  const picker = useCliData<{ commands: CliCommand[] }>(
    native &&
      chat.cliActions &&
      online &&
      available &&
      browsing &&
      match[2] === undefined
      ? "/chats/" + chat.id + "/cli/picker"
      : undefined,
    provider,
  );
  const reported = remote?.data?.commands ?? [];
  const extra = (picker?.data?.commands ?? []).filter(
    (command) => !reported.some((entry) => entry.name === command.name),
  );
  const inTerminal = (command: CliCommand) => ({
    ...command,
    run: () => openNative(command.name),
  });
  const catalog: SlashEntry[] = native
    ? [...reported, ...extra.map(inTerminal)]
    : [
        ...controls,
        ...reported
          .filter(
            (command) => !controls.some((local) => local.name === command.name),
          )
          .map(inTerminal),
      ];
  const exact = catalog.find((entry) => entry.name.toLowerCase() === name);
  // A space completes a native command. Keep its arguments in the normal
  // composer and send the complete text through the provider's prompt protocol.
  const pending =
    browsing && (native ? match[2] === undefined : !hasArgs || !!exact);
  const entries =
    !pending || hasArgs
      ? []
      : catalog.filter(
          (entry) =>
            entry.name.toLowerCase().startsWith(name) ||
            entry.label?.toLowerCase().includes(token) ||
            entry.description.toLowerCase().includes(token),
        );
  if (exact && entries.includes(exact)) {
    entries.splice(entries.indexOf(exact), 1);
    entries.unshift(exact);
  }
  const activeIndex = Math.max(0, Math.min(index, entries.length - 1));
  const open = pending && focused && !composing;
  function change(next: string) {
    setIndex(0);
    setDismissed(false);
    setDraft(next);
  }
  function choose(command: string) {
    const entry = entries.find((candidate) => candidate.name === command);
    if (!entry || entry.disabledReason) return;
    if (native && !entry.run) {
      if (entry.argumentHint) change(command + " ");
      else sendNative(command);
      return;
    }
    change("");
    entry.run?.();
  }
  function submit() {
    if (!pending) return false;
    if (!composing && entries[activeIndex]) choose(entries[activeIndex].name);
    return true;
  }
  function keyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (
      composing ||
      event.nativeEvent.isComposing ||
      event.nativeEvent.keyCode === 229
    )
      return true;
    if (!open || event.shiftKey || event.altKey) return false;
    switch (event.key) {
      case "ArrowDown":
      case "ArrowUp":
        if (!entries.length) return false;
        setIndex(
          (activeIndex +
            (event.key === "ArrowDown" ? 1 : -1) +
            entries.length) %
            entries.length,
        );
        break;
      case "Escape":
        setDismissed(true);
        break;
      case "Tab":
        if (!entries[activeIndex] || text === entries[activeIndex].name)
          return false;
        change(entries[activeIndex].name);
        break;
      case "Enter":
        if (!event.repeat) submit();
        break;
      default:
        return false;
    }
    event.preventDefault();
    return true;
  }
  function emptyMessage() {
    if (!native) {
      return hasArgs
        ? t("请单独输入 {command}，再在面板中选择。", { command: name })
        : undefined;
    }
    if (!online) return t("设备离线");
    if (!chat.cliCommands) return t("更新设备 Agent 后可读取 CLI 命令");
    if (!available) return t("会话就绪后可读取命令");
    if (remote?.error) return t(remote.error);
    const tool = providerNames[provider];
    if (!remote?.data) return t("正在读取 {tool} 命令…", { tool });
    if (!catalog.length) return t("{tool} 未提供斜杠命令", { tool });
  }
  return {
    id,
    entries,
    activeIndex,
    open,
    pending,
    choose,
    change,
    keyDown,
    submit,
    setFocused,
    setComposing,
    dismiss: () => setDismissed(true),
    nativeStatus:
      chat.cliActions && available && online
        ? remote?.error
          ? t(remote.error)
          : remote?.data
            ? t("CLI 返回 {count} 项", {
                count: reported.length + extra.length,
              })
            : t("正在读取 CLI 菜单…")
        : undefined,
    emptyMessage: entries.length ? undefined : emptyMessage(),
  };
}
