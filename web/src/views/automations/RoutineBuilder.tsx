import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ArrowLeft, Bot, CheckCircle2, ChevronDown, ChevronRight, Play, RotateCcw, Send, Sparkles, Square, Undo2,
} from "lucide-react";
import Markdown from "react-markdown";
import remarkBreaks from "remark-breaks";
import remarkGfm from "remark-gfm";
import {
  applyRoutineBuilder, createRoutine, createRoutineBuilder, fetchRoutineBuilderMessages,
  fetchRoutineDetail, runRoutineNow, sendRoutineBuilderMessage, stopRoutineBuilder, updateRoutine,
} from "../../api";
import { routineHref, routineRunHref } from "../../app/navigation";
import { invalidateRoutineQueries, queryErrorMessage, queryKeys, withTimeout } from "../../app/query";
import { streamPollingInterval, useStreamConnected } from "../../app/stream";
import { Select } from "../../components/Select";
import { md } from "../../components/markdown";
import { ago } from "../../lib";
import type { Project, RoutineBuilderMessage, RoutineDraft, RoutineRun } from "../../types";
import { Badge, Button, Card, Input, cn } from "../../ui";
import { useAgentModels } from "../settings/useConfig";
import {
  AGENT_EFFORTS_BY_TOOL, AGENT_TOOLS, BUILDER_CREATE_EXAMPLES, BUILDER_EDIT_EXAMPLES, DRAFT_FIELD_LABELS,
  SCHEDULE_PRESET_LABELS, applyAiDraftUpdate, buildRoutinePayload, diffFormStates, draftToFormState,
  emptyRoutineFormState, formatSchedulePreview, parseBuilderMessageText, routineToDraftSnapshot, routineToFormState,
  type DraftFieldKey, type IntervalUnit, type RoutineDraftFormState,
} from "./builderHelpers";
import { NOTIFY_MODE_INFO, WEEKDAY_LABELS } from "./format";

type BuilderMode = "chat" | "direct";
type MobilePane = "chat" | "draft";

const INTERVAL_QUICK_PRESETS: { label: string; value: string; unit: IntervalUnit }[] = [
  { label: "15분", value: "15", unit: "min" },
  { label: "30분", value: "30", unit: "min" },
  { label: "1시간", value: "1", unit: "hour" },
  { label: "6시간", value: "6", unit: "hour" },
  { label: "24시간", value: "24", unit: "hour" },
];

function storageKey(mode: "create" | "edit", routineId?: string): string {
  return mode === "edit" && routineId ? `tp.routineBuilderChat.edit.${routineId}` : "tp.routineBuilderChat.create";
}

function readStoredChatId(key: string): string | null {
  if (typeof sessionStorage === "undefined") return null;
  try {
    return sessionStorage.getItem(key) || null;
  } catch {
    return null;
  }
}

function writeStoredChatId(key: string, chatId: string | null) {
  if (typeof sessionStorage === "undefined") return;
  try {
    if (chatId) sessionStorage.setItem(key, chatId);
    else sessionStorage.removeItem(key);
  } catch {
    // ignore storage quota / privacy mode errors
  }
}

function ElapsedSeconds({ since }: { since: string }) {
  const [, tick] = useState(0);
  useEffect(() => {
    const iv = setInterval(() => tick((n) => n + 1), 1000);
    return () => clearInterval(iv);
  }, []);
  const s = Math.max(0, Math.floor((Date.now() - new Date(since).getTime()) / 1000));
  return <span className="tabular-nums">{s < 60 ? `${s}초` : `${Math.floor(s / 60)}분 ${s % 60}초`} 경과</span>;
}

export function RoutineBuilder({
  mode,
  routineId,
  projects,
}: {
  mode: "create" | "edit";
  routineId?: string;
  projects: Project[] | null;
}) {
  const queryClient = useQueryClient();
  const streamConnected = useStreamConnected();
  const storeKey = storageKey(mode, routineId);

  const [builderMode, setBuilderMode] = useState<BuilderMode>("chat");
  const [mobilePane, setMobilePane] = useState<MobilePane>("chat");
  const [chatId, setChatId] = useState<string | null>(() => readStoredChatId(storeKey));
  const [form, setForm] = useState<RoutineDraftFormState>(() => emptyRoutineFormState());
  const [prevFormBeforeAi, setPrevFormBeforeAi] = useState<RoutineDraftFormState | null>(null);
  const [changedFields, setChangedFields] = useState<DraftFieldKey[]>([]);
  const [aiNotice, setAiNotice] = useState("");
  const [hasUnreadDraftUpdate, setHasUnreadDraftUpdate] = useState(false);

  const [inputText, setInputText] = useState("");
  const [sendingText, setSendingText] = useState<string | null>(null);
  const [stoppingChat, setStoppingChat] = useState(false);
  const [chatError, setChatError] = useState("");

  const [agentOpen, setAgentOpen] = useState(false);
  const [customModelTyping, setCustomModelTyping] = useState(false);
  const [submitting, setSubmitting] = useState<"save" | "run" | null>(null);
  const [saveError, setSaveError] = useState("");
  const [validationError, setValidationError] = useState("");

  const hydratedRoutineRef = useRef<string | null>(null);
  const lastAppliedDraftRef = useRef<RoutineDraft | null>(null);
  const formRef = useRef(form);
  formRef.current = form;
  const messagesEndRef = useRef<HTMLDivElement>(null);

  const routineQuery = useQuery({
    queryKey: queryKeys.routineDetail(routineId ?? ""),
    enabled: mode === "edit" && Boolean(routineId),
    queryFn: ({ signal }) => withTimeout((s) => fetchRoutineDetail(routineId!, 10, s), signal),
  });

  const routine = routineQuery.data?.routine;
  const routineLoadError = routineQuery.error ? queryErrorMessage(routineQuery.error) : "";

  useEffect(() => {
    if (mode !== "edit" || !routine) return;
    if (hydratedRoutineRef.current === routine.id) return;
    hydratedRoutineRef.current = routine.id;
    const initial = routineToFormState(routine);
    formRef.current = initial;
    setForm(initial);
    setAgentOpen(Boolean(routine.agent));
    lastAppliedDraftRef.current = routineToDraftSnapshot(routine);
  }, [mode, routine]);

  const messagesQuery = useQuery({
    queryKey: queryKeys.routineBuilderMessages(chatId ?? ""),
    enabled: Boolean(chatId),
    queryFn: ({ signal }) => withTimeout((s) => fetchRoutineBuilderMessages(chatId!, s), signal),
    refetchInterval: (q) => {
      const d = q.state.data;
      if (sendingText !== null || d?.busy || d?.chat.running) return 2_500;
      return streamPollingInterval(streamConnected, 15_000);
    },
  });

  useEffect(() => {
    if (!messagesQuery.error || !chatId) return;
    const msg = queryErrorMessage(messagesQuery.error);
    if (msg.includes("찾을 수 없") || msg.includes("404")) {
      setChatId(null);
      writeStoredChatId(storeKey, null);
    }
  }, [messagesQuery.error, chatId, storeKey]);

  const chatData = messagesQuery.data;
  const messages = chatData?.messages ?? [];
  const serverDraft = chatData?.draft ?? null;
  const isChatBusy = sendingText !== null || Boolean(chatData?.busy) || Boolean(chatData?.chat.running);

  // Discard stale edit chat from sessionStorage if the routine was updated elsewhere afterwards.
  useEffect(() => {
    if (mode !== "edit" || !routine || !chatData?.chat || !chatId) return;
    if (chatData.chat.routine_id !== routine.id || chatData.chat.updated_at < routine.updated_at) {
      setChatId(null);
      writeStoredChatId(storeKey, null);
    }
  }, [mode, routine, chatData?.chat, chatId, storeKey]);

  useEffect(() => {
    if (!serverDraft) return;
    if (mode === "edit") {
      if (!routine || hydratedRoutineRef.current !== routine.id) return;
      if (chatData?.chat && (chatData.chat.routine_id !== routine.id || chatData.chat.updated_at < routine.updated_at)) {
        return;
      }
    }
    const hasAssistantSuccess = messages.some((m) => m.role === "assistant" && m.text !== null && !m.failed);
    if (!hasAssistantSuccess) return;

    if (lastAppliedDraftRef.current && JSON.stringify(serverDraft) === JSON.stringify(lastAppliedDraftRef.current)) {
      return;
    }
    const prevDraft = lastAppliedDraftRef.current;
    lastAppliedDraftRef.current = serverDraft;

    const current = formRef.current;
    const next = applyAiDraftUpdate(current, serverDraft, prevDraft);
    const diff = diffFormStates(current, next);
    if (diff.length > 0) {
      setPrevFormBeforeAi(current);
      setForm(next);
      setChangedFields(diff);
      setAiNotice(`AI가 ${diff.map((k) => DRAFT_FIELD_LABELS[k]).join(", ")} 항목을 초안에 반영했어요.`);
      setValidationError("");
      if (next.agentTool || next.agentModel || next.agentEffort || next.agentUltracode) {
        setAgentOpen(true);
      }
      if (mobilePane === "chat") {
        setHasUnreadDraftUpdate(true);
      }
    }
  }, [serverDraft, messages, mode, routine, chatData?.chat, mobilePane]);

  const lastMessageText = messages.at(-1)?.text ?? null;
  useEffect(() => {
    messagesEndRef.current?.scrollIntoView({ block: "end" });
  }, [messages.length, lastMessageText, sendingText]);

  const { models: agentModels, loading: modelsLoading, error: modelsError } = useAgentModels(agentOpen);

  const repoOptions = useMemo(() => {
    const list = projects ?? [];
    const scoped = form.projectId ? list.filter((p) => p.id === form.projectId) : list;
    const names = new Set<string>();
    for (const p of scoped) {
      for (const r of p.repos) names.add(r.name);
    }
    if (form.repo && !names.has(form.repo)) names.add(form.repo);
    return [...names].sort((a, b) => a.localeCompare(b));
  }, [projects, form.projectId, form.repo]);

  const schedulePreview = useMemo(() => formatSchedulePreview(form.schedule), [form.schedule]);

  const updateField = <K extends keyof RoutineDraftFormState>(
    key: K,
    value: RoutineDraftFormState[K],
    diffKey?: DraftFieldKey,
  ) => {
    setForm((cur) => ({ ...cur, [key]: value }));
    if (diffKey) {
      setChangedFields((cur) => (cur.includes(diffKey) ? cur.filter((item) => item !== diffKey) : cur));
    }
    setValidationError("");
  };

  const updateScheduleField = <K extends keyof RoutineDraftFormState["schedule"]>(
    key: K,
    value: RoutineDraftFormState["schedule"][K],
  ) => {
    setForm((cur) => ({ ...cur, schedule: { ...cur.schedule, [key]: value } }));
    setChangedFields((cur) => (cur.includes("schedule") ? cur.filter((item) => item !== "schedule") : cur));
    setValidationError("");
  };

  const handleProjectChange = (nextProjectId: string) => {
    setForm((cur) => {
      let nextRepo = cur.repo;
      if (nextProjectId && nextRepo) {
        const proj = projects?.find((p) => p.id === nextProjectId);
        if (proj && !proj.repos.some((r) => r.name === nextRepo)) {
          nextRepo = "";
        }
      }
      return { ...cur, projectId: nextProjectId, repo: nextRepo };
    });
    setChangedFields((cur) => cur.filter((item) => item !== "project" && item !== "repo"));
    setValidationError("");
  };

  const toggleDay = (day: number) => {
    setForm((cur) => {
      const exists = cur.schedule.days.includes(day);
      const nextDays = exists
        ? (cur.schedule.days.length <= 1 ? cur.schedule.days : cur.schedule.days.filter((d) => d !== day))
        : [...cur.schedule.days, day].sort((a, b) => a - b);
      return { ...cur, schedule: { ...cur.schedule, days: nextDays } };
    });
    setChangedFields((cur) => cur.filter((item) => item !== "schedule"));
    setValidationError("");
  };

  const handleApplyBlockDraft = (draft: Partial<RoutineDraft>) => {
    const current = formRef.current;
    const next = draftToFormState(draft, current);
    const diff = diffFormStates(current, next);
    setPrevFormBeforeAi(current);
    setForm(next);
    setChangedFields(diff);
    setAiNotice(
      diff.length > 0
        ? `선택한 초안에서 ${diff.map((k) => DRAFT_FIELD_LABELS[k]).join(", ")} 항목을 반영했어요.`
        : "선택한 초안과 현재 편집 내용이 같아요.",
    );
    setValidationError("");
    if (next.agentTool || next.agentModel || next.agentEffort || next.agentUltracode) {
      setAgentOpen(true);
    }
    setMobilePane("draft");
    setHasUnreadDraftUpdate(false);
  };

  const handleUndoAi = () => {
    if (!prevFormBeforeAi) return;
    setForm(prevFormBeforeAi);
    setPrevFormBeforeAi(null);
    setChangedFields([]);
    setAiNotice("");
  };

  const handleSend = async (rawText?: string) => {
    const clean = (rawText ?? inputText).trim();
    if (!clean || isChatBusy) return;
    setChatError("");
    if (!rawText) setInputText("");
    setSendingText(clean);

    try {
      let activeChatId = chatId;
      if (!activeChatId) {
        const created = await createRoutineBuilder(mode === "edit" ? routineId : null);
        activeChatId = created.id;
        setChatId(activeChatId);
        writeStoredChatId(storeKey, activeChatId);
      }
      await sendRoutineBuilderMessage(activeChatId, clean);
      await queryClient.invalidateQueries({ queryKey: queryKeys.routineBuilderMessages(activeChatId) });
    } catch (e) {
      setChatError(queryErrorMessage(e));
      if (!rawText) setInputText((cur) => (cur ? `${clean}\n${cur}` : clean));
    } finally {
      setSendingText(null);
    }
  };

  const handleStopChat = async () => {
    if (!chatId || stoppingChat) return;
    setStoppingChat(true);
    setChatError("");
    try {
      await stopRoutineBuilder(chatId);
      await queryClient.invalidateQueries({ queryKey: queryKeys.routineBuilderMessages(chatId) });
    } catch (e) {
      setChatError(queryErrorMessage(e));
    } finally {
      setStoppingChat(false);
    }
  };

  const handleResetChat = () => {
    if (isChatBusy) return;
    setChatId(null);
    writeStoredChatId(storeKey, null);
    setChatError("");
    lastAppliedDraftRef.current = mode === "edit" && routine ? routineToDraftSnapshot(routine) : null;
  };

  const handleSave = async (runNow: boolean) => {
    if (submitting) return;
    const built = buildRoutinePayload(form);
    if (!built.ok) {
      setValidationError(built.error);
      setMobilePane("draft");
      return;
    }

    setValidationError("");
    setSaveError("");
    setSubmitting(runNow ? "run" : "save");

    try {
      let savedRoutineId = routineId ?? "";
      let createdRun: RoutineRun | null | undefined = null;

      if (chatId) {
        const res = await applyRoutineBuilder(chatId, built.payload, runNow);
        savedRoutineId = res.routine.id;
        createdRun = res.run;
      } else if (mode === "create") {
        const res = await createRoutine({ ...built.payload, run_now: runNow });
        savedRoutineId = res.routine.id;
        createdRun = res.run ?? null;
      } else {
        const res = await updateRoutine({ id: routineId!, ...built.payload });
        savedRoutineId = res.routine.id;
        if (runNow) {
          try {
            const runRes = await runRoutineNow(savedRoutineId);
            createdRun = runRes.run;
          } catch (runErr) {
            await invalidateRoutineQueries(queryClient);
            setSaveError(`수정은 저장되었지만 바로 실행하지 못했어요: ${queryErrorMessage(runErr)}`);
            setSubmitting(null);
            return;
          }
        }
      }

      writeStoredChatId(storeKey, null);
      await invalidateRoutineQueries(queryClient);
      location.hash = runNow && createdRun ? routineRunHref(savedRoutineId, createdRun.id) : routineHref(savedRoutineId);
    } catch (e) {
      await invalidateRoutineQueries(queryClient);
      setSaveError(queryErrorMessage(e));
      setSubmitting(null);
    }
  };

  if (mode === "edit" && routineQuery.isLoading && !routine) {
    return <p role="status" className="text-sm text-text-muted">수정할 자동화 정보를 불러오는 중…</p>;
  }

  if (mode === "edit" && (routineLoadError || !routine)) {
    return (
      <Card className="space-y-3 p-5">
        <p role="alert" className="text-sm text-danger-700">
          {routineLoadError || "자동화를 찾지 못했어요."}
        </p>
        <a href="#automations" className="ui-button ui-button-sm ui-button-secondary">
          <ArrowLeft className="h-4 w-4" aria-hidden />
          내 자동화로 돌아가기
        </a>
      </Card>
    );
  }

  const backHref = mode === "edit" && routineId ? routineHref(routineId) : "#automations";
  const backLabel = mode === "edit" ? "루틴 상세로 돌아가기" : "내 자동화 목록";
  const pageTitle = mode === "edit" ? `${routine?.name ?? ""} · AI와 수정하기` : "새 자동화 만들기";
  const examples = mode === "edit" ? BUILDER_EDIT_EXAMPLES : BUILDER_CREATE_EXAMPLES;

  const toolKey = form.agentTool || "codex";
  const listedModels = agentModels?.[toolKey] ?? [];
  const selectedModelMeta = listedModels.find((m) => m.id === form.agentModel);
  const effortOptions = selectedModelMeta?.efforts?.length
    ? selectedModelMeta.efforts
    : (AGENT_EFFORTS_BY_TOOL[toolKey] ?? AGENT_EFFORTS_BY_TOOL.codex);
  const showCustomModelInput = Boolean(
    form.agentTool !== "agy" && (customModelTyping || (!modelsLoading && Boolean(form.agentModel) && !selectedModelMeta)),
  );

  const isHighlighted = (key: DraftFieldKey) => changedFields.includes(key);
  const fieldWrap = (key: DraftFieldKey) =>
    isHighlighted(key) ? "rounded-lg border border-primary-300 bg-primary-50 p-2.5 transition-colors" : "";

  const draftPanelStatus = changedFields.length > 0
    ? { label: "AI 반영됨", status: "info" as const }
    : mode === "edit"
      ? { label: "저장된 설정", status: "draft" as const }
      : { label: "직접 작성", status: "draft" as const };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <a href={backHref} className="inline-flex items-center gap-1 text-xs font-medium text-text-muted hover:text-primary">
            <ArrowLeft className="h-3.5 w-3.5" aria-hidden />
            {backLabel}
          </a>
          <h2 className="mt-1 text-lg font-bold text-text-main sm:text-xl">{pageTitle}</h2>
          <p className="text-xs text-text-muted">
            {mode === "edit"
              ? "현재 설정이 초안에 로드되어 있어요. AI와 대화하거나 오른쪽 폼에서 바로 수정한 뒤 저장하세요."
              : "AI와 대화하며 스케줄과 프롬프트를 설계하거나, 직접 입력으로 전환해 바로 등록할 수 있어요."}
          </p>
        </div>

        <div className="flex items-center gap-1.5" role="group" aria-label="작성 방식 선택">
          <Button
            size="sm"
            variant={builderMode === "chat" ? "primary" : "secondary"}
            onClick={() => setBuilderMode("chat")}
          >
            <Sparkles className="h-3.5 w-3.5" aria-hidden />
            AI와 대화
          </Button>
          <Button
            size="sm"
            variant={builderMode === "direct" ? "primary" : "secondary"}
            onClick={() => setBuilderMode("direct")}
          >
            직접 입력
          </Button>
        </div>
      </div>

      {builderMode === "chat" && (
        <div className="grid grid-cols-2 gap-2 lg:hidden" role="tablist" aria-label="빌더 패널 전환">
          <Button
            size="sm"
            variant={mobilePane === "chat" ? "primary" : "secondary"}
            onClick={() => setMobilePane("chat")}
            className="w-full"
          >
            대화
            {isChatBusy && <Badge status="info">작성 중</Badge>}
          </Button>
          <Button
            size="sm"
            variant={mobilePane === "draft" ? "primary" : "secondary"}
            onClick={() => {
              setMobilePane("draft");
              setHasUnreadDraftUpdate(false);
            }}
            className="w-full"
          >
            설정 초안
            {hasUnreadDraftUpdate && <Badge status="info">변경됨</Badge>}
          </Button>
        </div>
      )}

      <div
        className={cn(
          builderMode === "chat"
            ? "grid grid-cols-1 items-start gap-5 lg:grid-cols-12"
            : "mx-auto max-w-4xl",
        )}
      >
        {builderMode === "chat" && (
          <Card
            className={cn(
              "flex-col overflow-hidden lg:col-span-5 lg:h-[46rem]",
              mobilePane === "draft" ? "hidden lg:flex" : "flex h-[38rem]",
            )}
          >
            <div className="flex items-center justify-between gap-2 border-b border-border bg-grey-50 px-4 py-3">
              <div className="flex items-center gap-2">
                <Sparkles className="h-4 w-4 text-primary" aria-hidden />
                <span className="text-sm font-bold text-text-main">AI 자동화 빌더</span>
                {isChatBusy && <Badge status="info">응답 중</Badge>}
              </div>
              {messages.length > 0 && !isChatBusy && (
                <Button size="sm" variant="secondary" onClick={handleResetChat}>
                  <RotateCcw className="h-3.5 w-3.5" aria-hidden />
                  새 대화
                </Button>
              )}
            </div>

            <div className="min-h-0 flex-1 space-y-3 overflow-y-auto p-4 text-sm">
              {messages.length === 0 && sendingText === null ? (
                <div className="space-y-4">
                  <div className="rounded-lg border border-border bg-grey-50 p-3 text-xs leading-relaxed text-text-muted">
                    {mode === "edit"
                      ? "이 자동화의 현재 설정이 AI 컨텍스트에 포함되어 있어요. 바꾸고 싶은 주기, 알림 조건, 작업 내용을 자연어로 말해 주세요."
                      : "어떤 주기마다 무엇을 점검하거나 요약할지 편하게 설명해 주세요. AI가 오른쪽 설정 초안을 채워 드립니다."}
                  </div>

                  <div className="space-y-2">
                    <div className="text-xs font-semibold text-text-main">예시 프롬프트</div>
                    <div className="flex flex-col gap-2">
                      {examples.map((example) => (
                        <button
                          key={example}
                          type="button"
                          disabled={isChatBusy}
                          onClick={() => void handleSend(example)}
                          className="cursor-pointer rounded-lg border border-border bg-surface px-3 py-2 text-left text-xs font-medium text-text-main transition-colors hover:border-primary-300 hover:bg-primary-50 disabled:cursor-not-allowed disabled:opacity-50"
                        >
                          {example}
                        </button>
                      ))}
                    </div>
                  </div>
                </div>
              ) : (
                <>
                  {messages.map((m) => (
                    <BuilderMessageItem
                      key={m.id}
                      message={m}
                      busyLog={chatData?.busy?.log}
                      onApplyDraft={handleApplyBlockDraft}
                    />
                  ))}
                  {sendingText !== null && !chatData?.busy && (
                    <div className="flex justify-end">
                      <div className="max-w-[85%] rounded-lg bg-primary-50 px-3 py-2 text-text-main">
                        <div data-md className="break-words [&>:first-child]:mt-0 [&>:last-child]:mb-0">
                          <Markdown remarkPlugins={[remarkGfm, remarkBreaks]} components={md}>{sendingText}</Markdown>
                        </div>
                      </div>
                    </div>
                  )}
                </>
              )}
              <div ref={messagesEndRef} />
            </div>

            <div className="border-t border-border bg-surface p-3">
              {chatError && <p role="alert" className="mb-2 text-xs text-danger-700">{chatError}</p>}
              <div className="flex items-end gap-2">
                <textarea
                  aria-label="자동화 빌더 메시지"
                  rows={2}
                  value={inputText}
                  disabled={isChatBusy}
                  placeholder={mode === "edit" ? "어떻게 수정할까요? (Enter 전송 · Shift+Enter 줄바꿈)" : "원하는 자동화를 설명하세요 (Enter 전송 · Shift+Enter 줄바꿈)"}
                  onChange={(e) => setInputText(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing && e.keyCode !== 229) {
                      e.preventDefault();
                      void handleSend();
                    }
                  }}
                  className="ui-field min-h-10 flex-1 resize-none py-2 text-sm disabled:cursor-not-allowed disabled:opacity-60"
                />
                {isChatBusy ? (
                  <Button
                    variant="secondary"
                    onClick={() => void handleStopChat()}
                    loading={stoppingChat}
                    disabled={!chatId}
                    className="shrink-0 text-danger-700"
                  >
                    <Square className="h-3.5 w-3.5" aria-hidden />
                    멈추기
                  </Button>
                ) : (
                  <Button
                    onClick={() => void handleSend()}
                    disabled={!inputText.trim()}
                    className="shrink-0"
                  >
                    <Send className="h-3.5 w-3.5" aria-hidden />
                    보내기
                  </Button>
                )}
              </div>
            </div>
          </Card>
        )}

        <Card
          className={cn(
            "p-4 sm:p-6",
            builderMode === "chat" && "lg:col-span-7",
            builderMode === "chat" && mobilePane === "chat" && "hidden lg:block",
          )}
        >
          <div className="space-y-5">
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-3">
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="text-base font-bold text-text-main">루틴 설정 초안</h3>
                <Badge status={draftPanelStatus.status}>{draftPanelStatus.label}</Badge>
              </div>
              <label className="inline-flex cursor-pointer items-center gap-2 text-xs font-medium text-text-main">
                <input
                  type="checkbox"
                  className="h-4 w-4 accent-primary"
                  checked={form.enabled}
                  onChange={(e) => updateField("enabled", e.target.checked, "enabled")}
                />
                활성화
              </label>
            </div>

            {aiNotice && (
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-primary-200 bg-primary-50 px-3 py-2 text-xs text-primary-900">
                <div className="flex items-center gap-2 font-medium">
                  <CheckCircle2 className="h-4 w-4 shrink-0 text-primary" aria-hidden />
                  <span>{aiNotice}</span>
                </div>
                <div className="flex items-center gap-2">
                  {prevFormBeforeAi && (
                    <Button size="sm" variant="secondary" onClick={handleUndoAi}>
                      <Undo2 className="h-3.5 w-3.5" aria-hidden />
                      이전 값으로 되돌리기
                    </Button>
                  )}
                  <Button size="sm" variant="secondary" onClick={() => setAiNotice("")}>
                    확인
                  </Button>
                </div>
              </div>
            )}

            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <div className={fieldWrap("name")}>
                <FieldLabel htmlFor="builder-name" label="이름" required highlighted={isHighlighted("name")} />
                <Input
                  id="builder-name"
                  value={form.name}
                  maxLength={120}
                  placeholder="예: 매일 오전 오픈 PR 요약"
                  onChange={(e) => updateField("name", e.target.value, "name")}
                />
              </div>
              <div className={fieldWrap("description")}>
                <FieldLabel htmlFor="builder-description" label="설명" highlighted={isHighlighted("description")} />
                <Input
                  id="builder-description"
                  value={form.description}
                  maxLength={2000}
                  placeholder="무엇을 점검하고 보고하는 루틴인지 간단히 적어 주세요"
                  onChange={(e) => updateField("description", e.target.value, "description")}
                />
              </div>
            </div>

            <div className={cn("space-y-3 rounded-lg border p-3 sm:p-4", isHighlighted("schedule") ? "border-primary-300 bg-primary-50" : "border-border bg-grey-50")}>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <span className="text-xs font-semibold text-text-main">실행 스케줄</span>
                  {isHighlighted("schedule") && <Badge status="info">AI 변경</Badge>}
                </div>
                <span className="text-xs text-text-muted">프리셋을 고른 뒤 세부 시간을 조정하세요</span>
              </div>

              <div className="flex flex-wrap gap-1.5" role="group" aria-label="스케줄 프리셋">
                {(["interval", "daily", "weekly", "cron"] as const).map((kind) => (
                  <Button
                    key={kind}
                    size="sm"
                    variant={form.schedule.kind === kind ? "primary" : "secondary"}
                    onClick={() => updateScheduleField("kind", kind)}
                  >
                    {SCHEDULE_PRESET_LABELS[kind]}
                  </Button>
                ))}
              </div>

              {form.schedule.kind === "interval" && (
                <div className="space-y-2">
                  <div className="flex flex-wrap items-center gap-2">
                    <label htmlFor="builder-interval-value" className="text-xs font-medium text-text-muted">간격</label>
                    <Input
                      id="builder-interval-value"
                      type="number"
                      min={1}
                      max={form.schedule.intervalUnit === "hour" ? 8760 : 525600}
                      value={form.schedule.intervalValue}
                      onChange={(e) => updateScheduleField("intervalValue", e.target.value)}
                      className="w-24"
                    />
                    <Select
                      aria-label="간격 단위"
                      value={form.schedule.intervalUnit}
                      onChange={(e) => updateScheduleField("intervalUnit", e.target.value as IntervalUnit)}
                      className="w-28"
                    >
                      <option value="min">분마다</option>
                      <option value="hour">시간마다</option>
                    </Select>
                    <div className="flex flex-wrap gap-1.5">
                      {INTERVAL_QUICK_PRESETS.map((p) => {
                        const active = form.schedule.intervalUnit === p.unit && form.schedule.intervalValue === p.value;
                        return (
                          <Button
                            key={p.label}
                            size="sm"
                            variant={active ? "primary" : "secondary"}
                            onClick={() => {
                              setForm((cur) => ({
                                ...cur,
                                schedule: { ...cur.schedule, intervalValue: p.value, intervalUnit: p.unit },
                              }));
                              setChangedFields((cur) => cur.filter((item) => item !== "schedule"));
                              setValidationError("");
                            }}
                          >
                            {p.label}
                          </Button>
                        );
                      })}
                    </div>
                  </div>
                </div>
              )}

              {form.schedule.kind === "daily" && (
                <div className="flex flex-wrap items-center gap-3">
                  <label htmlFor="builder-time-daily" className="text-xs font-medium text-text-muted">실행 시각</label>
                  <Input
                    id="builder-time-daily"
                    type="time"
                    value={form.schedule.time}
                    onChange={(e) => updateScheduleField("time", e.target.value)}
                    className="w-36"
                  />
                </div>
              )}

              {form.schedule.kind === "weekly" && (
                <div className="space-y-3">
                  <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label="요일 선택">
                    {WEEKDAY_LABELS.map((label, day) => {
                      const selected = form.schedule.days.includes(day);
                      return (
                        <Button
                          key={day}
                          size="sm"
                          variant={selected ? "primary" : "secondary"}
                          aria-pressed={selected}
                          onClick={() => toggleDay(day)}
                        >
                          {label}
                        </Button>
                      );
                    })}
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => updateScheduleField("days", [1, 2, 3, 4, 5])}
                    >
                      평일
                    </Button>
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => updateScheduleField("days", [0, 6])}
                    >
                      주말
                    </Button>
                  </div>
                  <div className="flex flex-wrap items-center gap-3">
                    <label htmlFor="builder-time-weekly" className="text-xs font-medium text-text-muted">실행 시각</label>
                    <Input
                      id="builder-time-weekly"
                      type="time"
                      value={form.schedule.time}
                      onChange={(e) => updateScheduleField("time", e.target.value)}
                      className="w-36"
                    />
                  </div>
                </div>
              )}

              {form.schedule.kind === "cron" && (
                <div className="space-y-1.5">
                  <label htmlFor="builder-cron" className="block text-xs font-medium text-text-muted">
                    Cron 표현식 (5개 필드: 분 시 일 월 요일, 요일 0=일..6=토)
                  </label>
                  <Input
                    id="builder-cron"
                    value={form.schedule.cronExpr}
                    onChange={(e) => updateScheduleField("cronExpr", e.target.value)}
                    placeholder="0 9 * * 1-5"
                    className="font-mono"
                  />
                </div>
              )}

              <div className="grid grid-cols-1 gap-3 pt-1 sm:grid-cols-2">
                <div>
                  <label htmlFor="builder-timezone" className="mb-1 block text-xs font-medium text-text-muted">
                    타임존
                  </label>
                  <div className="flex items-center gap-2">
                    <Input
                      id="builder-timezone"
                      value={form.schedule.timezone}
                      onChange={(e) => updateScheduleField("timezone", e.target.value)}
                      placeholder="Asia/Seoul"
                    />
                    <Button size="sm" variant="secondary" className="shrink-0 whitespace-nowrap" onClick={() => updateScheduleField("timezone", "Asia/Seoul")}>서울</Button>
                    <Button size="sm" variant="secondary" className="shrink-0 whitespace-nowrap" onClick={() => updateScheduleField("timezone", "UTC")}>UTC</Button>
                  </div>
                </div>
                <div className="rounded-lg border border-border bg-surface px-3 py-2">
                  <div className="text-[11px] font-medium text-text-muted">실행 주기 미리보기</div>
                  {schedulePreview.ok ? (
                    <div className="mt-0.5 text-sm font-semibold text-primary">{schedulePreview.summary}</div>
                  ) : (
                    <div className="mt-0.5 text-xs font-medium text-danger-700">{schedulePreview.error}</div>
                  )}
                </div>
              </div>
            </div>

            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <div className={fieldWrap("project")}>
                <FieldLabel htmlFor="builder-project" label="연결 프로젝트" highlighted={isHighlighted("project")} />
                <Select
                  id="builder-project"
                  value={form.projectId}
                  onChange={(e) => handleProjectChange(e.target.value)}
                  className="w-full"
                >
                  <option value="">전체 / 없음 (공용 작업공간)</option>
                  {form.projectId && !(projects ?? []).some((p) => p.id === form.projectId) && (
                    <option value={form.projectId}>{form.projectId}</option>
                  )}
                  {(projects ?? []).map((p) => (
                    <option key={p.id} value={p.id}>{p.name}</option>
                  ))}
                </Select>
              </div>
              <div className={fieldWrap("repo")}>
                <FieldLabel htmlFor="builder-repo" label="연결 레포" highlighted={isHighlighted("repo")} />
                <Select
                  id="builder-repo"
                  value={form.repo}
                  onChange={(e) => updateField("repo", e.target.value, "repo")}
                  className="w-full"
                >
                  <option value="">전체 / 없음</option>
                  {repoOptions.map((nameOption) => (
                    <option key={nameOption} value={nameOption}>{nameOption}</option>
                  ))}
                </Select>
              </div>
            </div>

            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <div className={fieldWrap("notifyMode")}>
                <FieldLabel htmlFor="builder-notify" label="알림 정책" highlighted={isHighlighted("notifyMode")} />
                <Select
                  id="builder-notify"
                  value={form.notifyMode}
                  onChange={(e) => updateField("notifyMode", e.target.value as RoutineDraftFormState["notifyMode"], "notifyMode")}
                  className="w-full"
                >
                  {(Object.keys(NOTIFY_MODE_INFO) as (keyof typeof NOTIFY_MODE_INFO)[]).map((k) => (
                    <option key={k} value={k}>{NOTIFY_MODE_INFO[k].label}</option>
                  ))}
                </Select>
                <p className="mt-1 text-xs text-text-muted">{NOTIFY_MODE_INFO[form.notifyMode].description}</p>
              </div>
              <div className={fieldWrap("timeoutMin")}>
                <FieldLabel htmlFor="builder-timeout" label="타임아웃 (분, 1~120)" highlighted={isHighlighted("timeoutMin")} />
                <Input
                  id="builder-timeout"
                  type="number"
                  min={1}
                  max={120}
                  value={form.timeoutMin}
                  onChange={(e) => updateField("timeoutMin", e.target.value, "timeoutMin")}
                />
              </div>
            </div>

            <div className={cn("overflow-hidden rounded-lg border", isHighlighted("agent") ? "border-primary-300 bg-primary-50" : "border-border")}>
              <button
                type="button"
                aria-expanded={agentOpen}
                onClick={() => setAgentOpen((v) => !v)}
                className="flex w-full cursor-pointer items-center justify-between gap-2 bg-grey-50 px-3.5 py-2.5 text-left text-xs font-semibold text-text-main hover:bg-grey-100"
              >
                <span className="flex items-center gap-2">
                  {agentOpen ? <ChevronDown className="h-4 w-4 text-text-muted" aria-hidden /> : <ChevronRight className="h-4 w-4 text-text-muted" aria-hidden />}
                  에이전트 설정 오버라이드 (선택)
                  {isHighlighted("agent") && <Badge status="info">AI 변경</Badge>}
                </span>
                <span className="font-normal text-text-muted">
                  {form.agentTool || form.agentModel || form.agentEffort
                    ? [form.agentTool || "기본 도구", form.agentModel, form.agentEffort].filter(Boolean).join(" / ")
                    : "전역 설정 따름"}
                </span>
              </button>

              {agentOpen && (
                <div className="space-y-3 border-t border-border bg-surface p-3.5">
                  <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                    <div>
                      <label htmlFor="builder-agent-tool" className="mb-1 block text-xs font-medium text-text-muted">도구</label>
                      <Select
                        id="builder-agent-tool"
                        value={form.agentTool}
                        onChange={(e) => {
                          const nextTool = e.target.value;
                          setCustomModelTyping(false);
                          setForm((cur) => ({
                            ...cur,
                            agentTool: nextTool,
                            agentModel: "",
                            agentEffort: "",
                            agentUltracode: false,
                          }));
                          setChangedFields((cur) => cur.filter((item) => item !== "agent"));
                        }}
                        className="w-full"
                      >
                        <option value="">전역 설정 따름</option>
                        {AGENT_TOOLS.map((t) => (
                          <option key={t} value={t}>{t}</option>
                        ))}
                      </Select>
                    </div>
                    <div>
                      <label htmlFor="builder-agent-model" className="mb-1 block text-xs font-medium text-text-muted">모델</label>
                      <Select
                        id="builder-agent-model"
                        value={showCustomModelInput ? "__typed" : form.agentModel}
                        onChange={(e) => {
                          const val = e.target.value;
                          if (val === "__typed") {
                            setCustomModelTyping(true);
                            return;
                          }
                          setCustomModelTyping(false);
                          const m = listedModels.find((item) => item.id === val);
                          setForm((cur) => {
                            const okEfforts = m?.efforts?.length ? m.efforts : (AGENT_EFFORTS_BY_TOOL[toolKey] ?? []);
                            const keepEffort = cur.agentEffort && okEfforts.includes(cur.agentEffort) && !(toolKey === "agy" && m?.default_effort);
                            return { ...cur, agentModel: val, agentEffort: keepEffort ? cur.agentEffort : "" };
                          });
                          setChangedFields((cur) => cur.filter((item) => item !== "agent"));
                          setValidationError("");
                        }}
                        className="w-full"
                      >
                        <option value="">{modelsLoading ? "목록 불러오는 중…" : "CLI 기본 모델"}</option>
                        {listedModels.map((m) => (
                          <option key={m.id} value={m.id}>{m.name === m.id ? m.id : `${m.name} (${m.id})`}</option>
                        ))}
                        {form.agentTool === "agy" && form.agentModel && !selectedModelMeta && (
                          <option value={form.agentModel} disabled={!modelsLoading}>
                            {modelsLoading ? form.agentModel : `${form.agentModel} (현재 목록에 없음)`}
                          </option>
                        )}
                        {form.agentTool !== "agy" && <option value="__typed">직접 입력…</option>}
                      </Select>
                      {showCustomModelInput && (
                        <Input
                          aria-label="모델 이름 직접 입력"
                          value={form.agentModel}
                          placeholder={form.agentTool === "claude" ? "claude-opus-4-6" : "모델 ID"}
                          onChange={(e) => updateField("agentModel", e.target.value, "agent")}
                          className="mt-2"
                        />
                      )}
                      {modelsError && form.agentTool && <p className="mt-1 text-[11px] text-text-muted">모델 목록 조회 실패 · 직접 입력을 사용하세요.</p>}
                    </div>
                    <div>
                      <label htmlFor="builder-agent-effort" className="mb-1 block text-xs font-medium text-text-muted">추론 강도</label>
                      <Select
                        id="builder-agent-effort"
                        value={form.agentEffort}
                        disabled={Boolean(toolKey === "agy" && selectedModelMeta?.default_effort)}
                        onChange={(e) => updateField("agentEffort", e.target.value, "agent")}
                        className="w-full"
                      >
                        <option value="">CLI 설정 따름</option>
                        {effortOptions.map((eff) => (
                          <option key={eff} value={eff}>{eff}</option>
                        ))}
                      </Select>
                    </div>
                  </div>
                  {(form.agentTool === "claude" || form.agentUltracode) && (
                    <label className="inline-flex cursor-pointer items-center gap-2 text-xs text-text-main">
                      <input
                        type="checkbox"
                        className="h-4 w-4 accent-primary"
                        checked={form.agentUltracode}
                        onChange={(e) => updateField("agentUltracode", e.target.checked, "agent")}
                      />
                      ultracode 사용 {form.agentTool === "claude" ? "(Claude 전용)" : "(전역 도구가 claude일 때 적용)"}
                    </label>
                  )}
                </div>
              )}
            </div>

            <div className={fieldWrap("prompt")}>
              <FieldLabel htmlFor="builder-prompt" label="실행 프롬프트" required highlighted={isHighlighted("prompt")} />
              <textarea
                id="builder-prompt"
                value={form.prompt}
                maxLength={32000}
                onChange={(e) => updateField("prompt", e.target.value, "prompt")}
                placeholder="에이전트가 주기적으로 수행할 점검·요약 지시를 입력하세요. 변경 사항이 없을 때 알림을 건너뛰려면 마지막 줄에 [NO_ALERT]를 출력하도록 지시할 수 있습니다."
                className={cn(
                  "ui-field min-h-[11rem] w-full py-2.5 font-mono text-xs leading-relaxed",
                  "placeholder:font-sans placeholder:text-text-muted",
                )}
              />
            </div>

            {(validationError || saveError) && (
              <p role="alert" className="text-sm text-danger-700">{validationError || saveError}</p>
            )}

            <div className="flex flex-wrap items-center justify-end gap-2 border-t border-border pt-4">
              <a href={backHref} className="ui-button ui-button-md ui-button-secondary">
                취소
              </a>
              <Button
                variant="secondary"
                disabled={submitting !== null || (mode === "edit" && Boolean(routine?.running))}
                loading={submitting === "run"}
                onClick={() => void handleSave(true)}
              >
                <Play className="h-4 w-4" aria-hidden />
                저장 후 바로 실행
              </Button>
              <Button
                variant="primary"
                disabled={submitting !== null}
                loading={submitting === "save"}
                onClick={() => void handleSave(false)}
              >
                {mode === "edit" ? "수정 반영" : "자동화 저장"}
              </Button>
            </div>
          </div>
        </Card>
      </div>
    </div>
  );
}

function FieldLabel({
  htmlFor,
  label,
  required,
  highlighted,
}: {
  htmlFor: string;
  label: string;
  required?: boolean;
  highlighted?: boolean;
}) {
  return (
    <label htmlFor={htmlFor} className="mb-1.5 flex items-center gap-1.5 text-xs font-semibold text-text-main">
      <span>{label}</span>
      {required && <span className="text-danger-700">*</span>}
      {highlighted && <Badge status="info">AI 변경</Badge>}
    </label>
  );
}

function BuilderMessageItem({
  message,
  busyLog,
  onApplyDraft,
}: {
  message: RoutineBuilderMessage;
  busyLog?: string;
  onApplyDraft: (draft: Partial<RoutineDraft>) => void;
}) {
  if (message.role === "user") {
    return (
      <div className="flex justify-end">
        <div className="min-w-0 max-w-[85%] rounded-lg bg-primary-50 px-3 py-2 text-text-main">
          <div data-md className="break-words [&>:first-child]:mt-0 [&>:last-child]:mb-0">
            <Markdown remarkPlugins={[remarkGfm, remarkBreaks]} components={md}>{message.text ?? ""}</Markdown>
          </div>
        </div>
      </div>
    );
  }

  if (message.text === null) {
    return (
      <div className="max-w-[90%] rounded-lg border border-border bg-surface px-3 py-2 text-text-muted">
        <p className="flex items-center gap-2 text-xs font-medium">
          <Bot className="h-4 w-4 animate-pulse text-primary" aria-hidden />
          초안을 작성하는 중… <ElapsedSeconds since={message.ts} />
        </p>
        {busyLog && (
          <details className="mt-2">
            <summary className="cursor-pointer text-xs">실행 로그</summary>
            <pre className="mt-1 max-h-48 overflow-auto whitespace-pre-wrap rounded-md border border-border bg-grey-50 p-2 font-mono text-[11px] text-text-main">
              {busyLog}
            </pre>
          </details>
        )}
      </div>
    );
  }

  const { displayMarkdown, draftBlocks } = parseBuilderMessageText(message.text);

  return (
    <div
      className={cn(
        "max-w-[90%] space-y-2 rounded-lg border bg-surface px-3 py-2 text-text-main",
        message.failed ? "border-danger-200" : "border-border",
      )}
    >
      {displayMarkdown && (
        <div data-md className="min-w-0 break-words [&>:first-child]:mt-0 [&>:last-child]:mb-0">
          <Markdown remarkPlugins={[remarkGfm, remarkBreaks]} components={md}>{displayMarkdown}</Markdown>
        </div>
      )}

      {draftBlocks.map((block, idx) => (
        <div key={idx} className="rounded-lg border border-border bg-grey-50 p-2.5 text-xs">
          <div className="flex flex-wrap items-center justify-between gap-2">
            {block.valid ? (
              <Badge status={block.applied ? "success" : "info"}>
                {block.applied ? "초안에 반영됨" : "이전 초안"}
              </Badge>
            ) : (
              <Badge status="warning">초안 형식 오류</Badge>
            )}
            {block.valid && block.draft && (
              <Button size="sm" variant="secondary" onClick={() => onApplyDraft(block.draft!)}>
                이 초안 다시 적용
              </Button>
            )}
          </div>
          {block.valid && block.draft && (
            <div className="mt-1.5 space-y-0.5 text-text-main">
              <div className="font-semibold">{block.draft.name}</div>
              {block.scheduleSummary && <div className="text-text-muted">주기: {block.scheduleSummary}</div>}
            </div>
          )}
          <details className="mt-1.5">
            <summary className="cursor-pointer text-[11px] text-text-muted">초안 JSON 보기</summary>
            <pre className="mt-1 max-h-48 overflow-auto whitespace-pre-wrap rounded border border-border bg-surface p-2 font-mono text-[11px] text-text-main">
              {block.rawJson}
            </pre>
          </details>
        </div>
      ))}

      <p className="text-[11px] text-text-muted">
        {message.agent ?? "agent"} · {ago(message.finished_at ?? message.ts)}
        {message.failed && <span className="text-danger-700"> · 중단됨</span>}
      </p>
    </div>
  );
}
