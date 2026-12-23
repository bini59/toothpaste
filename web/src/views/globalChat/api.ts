import { getJson, postJson } from "../../api";
import type { ProjectDraft } from "../../types";
import type { Upload } from "../chat/types";
import type { GlobalChatConversation, GlobalChatThread } from "./types";

export async function getGlobalConversations(signal: AbortSignal): Promise<GlobalChatConversation[]> {
  const { conversations } = await getJson<{ conversations: GlobalChatConversation[] }>(
    "/api/global-chat/conversations",
    signal,
  );
  return conversations;
}

export function getGlobalMain(signal: AbortSignal): Promise<{
  chat: GlobalChatConversation;
  conversation: GlobalChatConversation;
  draft: ProjectDraft | null;
}> {
  return getJson("/api/global-chat/main", signal);
}

export function getGlobalMessages(id: string, signal: AbortSignal): Promise<GlobalChatThread> {
  return getJson<GlobalChatThread>(`/api/global-chat/messages?id=${encodeURIComponent(id)}`, signal);
}

export function globalChatStreamUrl(id: string, turn?: number | null): string {
  const base = `/api/global-chat/stream?id=${encodeURIComponent(id)}`;
  return typeof turn === "number" && Number.isInteger(turn) && turn > 0 ? `${base}&turn=${turn}` : base;
}

export function sendGlobalMessage(
  id: string,
  text: string,
  files: Upload[] = [],
): Promise<{
  ok: boolean;
  turn: number;
  chat_id: string;
  add_dirs_mode?: string;
}> {
  return postJson("/api/global-chat/send", files.length > 0 ? { id, text, files } : { id, text });
}

export function resetGlobalChat(
  id: string,
  reason?: string,
): Promise<{ ok: boolean; id: string; message_id: number; chat: GlobalChatConversation }> {
  return postJson("/api/global-chat/reset", reason ? { id, reason } : { id });
}

export function stopGlobalChat(id: string): Promise<{ ok: boolean; chat: GlobalChatConversation }> {
  return postJson("/api/global-chat/stop", { id });
}

export function renameGlobalChat(id: string, title: string): Promise<{ ok: boolean; chat: GlobalChatConversation }> {
  return postJson("/api/global-chat/rename", { id, title });
}

export function deleteGlobalChat(id: string): Promise<{ ok: boolean; id: string }> {
  return postJson("/api/global-chat/delete", { id });
}
