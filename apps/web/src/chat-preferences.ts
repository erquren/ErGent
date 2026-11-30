import {
  deviceDefaults,
  permissionLabels,
  providerNames,
  type ChatProvider,
  type ChatSettings,
} from "./chats";

function key(parts: string[]) {
  return "ergent.chatPreferences." + JSON.stringify(parts);
}

function read(parts: string[]): Record<string, unknown> {
  try {
    const value = JSON.parse(localStorage.getItem(key(parts)) ?? "{}");
    return value && typeof value === "object" ? value : {};
  } catch {
    return {};
  }
}

function write(parts: string[], value: object) {
  try {
    localStorage.setItem(key(parts), JSON.stringify(value));
  } catch {
    /* Private browsing can disable storage. */
  }
}

export function lastChatLocation(user: string, machine: string) {
  const { provider, cwd } = read([user, machine]);
  return {
    provider:
      typeof provider === "string" && Object.hasOwn(providerNames, provider)
        ? (provider as ChatProvider)
        : ("codex" as const),
    cwd: typeof cwd === "string" && cwd.trim() ? cwd : undefined,
  };
}

export function readChatSettings(
  user: string,
  machine: string,
  provider: ChatProvider,
  cwd: string,
): ChatSettings {
  const scope = [user, machine, provider];
  const inference = read(scope);
  const access = read([...scope, cwd]);
  return {
    model: typeof inference.model === "string" ? inference.model : null,
    reasoningEffort:
      typeof inference.reasoningEffort === "string"
        ? inference.reasoningEffort
        : null,
    serviceTier:
      inference.serviceTier === "fast" || inference.serviceTier === "default"
        ? inference.serviceTier
        : null,
    permissionMode:
      typeof access.permissionMode === "string" &&
      Object.hasOwn(permissionLabels, access.permissionMode)
        ? (access.permissionMode as ChatSettings["permissionMode"])
        : deviceDefaults.permissionMode,
    providerMode:
      typeof access.providerMode === "string" ? access.providerMode : null,
  };
}

export function rememberChatSettings(
  user: string,
  machine: string,
  provider: ChatProvider,
  cwd: string,
  settings: ChatSettings,
  rememberLocation = false,
) {
  const scope = [user, machine, provider];
  write(scope, {
    model: settings.model,
    reasoningEffort: settings.reasoningEffort,
    serviceTier: settings.serviceTier,
  });
  write([...scope, cwd], {
    permissionMode: settings.permissionMode,
    providerMode: settings.providerMode,
  });
  if (rememberLocation) write([user, machine], { provider, cwd });
}
