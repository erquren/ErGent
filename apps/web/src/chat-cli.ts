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
  useEffect(() => {
    if (!path) return;
    if (cached.current?.path === path && cached.current.scope === scope) {
      setResult(cached.current);
      return;
    }
    let current = true;
    setResult(undefined);
    api<T>(path).then(
      (data) => {
        if (!current) return;
        cached.current = { path, scope, data };
        setResult(cached.current);
      },
      (error: Error) => {
        if (current) setResult({ path, scope, error: error.message });
      },
    );
    return () => {
      current = false;
    };
  }, [path, scope]);
  return result?.path === path && result?.scope === scope ? result : undefined;
}
