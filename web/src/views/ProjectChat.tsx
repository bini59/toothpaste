import { useCallback, useEffect, useState } from "react";
import type { Project } from "../types";
import { ArchiveDrawer } from "./chat/ArchiveDrawer";
import { BtwSidePanel } from "./chat/BtwSidePanel";
import { splitMainAndArchive } from "./chat/chatHelpers";
import { ChatThread } from "./chat/ChatThread";
import { MemoryModal } from "./chat/MemoryModal";
import type { ChatSearchResult } from "./chat/types";
import { useBtw } from "./chat/useBtw";
import { useChatConversations, useMainConversation } from "./chat/useChat";
import { projectHref } from "./Projects";

export function ProjectChat({ project, conv, onChanged }: { project: Project; conv: string; onChanged: () => void }) {
  const { value: mainConv, error: mainError, reload: reloadMain } = useMainConversation(project.id);
  const { value: list, reload: reloadList } = useChatConversations(project.id);

  const [memoryOpen, setMemoryOpen] = useState(false);
  const [memoryRefreshTick, setMemoryRefreshTick] = useState(0);
  const [archiveOpen, setArchiveOpen] = useState(false);
  const [archiveConvId, setArchiveConvId] = useState<string | null>(null);
  const [archiveHighlightId, setArchiveHighlightId] = useState<number | null>(null);
  const [mainHighlightId, setMainHighlightId] = useState<number | null>(null);

  const handleMemoryUpdated = useCallback(() => {
    setMemoryRefreshTick((n) => n + 1);
  }, []);

  const btw = useBtw(project.id, handleMemoryUpdated);

  const changed = useCallback(() => {
    void reloadMain();
    void reloadList();
    onChanged();
  }, [reloadMain, reloadList, onChanged]);

  // If navigated directly to a legacy/archived conversation URL (#projects/<id>/chat/<convId>),
  // open it in the read-only archive drawer while keeping the main timeline underneath.
  const mainConvId = mainConv?.id ?? null;
  useEffect(() => {
    if (!conv || !mainConvId) return;
    if (conv !== mainConvId) {
      setArchiveConvId(conv);
      setArchiveHighlightId(null);
      setArchiveOpen(true);
    }
  }, [conv, mainConvId]);

  // Clear temporary message highlight after a few seconds.
  useEffect(() => {
    if (!mainHighlightId) return;
    const timer = setTimeout(() => setMainHighlightId(null), 4_000);
    return () => clearTimeout(timer);
  }, [mainHighlightId]);

  const { archives } = splitMainAndArchive(list, mainConv?.id);

  const handleCloseArchive = useCallback(() => {
    setArchiveOpen(false);
    setArchiveConvId(null);
    setArchiveHighlightId(null);
    if (conv && mainConv && conv !== mainConv.id) {
      location.hash = projectHref(project.id);
    }
  }, [conv, mainConv, project.id]);

  const handleSelectSearchResult = useCallback(
    (result: ChatSearchResult) => {
      if (result.is_main || (mainConvId && result.conversation_id === mainConvId)) {
        setArchiveOpen(false);
        setArchiveConvId(null);
        setArchiveHighlightId(null);
        if (conv && mainConvId && conv !== mainConvId) {
          location.hash = projectHref(project.id);
        }
        setMainHighlightId(result.message_id);
      } else {
        setArchiveConvId(result.conversation_id);
        setArchiveHighlightId(result.message_id);
        setArchiveOpen(true);
      }
    },
    [conv, mainConvId, project.id],
  );

  const handleToggleBtw = useCallback(() => {
    if (btw.open) btw.close();
    else void btw.openPanel();
  }, [btw]);

  return (
    <div className="flex min-h-0 flex-1 overflow-hidden">
      <section className="flex min-h-0 min-w-0 flex-1 flex-col">
        {mainConv ? (
          <ChatThread
            key={mainConv.id}
            project={project}
            id={mainConv.id}
            archiveCount={archives.length}
            highlightMessageId={mainHighlightId}
            btwOpen={btw.open}
            onChanged={changed}
            onOpenMemory={() => setMemoryOpen(true)}
            onOpenArchive={() => {
              setArchiveConvId(null);
              setArchiveHighlightId(null);
              setArchiveOpen(true);
            }}
            onOpenBtw={(q) => btw.openPanel(q)}
            onToggleBtw={handleToggleBtw}
            onSelectSearchResult={handleSelectSearchResult}
          />
        ) : (
          <div className="p-4 text-sm text-text-muted">
            {mainError || "메인 타임라인을 불러오는 중…"}
          </div>
        )}
      </section>

      <BtwSidePanel project={project} btw={btw} />

      <MemoryModal
        open={memoryOpen}
        projectId={project.id}
        projectName={project.name}
        refreshTick={memoryRefreshTick}
        onClose={() => setMemoryOpen(false)}
      />

      <ArchiveDrawer
        open={archiveOpen}
        project={project}
        archives={archives}
        selectedId={archiveConvId}
        highlightMessageId={archiveHighlightId}
        onSelect={(id) => {
          setArchiveConvId(id);
          setArchiveHighlightId(null);
        }}
        onClose={handleCloseArchive}
      />
    </div>
  );
}
