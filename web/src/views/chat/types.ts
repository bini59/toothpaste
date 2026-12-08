export interface ChatConversation {
  id: string;
  repo: string;
  project_id: string | null;
  title: string;
  tool: string | null;
  created_at: string;
  updated_at: string;
  running?: number;
  unread?: number;
  /** the last assistant message seen (chat_conversations.read_id) */
  read_id?: number | null;
  preview?: string;
  session?: string | null;
}

export interface ChatMessage {
  id: number;
  role: "user" | "assistant" | "compaction";
  text: string | null; // null = the turn is still running
  ts: string;
  failed: boolean;
  finished_at: string | null;
  agent: string | null;
  attachments: ChatAttachment[];
}
export interface ChatAttachment {
  name: string;
  size: number;
  type: string;
  image: boolean;
  url: string;
}
export type ChatToolStatus = "running" | "completed" | "failed";

export interface ChatStreamTool {
  id: string;
  name: string;
  status: ChatToolStatus;
  summary: string;
}

export type ChatStreamPhase = "thinking" | "working" | "compacting" | "error";

export interface ChatStreamStatus {
  phase: ChatStreamPhase;
  detail: string;
}

export type ChatStreamConnection = "idle" | "connecting" | "live" | "reconnecting" | "fallback";

export interface ChatBusy {
  since: string;
  log: string;
  turn?: number;
  text?: string;
  tools?: ChatStreamTool[];
}

export interface ChatThread {
  conversation: ChatConversation;
  messages: ChatMessage[];
  busy: ChatBusy | null;
}

export interface ChatLiveTurn {
  turn: number | null;
  role: "assistant" | "compaction" | null;
  agent: string | null;
  since: string | null;
  text: string;
  tools: ChatStreamTool[];
  log: string;
  status: ChatStreamStatus | null;
  connection: ChatStreamConnection;
  retryCount: number;
}

export interface ChatStreamReadyEvent {
  conversation_id: string;
  turn: number | null;
  role: "assistant" | "compaction" | null;
  agent: string | null;
  running: boolean;
  since: string | null;
  text: string;
  tools: ChatStreamTool[];
  log: string;
}

export interface ChatStreamDeltaEvent {
  turn: number;
  text: string;
}

export interface ChatStreamToolEvent extends ChatStreamTool {
  turn: number;
}

export interface ChatStreamStatusEvent extends ChatStreamStatus {
  turn: number;
}

export interface ChatStreamLogEvent {
  turn: number;
  text: string;
}

export interface ChatStreamDoneEvent {
  conversation_id: string;
  turn: number | null;
  status: "completed" | "failed" | "stopped" | "deleted" | "idle";
  failed: boolean;
  message: ChatMessage | null;
}

export type Upload = { name: string; data: string };
export type Draft = { text: string; attachments: number };
