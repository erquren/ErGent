import { useEffect, useRef, useState } from "react";
import { api } from "./api";

export interface CliCommand {
  name: string;
  description: string;
  argumentHint?: string;
}

export function useCliData<T>(path?: string, scope = "") {
  const [result, setResult] = useState<{
    path: string;
    scope: string;
    data?: T;
    error?: string;
  }>();
  const cached = useRef<{ path: string; scope: string; data: T } | null>(null);
  const pending = useRef<{
    path: string;
    scope: string;
    request: Promise<T>;
  } | null>(null);
  useEffect(() => {
    if (!path) return;
    if (cached.current?.path === path && cached.current.scope === scope) {
      setResult(cached.current);
      return;
    }
    let current = true;
    setResult(undefined);
    const task =
      pending.current?.path === path && pending.current.scope === scope
        ? pending.current
        : { path, scope, request: api<T>(path) };
    pending.current = task;
    task.request.then(
      (data) => {
        if (pending.current === task) {
          pending.current = null;
          cached.current = { path, scope, data };
        }
        if (current) setResult({ path, scope, data });
      },
      (error: Error) => {
        if (pending.current === task) pending.current = null;
        if (current) setResult({ path, scope, error: error.message });
      },
    );
    return () => {
      current = false;
    };
  }, [path, scope]);
  return result?.path === path && result?.scope === scope ? result : undefined;
}
