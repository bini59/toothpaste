import type { ProjectDraft } from "../../types";
import type { ChatAttachment, ChatBusy, ChatMessage } from "../chat/types";

export interface GlobalChatConversation {
  id: string;
  title: string;
  tool: string | null;
  draft: ProjectDraft | null;
  is_main?: boolean;
  running: boolean;
  created_at: string;
  updated_at: string;
  preview?: string;
}

export interface GlobalChatMessage {
  id: number;
  conversation_id: string;
  role: "user" | "assistant" | "reset";
  text: string | null;
  ts: string;
  agent: string | null;
  failed: boolean;
  finished_at: string | null;
  attachments?: ChatAttachment[];
}

export interface GlobalChatThread {
  chat: GlobalChatConversation;
  messages: GlobalChatMessage[];
  draft: ProjectDraft | null;
  busy: ChatBusy | null;
}

export interface ParsedProjectDraftBlock {
  rawJson: string;
  valid: boolean;
  draft: ProjectDraft | null;
  isLatest: boolean;
  error: string | null;
}

export type GlobalChatMobilePane = "chat" | "draft";

export function toChatMessage(m: GlobalChatMessage): ChatMessage {
  return {
    id: m.id,
    role: m.role,
    text: m.text,
    ts: m.ts,
    failed: m.failed,
    finished_at: m.finished_at,
    agent: m.agent,
    attachments: m.attachments ?? [],
  };
}
