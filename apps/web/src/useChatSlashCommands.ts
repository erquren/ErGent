import { useId, useState, type KeyboardEvent } from "react";
import { t } from "./i18n";

const descriptions = {
  "/model": "选择模型和思考强度",
  "/fast": "选择 Fast 或标准速度",
  "/permissions": "设置任务执行权限",
  "/status": "查看当前会话状态",
  "/new": "在当前目录新建会话",
  "/resume": "打开此设备的历史会话",
} as const;

export type ChatSlashCommand = keyof typeof descriptions;

function isCommand(name: string): name is ChatSlashCommand {
  return Object.hasOwn(descriptions, name);
}

export function useChatSlashCommands(
  text: string,
  setDraft: (next: string) => void,
  run: (name: ChatSlashCommand) => void,
  canCreate: boolean,
  canResume: boolean,
  canConfigure: boolean,
  canConfigurePermissions: boolean,
) {
  const id = useId();
  const [index, setIndex] = useState(0);
  const [focused, setFocused] = useState(false);
  const [composing, setComposing] = useState(false);
  const [dismissed, setDismissed] = useState(false);
  // A command starts at the beginning of a single-line draft. Leave paths,
  // prose and pasted multiline input to the normal message composer.
  const match = /^\/([\p{L}\p{N}-]*)(?:[ \t]+([^\r\n]*))?$/u.exec(text);
  const token = match?.[1].toLowerCase() ?? "";
  const name = "/" + token;
  const hasArgs = !!match?.[2]?.trim();
  const available = (command: ChatSlashCommand) =>
    (command !== "/new" || canCreate) &&
    (command !== "/resume" || canResume) &&
    (command !== "/permissions" || canConfigurePermissions) &&
    (canConfigure || !["/model", "/fast"].includes(command));
  const pending = !dismissed && !!match && (!hasArgs || isCommand(name));
  const entries =
    !pending || hasArgs
      ? []
      : Object.entries(descriptions)
          .filter(([key]) => available(key as ChatSlashCommand))
          .map(([name, description]) => ({ name, description: t(description) }))
          .filter(
            (entry) =>
              entry.name.startsWith(name) ||
              entry.description.toLowerCase().includes(token),
          );
  const activeIndex = Math.max(0, Math.min(index, entries.length - 1));
  const open = pending && focused && !composing;
  function change(next: string) {
    setIndex(0);
    setDismissed(false);
    setDraft(next);
  }
  function choose(command: string) {
    if (!isCommand(command) || !available(command)) return;
    change("");
    run(command);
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
        submit();
        break;
      default:
        return false;
    }
    event.preventDefault();
    return true;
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
    emptyMessage: hasArgs
      ? t("请单独输入 {command}，再在面板中选择。", { command: name })
      : undefined,
  };
}
