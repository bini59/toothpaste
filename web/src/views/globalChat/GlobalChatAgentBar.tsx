import { Bot, Settings as SettingsIcon } from "lucide-react";
import { useConfig } from "../settings/useConfig";
import { resolveEffectiveChatAgent } from "../chat/chatAgentHelpers";
import type { ChatConversation } from "../chat/types";

const EMPTY_CONVERSATION: ChatConversation = {
  id: "global",
  repo: "",
  project_id: null,
  title: "",
  tool: null,
  created_at: "",
  updated_at: "",
};

/** Displays the active global chat agent (global.agents.chat) with a shortcut to settings. */
export function GlobalChatAgentBar({ tool }: { tool: string | null }) {
  const { c: config } = useConfig();
  const label = (() => {
    if (!config) return tool || "불러오는 중…";
    const baseConversation = tool ? { ...EMPTY_CONVERSATION, tool } : EMPTY_CONVERSATION;
    const effective = resolveEffectiveChatAgent(baseConversation, config.config.global);
    const parts = [effective.tool, effective.model, effective.effort].filter(Boolean);
    return parts.join(" · ") || effective.tool;
  })();

  return (
    <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border bg-grey-50 px-3 py-1.5 text-xs text-text-muted">
      <div className="flex min-w-0 items-center gap-1.5">
        <Bot className="h-3.5 w-3.5 shrink-0" aria-hidden />
        <span className="font-medium text-text-main">대화 모델</span>
        <span className="truncate font-mono text-text-main">{label}</span>
        <span className="hidden sm:inline">· 전역 기본값 사용</span>
      </div>
      <a
        href="#settings/agents"
        className="inline-flex shrink-0 items-center gap-1 font-medium text-primary hover:text-primary-700 hover:underline"
      >
        <SettingsIcon className="h-3 w-3" aria-hidden />
        설정에서 변경
      </a>
    </div>
  );
}
