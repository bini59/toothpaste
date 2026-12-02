import { useCallback, useEffect, useRef, useState } from "react";
import { fetchAgentModels, fetchConfig, fetchConfigHistory, fetchRepoInfo } from "../../api";
import type { AgentModel, ConfigState, HistoryRow, RepoInfo } from "../../types";
import { same } from "./values";

export function useConfig() {
  const [c, setC] = useState<ConfigState | null>(null);
  const [error, setError] = useState("");
  const load = useCallback(() => fetchConfig().then((x) => { setC(x); setError(""); }).catch((e) => setError(String(e))), []);
  useEffect(() => void load(), [load]);

  // Refresh the snapshot while a trial is running so its result becomes visible.
  const running = c && Object.values(c.check_runs).some((r) => r.status === "running");
  useEffect(() => {
    if (!running) return;
    const id = setInterval(load, 4000);
    return () => clearInterval(id);
  }, [running, load]);
  return { c, error, load };
}

export function ConfigLoading({ error }: { error: string }) {
  return <p className="text-sm text-text-muted">{error ? `설정을 불러오지 못했어요: ${error}` : "불러오는 중…"}</p>;
}

const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value));

export function useConfigDraft<T extends object>(original: T) {
  const [draft, setDraft] = useState(() => clone(original));
  const previous = useRef(original);
  useEffect(() => {
    // A refresh (including a trial poll) should keep any edits in progress.
    const before = previous.current;
    previous.current = original;
    setDraft((current) => same(current, before) ? clone(original) : current);
  }, [original]);
  const edit = (update: (draft: T) => void) => setDraft((current) => {
    const next = clone(current);
    update(next);
    return next;
  });
  const reset = () => setDraft(clone(original));
  return { draft, edit, reset };
}

export function useAgentModels(enabled: boolean) {
  const [models, setModels] = useState<Record<string, AgentModel[]> | null>(null);
  const [neonReason, setNeonReason] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const loadedRef = useRef(false);
  const ctrlRef = useRef<AbortController | null>(null);

  const load = useCallback((refresh = false) => {
    ctrlRef.current?.abort();
    const ctrl = new AbortController();
    ctrlRef.current = ctrl;
    setLoading(true);
    setError("");
    fetchAgentModels(refresh, ctrl.signal).then((res) => {
      if (ctrl.signal.aborted) return;
      loadedRef.current = true;
      setModels(res.agent_models);
      setNeonReason(res.agy_neon_reason ?? null);
      setLoading(false);
    }, (e) => {
      if (ctrl.signal.aborted) return;
      setError(String(e));
      setLoading(false);
    });
  }, []);

  useEffect(() => {
    if (enabled && !loadedRef.current) load(false);
  }, [enabled, load]);

  useEffect(() => () => ctrlRef.current?.abort(), []);

  const pending = loading || (enabled && models === null && !error);
  return { models, neonReason, loading: pending, error, reload: (refresh = true) => load(refresh) };
}

export function useRepoInfo(repo: string | undefined, enabled: boolean) {
  const [info, setInfo] = useState<RepoInfo | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const loadedForRef = useRef<string | null>(null);
  const ctrlRef = useRef<AbortController | null>(null);

  const load = useCallback((target: string) => {
    ctrlRef.current?.abort();
    const ctrl = new AbortController();
    ctrlRef.current = ctrl;
    setLoading(true);
    setError("");
    fetchRepoInfo(target, ctrl.signal).then((res) => {
      if (ctrl.signal.aborted) return;
      loadedForRef.current = target;
      setInfo(res);
      setLoading(false);
    }, (e) => {
      if (ctrl.signal.aborted) return;
      setError(String(e));
      setLoading(false);
    });
  }, []);

  useEffect(() => {
    if (loadedForRef.current && loadedForRef.current !== repo) {
      ctrlRef.current?.abort();
      loadedForRef.current = null;
      setInfo(null);
      setError("");
    }
    if (enabled && repo && loadedForRef.current !== repo) load(repo);
  }, [enabled, repo, load]);

  useEffect(() => () => ctrlRef.current?.abort(), []);

  const current = info && info.repo === repo ? info : null;
  const pending = loading || (enabled && !!repo && current === null && !error);
  const reload = useCallback(() => {
    if (!repo) return;
    if (enabled) load(repo);
    else {
      ctrlRef.current?.abort();
      loadedForRef.current = null;
      setInfo(null);
      setError("");
    }
  }, [enabled, repo, load]);

  return { info: current, loading: pending, error, reload };
}

export function useProjectHistory(scopes: string[], enabled: boolean) {
  const scopeKey = scopes.join("\0");
  const [rows, setRows] = useState<HistoryRow[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    if (!enabled || !scopes.length) return;
    const ctrl = new AbortController();
    setLoading(true);
    setError("");
    fetchConfigHistory(scopes, 500, ctrl.signal).then((res) => {
      if (ctrl.signal.aborted) return;
      setRows(res.rows);
      setLoading(false);
    }, (e) => {
      if (ctrl.signal.aborted) return;
      setError(String(e));
      setLoading(false);
    });
    return () => ctrl.abort();
  }, [enabled, scopeKey]); // eslint-disable-line react-hooks/exhaustive-deps

  const pending = loading || (enabled && scopes.length > 0 && rows === null && !error);
  return { rows, loading: pending, error };
}
