import { useCallback, useEffect, useState } from "react";
import { api } from "./api";

export type PermissionMode = "default" | "onRequest" | "alwaysAllow";
export type ServiceTier = "default" | "fast";
const reasoningLabels = new Map([
  ["none", "无"],
  ["minimal", "极低"],
  ["low", "低"],
  ["medium", "中"],
  ["high", "高"],
  ["xhigh", "极高"],
  ["max", "最高"],
  ["ultra", "超高"],
]);
export function reasoningLabel(effort: string) {
  return reasoningLabels.get(effort) ?? effort;
}
export interface ChatModel {
  id: string;
  displayName: string;
  isDefault?: boolean;
  supportedReasoningEfforts?: string[];
  defaultReasoningEffort?: string | null;
  supportsFast?: boolean;
}
export interface ChatSettings {
  model: string | null;
  permissionMode: PermissionMode;
  reasoningEffort: string | null;
  serviceTier: ServiceTier | null;
}
export const deviceDefaults: ChatSettings = {
  model: null,
  permissionMode: "default",
  reasoningEffort: null,
  serviceTier: null,
};
export const permissionLabels: Record<PermissionMode, string> = {
  default: "设备默认",
  onRequest: "按需审批",
  alwaysAllow: "工作区内总是允许",
};
export interface ChatQuestion {
  id: string;
  header: string;
  question: string;
  isOther: boolean;
  isSecret: boolean;
  options: { label: string; description: string }[] | null;
}

export interface ChatSummary {
  nativeThreadId?: string | null;
  id: string;
  machineId: string;
  title: string;
  cwd: string;
  status:
    | "creating"
    | "idle"
    | "running"
    | "approval"
    | "question"
    | "failed"
    | "interrupted";
  approval?: { requestId: string; text: string } | null;
  question?: { requestId: string; questions: ChatQuestion[] } | null;
  model?: string | null;
  permissionMode?: PermissionMode;
  reasoningEffort?: string | null;
  serviceTier?: ServiceTier | null;
  advanced?: boolean;
  activeTurnId?: string | null;
  archived?: boolean;
  canSend: boolean;
}

export interface ChatEvent {
  id: number;
  kind:
    | "user"
    | "assistant_delta"
    | "assistant_message"
    | "user_delta"
    | "activity"
    | "approval"
    | "approval_resolved"
    | "steer_failed"
    | "question"
    | "question_resolved"
    | "completed"
    | "interrupted"
    | "failed"
    | "ready";
  text: string;
  images?: string[];
  files?: { name: string; mime: string; size: number; url: string }[];
}

// A failed device lookup must not discard another device's conversation list.
export function useChats(user: string | null, machinesKey: string) {
  const [chats, setChats] = useState<ChatSummary[]>([]);
  const [revision, setRevision] = useState(0);
  const [listError, setListError] = useState("");
  const [libraryDevices, setLibraryDevices] = useState<Set<string>>(new Set());
  useEffect(() => {
    setChats([]);
    setLibraryDevices(new Set());
    setListError("");
  }, [user]);
  useEffect(() => {
    if (!user) return;
    const machineIds = JSON.parse(machinesKey) as string[];
    let disposed = false;
    let inFlight = false;
    let timer: ReturnType<typeof setTimeout>;
    const refresh = async () => {
      if (inFlight || disposed) return;
      inFlight = true;
      clearTimeout(timer);
      const results = await Promise.allSettled(
        machineIds.map((id) =>
          api<{ items: ChatSummary[]; codexLibrary?: boolean }>(
            `/machines/${id}/chats`,
          ),
        ),
      );
      if (disposed) return;
      setLibraryDevices(
        (previous) =>
          new Set(
            machineIds.filter((id, i) => {
              const result = results[i];
              return result.status === "fulfilled"
                ? result.value.codexLibrary
                : previous.has(id);
            }),
          ),
      );
      setChats((current) =>
        results.flatMap((res, i) =>
          res.status === "fulfilled"
            ? res.value.items
            : current.filter((c) => c.machineId === machineIds[i]),
        ),
      );
      setListError(
        results.some((r) => r.status === "rejected") ? "未能载入会话列表" : "",
      );
      inFlight = false;
      const running = results.some(
        (r) =>
          r.status === "fulfilled" &&
          r.value.items.some((chat) =>
            ["creating", "running", "approval", "question"].includes(
              chat.status,
            ),
          ),
      );
      timer = setTimeout(refresh, running ? 4000 : 15000);
    };
    void refresh();
    window.addEventListener("focus", refresh);
    return () => {
      disposed = true;
      clearTimeout(timer);
      window.removeEventListener("focus", refresh);
    };
  }, [user, machinesKey, revision]);
  function add(chat: ChatSummary) {
    setChats((previous) => [
      ...(chat.archived ? [] : [chat]),
      ...previous.filter((c) => c.id !== chat.id),
    ]);
    setRevision((v) => v + 1);
  }
  const observe = useCallback((chat: ChatSummary) => {
    setChats((items) => {
      const old = items.find((c) => c.id === chat.id);
      if (
        !old ||
        (old.status === chat.status &&
          old.title === chat.title &&
          old.model === chat.model &&
          old.reasoningEffort === chat.reasoningEffort &&
          old.serviceTier === chat.serviceTier &&
          old.permissionMode === chat.permissionMode)
      )
        return items;
      return items.map((c) => (c.id === chat.id ? chat : c));
    });
  }, []);
  return { chats, add, observe, listError, libraryDevices };
}
