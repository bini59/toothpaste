import { useEffect, useRef, useState } from "react";
import { Loader2, Search, X } from "lucide-react";
import { ago } from "../../lib";
import { Badge, Input } from "../../ui";
import { searchChatMessages } from "./api";
import { parseSearchSnippet } from "./chatHelpers";
import type { ChatSearchResult } from "./types";

export interface ChatSearchBarProps {
  projectId: string;
  onSelectResult: (result: ChatSearchResult) => void;
}

const ROLE_LABEL: Record<ChatSearchResult["role"], string> = {
  user: "나",
  assistant: "에이전트",
  compaction: "압축",
  reset: "리셋",
};

export function ChatSearchBar({ projectId, onSelectResult }: ChatSearchBarProps) {
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [results, setResults] = useState<ChatSearchResult[]>([]);
  const [error, setError] = useState("");
  const containerRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const onPointerDown = (e: MouseEvent) => {
      if (containerRef.current && !containerRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    return () => document.removeEventListener("mousedown", onPointerDown);
  }, []);

  useEffect(() => {
    const trimmed = query.trim();
    if (!trimmed) {
      setResults([]);
      setError("");
      setLoading(false);
      return;
    }
    const ctrl = new AbortController();
    setLoading(true);
    setError("");
    const timer = setTimeout(() => {
      void searchChatMessages(projectId, trimmed, 30, ctrl.signal)
        .then((res) => {
          if (ctrl.signal.aborted) return;
          setResults(res.results);
          setOpen(true);
        })
        .catch((e) => {
          if (ctrl.signal.aborted) return;
          setError((e as Error).message);
          setResults([]);
          setOpen(true);
        })
        .finally(() => {
          if (!ctrl.signal.aborted) setLoading(false);
        });
    }, 220);

    return () => {
      clearTimeout(timer);
      ctrl.abort();
    };
  }, [projectId, query]);

  const trimmed = query.trim();
  const showDropdown = open && trimmed.length > 0;

  return (
    <div ref={containerRef} className="relative w-full sm:w-56 md:w-64">
      <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-text-muted" />
      <Input
        type="text"
        role="searchbox"
        aria-label="채팅 · 아카이브 검색"
        placeholder="메인 · 아카이브 검색"
        className="h-8 pl-8 pr-7 text-xs"
        value={query}
        onFocus={() => {
          if (trimmed) setOpen(true);
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            setOpen(false);
            (e.currentTarget as HTMLInputElement).blur();
          }
        }}
        onChange={(e) => {
          setQuery(e.target.value);
          if (e.target.value.trim()) setOpen(true);
        }}
      />
      {loading ? (
        <Loader2 className="pointer-events-none absolute right-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 animate-spin text-text-muted" />
      ) : query ? (
        <button
          type="button"
          aria-label="검색어 지우기"
          onClick={() => {
            setQuery("");
            setResults([]);
            setOpen(false);
          }}
          className="absolute right-1.5 top-1/2 -translate-y-1/2 rounded p-0.5 text-text-muted hover:bg-grey-100 hover:text-text-main"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      ) : null}

      {showDropdown && (
        <div
          role="region"
          aria-label="검색 결과"
          className="absolute right-0 top-full z-30 mt-1.5 max-h-96 w-full min-w-[280px] overflow-y-auto rounded-lg border border-border bg-surface shadow-lg sm:w-96"
        >
          {error ? (
            <p className="px-3 py-3 text-xs text-danger-700">{error}</p>
          ) : loading && results.length === 0 ? (
            <p className="px-3 py-4 text-center text-xs text-text-muted">검색하는 중…</p>
          ) : results.length === 0 ? (
            <p className="px-3 py-4 text-center text-xs text-text-muted">검색 결과가 없어요</p>
          ) : (
            <ul className="divide-y divide-border">
              {results.map((r) => {
                const parts = parseSearchSnippet(r.snippet);
                return (
                  <li key={`${r.conversation_id}-${r.message_id}`}>
                    <button
                      type="button"
                      onClick={() => {
                        onSelectResult(r);
                        setOpen(false);
                      }}
                      className="block w-full px-3 py-2.5 text-left transition-colors hover:bg-grey-50"
                    >
                      <div className="flex items-center gap-1.5 text-[11px]">
                        <Badge status={r.is_main ? "info" : "draft"} className="px-1.5 py-0 text-[10px]">
                          {r.is_main ? "메인" : "아카이브"}
                        </Badge>
                        {!r.is_main && (
                          <span className="min-w-0 flex-1 truncate font-medium text-text-main">
                            {r.conversation_title}
                          </span>
                        )}
                        <span className="shrink-0 text-text-muted">
                          {ROLE_LABEL[r.role] ?? r.role} · {ago(r.ts)}
                        </span>
                      </div>
                      <p className="mt-1 line-clamp-2 text-xs text-text-main">
                        {parts.map((p, idx) =>
                          p.highlighted ? (
                            <mark key={idx} className="rounded bg-warning-100 px-0.5 text-text-main">
                              {p.text}
                            </mark>
                          ) : (
                            <span key={idx}>{p.text}</span>
                          ),
                        )}
                      </p>
                    </button>
                  </li>
                );
              })}
            </ul>
          )}
        </div>
      )}
    </div>
  );
}
