import type { AgentConf, AgentModel, GlobalConf } from "../../types/config";
import type { ChatConversation, ChatEffectiveAgent } from "./types";

const FALLBACK_TOOLS = ["claude", "codex", "agy"] as const;

const FALLBACK_EFFORTS: Record<string, string[]> = {
  codex: ["low", "medium", "high", "xhigh", "max", "ultra"],
  claude: ["low", "medium", "high", "xhigh", "max"],
  agy: ["low", "medium", "high", "xhigh", "max"],
};

function cleanAgentConf(conf: AgentConf): AgentConf {
  const out: AgentConf = {};
  if (conf.tool) out.tool = conf.tool;
  if (conf.model) out.model = conf.model;
  if (conf.effort) out.effort = conf.effort;
  if (conf.ultracode && conf.tool === "claude") out.ultracode = true;
  return out;
}

/** Return the list of provider tools to show in the chat selector. */
export function chatAgentTools(configuredTools?: string[] | null): string[] {
  return configuredTools?.length ? configuredTools : [...FALLBACK_TOOLS];
}

/** Resolve the active provider/model/effort for a conversation, falling back to global.agents.chat -> global.agent. */
export function resolveEffectiveChatAgent(
  conversation: Pick<ChatConversation, "agent" | "effective_agent" | "tool">,
  globalConfig?: Pick<GlobalConf, "agent" | "agents"> | null,
): ChatEffectiveAgent {
  if (conversation.effective_agent?.tool) {
    return {
      tool: conversation.effective_agent.tool,
      model: conversation.effective_agent.model ?? null,
      effort: conversation.effective_agent.effort ?? null,
      ultracode: Boolean(conversation.effective_agent.ultracode) && conversation.effective_agent.tool === "claude",
    };
  }
  const override = conversation.agent;
  const chatDefault = globalConfig?.agents?.chat;
  const selected = override && hasAgentValues(override) ? override : chatDefault;
  const tool = selected?.tool || chatDefault?.tool || globalConfig?.agent || conversation.tool || "claude";
  return {
    tool,
    model: selected?.model || null,
    effort: selected?.effort || null,
    ultracode: Boolean(selected?.ultracode) && tool === "claude",
  };
}

function hasAgentValues(conf: AgentConf | null | undefined): boolean {
  if (!conf) return false;
  return Boolean(conf.tool || conf.model || conf.effort || conf.ultracode);
}

/** Whether the conversation currently has a per-conversation agent override instead of following global.agents.chat. */
export function hasConversationAgentOverride(conversation: Pick<ChatConversation, "agent">): boolean {
  return hasAgentValues(conversation.agent);
}

/** Compute effort choices for the selected tool and model, respecting pinned default_effort on Antigravity models. */
export function availableChatEfforts(
  tool: string,
  model: string | null,
  models: AgentModel[],
  configEfforts?: Record<string, string[]> | null,
): { efforts: string[]; pinnedEffort: string | null } {
  const listed = model ? models.find((m) => m.id === model) : undefined;
  if (tool === "agy" && listed?.default_effort) {
    return { efforts: [], pinnedEffort: listed.default_effort };
  }
  const efforts = listed?.efforts?.length ? listed.efforts : (configEfforts?.[tool] ?? FALLBACK_EFFORTS[tool] ?? []);
  return { efforts, pinnedEffort: null };
}

/** Build the per-conversation agent override payload when switching provider (clears model/effort/ultracode). */
export function buildChatAgentToolChange(nextTool: string): AgentConf {
  return { tool: nextTool };
}

/** Build the per-conversation agent override payload when switching model within the current provider. */
export function buildChatAgentModelChange(
  current: ChatEffectiveAgent,
  nextModel: string,
  models: AgentModel[],
  configEfforts?: Record<string, string[]> | null,
): AgentConf {
  const trimmed = nextModel.trim() || null;
  const { efforts, pinnedEffort } = availableChatEfforts(current.tool, trimmed, models, configEfforts);
  const keepEffort = Boolean(current.effort && !pinnedEffort && efforts.includes(current.effort));
  return cleanAgentConf({
    tool: current.tool,
    model: trimmed,
    effort: keepEffort ? current.effort : null,
    ultracode: current.tool === "claude" && current.ultracode ? true : null,
  });
}

/** Build the per-conversation agent override payload when switching reasoning effort within the current provider/model. */
export function buildChatAgentEffortChange(current: ChatEffectiveAgent, nextEffort: string): AgentConf {
  return cleanAgentConf({
    tool: current.tool,
    model: current.model,
    effort: nextEffort || null,
    ultracode: current.tool === "claude" && current.ultracode ? true : null,
  });
}
