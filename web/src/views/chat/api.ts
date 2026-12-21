import { deleteJson, getJson, postJson, putJson } from "../../api";
import type { AgentConf } from "../../types/config";
import type {
  BtwPromoteResponse,
  BtwSendResponse,
  ChatConversation,
  ChatSearchResponse,
  ChatThread,
  ProjectMemory,
  Upload,
} from "./types";

export async function getConversations(projectId: string, signal: AbortSignal): Promise<ChatConversation[]> {
  const { conversations } = await getJson<{ conversations: ChatConversation[] }>(
    `/api/chat/conversations?project=${encodeURIComponent(projectId)}`, signal,
  );
  return conversations;
}

export async function getMainConversation(projectId: string, signal: AbortSignal): Promise<ChatConversation> {
  const { conversation } = await getJson<{ conversation: ChatConversation }>(
    `/api/chat/main?project=${encodeURIComponent(projectId)}`, signal,
  );
  return conversation;
}

export const DEFAULT_CHAT_PAGE_LIMIT = 50;

export function getThread(
  id: string,
  signal: AbortSignal,
  opts?: { limit?: number; before?: number },
) {
  const q = new URLSearchParams({ id });
  if (typeof opts?.limit === "number" && Number.isInteger(opts.limit) && opts.limit > 0) {
    q.set("limit", String(opts.limit));
  }
  if (typeof opts?.before === "number" && Number.isInteger(opts.before) && opts.before > 0) {
    q.set("before", String(opts.before));
  }
  return getJson<ChatThread>(`/api/chat/messages?${q.toString()}`, signal);
}

export function chatStreamUrl(id: string, turn?: number | null): string {
  const base = `/api/chat/stream?id=${encodeURIComponent(id)}`;
  return typeof turn === "number" && Number.isInteger(turn) && turn > 0 ? `${base}&turn=${turn}` : base;
}

export function btwStreamUrl(threadId: string, messageId?: number | null): string {
  const base = `/api/chat/btw/stream?thread_id=${encodeURIComponent(threadId)}`;
  return typeof messageId === "number" && Number.isInteger(messageId) && messageId > 0
    ? `${base}&message_id=${messageId}`
    : base;
}

export const markRead = (id: string, upto: number) => postJson("/api/chat/read", { id, upto });
export const setConversationAgent = (id: string, project: string, agent: AgentConf | null) =>
  postJson<{ ok: boolean; id: string; conversation: ChatConversation }>("/api/chat/agent", { id, project, agent });
export const sendMessage = (id: string, text: string, files: Upload[]) =>
  postJson<{ ok: boolean; turn?: number }>("/api/chat/send", { id, text, files });
export const stopConversation = (id: string) => postJson("/api/chat/stop", { id });
export const resetConversation = (project: string, id?: string) =>
  postJson<{ ok: boolean; id: string; message_id: number; conversation: ChatConversation }>(
    "/api/chat/reset",
    id ? { project, id } : { project },
  );

export function getProjectMemory(projectId: string, signal?: AbortSignal): Promise<ProjectMemory> {
  return getJson<ProjectMemory>(`/api/chat/memory?project=${encodeURIComponent(projectId)}`, signal);
}

export function updateProjectMemory(project: string, content: string): Promise<ProjectMemory & { ok: boolean }> {
  return putJson<ProjectMemory & { ok: boolean }>("/api/chat/memory", { project, content });
}

export function searchChatMessages(
  projectId: string,
  query: string,
  limit = 30,
  signal?: AbortSignal,
): Promise<ChatSearchResponse> {
  const q = new URLSearchParams({
    project: projectId,
    q: query,
    limit: String(limit),
  });
  return getJson<ChatSearchResponse>(`/api/chat/search?${q.toString()}`, signal);
}

export function btwSend(
  project: string,
  text: string,
  threadId?: string | null,
  files?: Upload[],
): Promise<BtwSendResponse> {
  return postJson<BtwSendResponse>("/api/chat/btw/send", {
    project,
    text,
    ...(threadId ? { thread_id: threadId } : {}),
    ...(files?.length ? { files } : {}),
  });
}

export function btwStop(threadId: string): Promise<{ ok: boolean; thread_id: string }> {
  return postJson<{ ok: boolean; thread_id: string }>("/api/chat/btw/stop", { thread_id: threadId });
}

export function btwDelete(threadId: string): Promise<{ ok: boolean; thread_id: string }> {
  return deleteJson<{ ok: boolean; thread_id: string }>(
    `/api/chat/btw?thread_id=${encodeURIComponent(threadId)}`,
  );
}

export function btwPromote(params: {
  threadId: string;
  messageId: number;
  project: string;
  mode?: "append" | "replace";
}): Promise<BtwPromoteResponse> {
  return postJson<BtwPromoteResponse>("/api/chat/btw/promote", {
    thread_id: params.threadId,
    message_id: params.messageId,
    project: params.project,
    mode: params.mode ?? "append",
  });
}
