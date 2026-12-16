import { useEffect, useRef, useState } from "react";
import { post } from "../api";
import type { Project } from "../types";
import { parseHash, routeReplacement } from "./navigation";

const NAV_IDX_KEY = "tpNavIdx";

function readNavIdx(state: unknown): number | null {
  if (state && typeof state === "object" && NAV_IDX_KEY in state) {
    const val = (state as Record<string, unknown>)[NAV_IDX_KEY];
    if (typeof val === "number" && Number.isInteger(val) && val >= 0) return val;
  }
  return null;
}

function stampNavIdx(idx: number) {
  try {
    const base = history.state && typeof history.state === "object" ? history.state : {};
    history.replaceState({ ...base, [NAV_IDX_KEY]: idx }, "");
  } catch {
    // Ignore restricted history.replaceState environments
  }
}

export function useHashNavigation(projects: Project[] | null, onNavigate: () => void) {
  const [route, setRoute] = useState(() => parseHash(location.hash));
  const [navIdx, setNavIdx] = useState(() => readNavIdx(typeof history !== "undefined" ? history.state : null) ?? 0);
  const replacingHashRef = useRef<string | null>(null);

  useEffect(() => {
    let last = parseHash(location.hash);
    setRoute(last);
    const initialIdx = readNavIdx(history.state);
    let currentIdx = initialIdx ?? 0;
    if (initialIdx === null) {
      stampNavIdx(0);
    }
    setNavIdx(currentIdx);
    // Record visits two levels deep (projects/<id>, settings/repos) for TP-136.
    const recordView = (tab: string) => void post("/api/view", { tab }).catch(() => {});
    recordView(last.view);
    const onHashChange = () => {
      const next = parseHash(location.hash);
      const stateIdx = readNavIdx(history.state);
      if (replacingHashRef.current !== null && location.hash === replacingHashRef.current) {
        replacingHashRef.current = null;
        stampNavIdx(currentIdx);
      } else if (stateIdx !== null) {
        currentIdx = stateIdx;
      } else {
        currentIdx += 1;
        stampNavIdx(currentIdx);
      }
      setNavIdx(currentIdx);
      if (next.view !== last.view) recordView(next.view);
      setRoute(next);
      onNavigate();
      window.scrollTo(0, 0);
      last = next;
    };
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, [onNavigate]);

  const replacement = routeReplacement(route, projects);
  useEffect(() => {
    if (replacement && location.hash === route.hash) {
      replacingHashRef.current = replacement;
      location.replace(replacement);
    }
  }, [replacement, route.hash]);

  const resolved = replacement ? parseHash(replacement) : route;
  return { ...resolved, canGoBack: navIdx > 0 };
}

export function useCommandPalette() {
  const [open, setOpen] = useState(false);
  const isMac = /Mac|iPhone|iPad/.test(navigator.platform);
  useEffect(() => {
    // Window-level so it works in the chat composer. On Mac, Ctrl+K remains a textarea line-kill.
    const onKeyDown = (e: KeyboardEvent) => {
      // With the Korean input source e.key can be "ㅏ" for KeyK.
      if ((isMac ? e.metaKey : e.ctrlKey) && !e.altKey && !e.shiftKey && (e.code === "KeyK" || e.key.toLowerCase() === "k")) {
        e.preventDefault();
        if (!e.repeat) setOpen((value) => !value);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [isMac]);

  return { open, setOpen, isMac };
}
