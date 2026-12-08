import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  applyRoutineBuilder,
  createRoutine,
  createRoutineBuilder,
  fetchRoutineBuilderMessages,
  fetchRoutineDetail,
  runRoutineNow,
  sendRoutineBuilderMessage,
  stopRoutineBuilder,
  updateRoutine,
} from "../../api";
import { routineHref, routineRunHref } from "../../app/navigation";
import { invalidateRoutineQueries, queryErrorMessage, queryKeys, withTimeout } from "../../app/query";
import { streamPollingInterval, useStreamConnected } from "../../app/stream";
import type { Project, RoutineDraft, RoutineRun } from "../../types";
import {
  DRAFT_FIELD_LABELS,
  applyAiDraftUpdate,
  buildRoutinePayload,
  diffFormStates,
  draftToFormState,
  emptyRoutineFormState,
  formatSchedulePreview,
  isEditBuilderChatStale,
  routineToDraftSnapshot,
  routineToFormState,
  type DraftFieldKey,
  type IntervalUnit,
  type RoutineDraftFormState,
} from "./builderHelpers";

export type BuilderMode = "chat" | "direct";
export type MobilePane = "chat" | "draft";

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

export function useRoutineBuilder({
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
  const [submitting, setSubmitting] = useState<"save" | "run" | null>(null);
  const [saveError, setSaveError] = useState("");
  const [validationError, setValidationError] = useState("");

  const hydratedRoutineRef = useRef<string | null>(null);
  const lastAppliedDraftRef = useRef<RoutineDraft | null>(null);
  const formRef = useRef(form);
  formRef.current = form;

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
    if (isEditBuilderChatStale(chatData.chat, routine)) {
      setChatId(null);
      writeStoredChatId(storeKey, null);
    }
  }, [mode, routine, chatData?.chat, chatId, storeKey]);

  useEffect(() => {
    if (!serverDraft) return;
    if (mode === "edit") {
      if (!routine || hydratedRoutineRef.current !== routine.id) return;
      if (isEditBuilderChatStale(chatData?.chat, routine)) {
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

  const selectMobilePane = (pane: MobilePane) => {
    setMobilePane(pane);
    if (pane === "draft") setHasUnreadDraftUpdate(false);
  };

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

  const selectIntervalPreset = (value: string, unit: IntervalUnit) => {
    setForm((cur) => ({
      ...cur,
      schedule: { ...cur.schedule, intervalValue: value, intervalUnit: unit },
    }));
    setChangedFields((cur) => cur.filter((item) => item !== "schedule"));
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

  const handleAgentToolChange = (nextTool: string) => {
    setForm((cur) => ({
      ...cur,
      agentTool: nextTool,
      agentModel: "",
      agentEffort: "",
      agentUltracode: false,
    }));
    setChangedFields((cur) => cur.filter((item) => item !== "agent"));
  };

  const handleAgentModelChange = (nextModel: string, keepEffortCheck: (currentEffort: string) => boolean) => {
    setForm((cur) => ({
      ...cur,
      agentModel: nextModel,
      agentEffort: keepEffortCheck(cur.agentEffort) ? cur.agentEffort : "",
    }));
    setChangedFields((cur) => cur.filter((item) => item !== "agent"));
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

  return {
    builderMode,
    setBuilderMode,
    mobilePane,
    selectMobilePane,
    chatId,
    form,
    prevFormBeforeAi,
    changedFields,
    aiNotice,
    setAiNotice,
    hasUnreadDraftUpdate,
    inputText,
    setInputText,
    sendingText,
    stoppingChat,
    chatError,
    agentOpen,
    setAgentOpen,
    submitting,
    saveError,
    validationError,
    routineQuery,
    routine,
    routineLoadError,
    chatData,
    messages,
    isChatBusy,
    repoOptions,
    schedulePreview,
    updateField,
    updateScheduleField,
    selectIntervalPreset,
    handleProjectChange,
    toggleDay,
    handleAgentToolChange,
    handleAgentModelChange,
    handleApplyBlockDraft,
    handleUndoAi,
    handleSend,
    handleStopChat,
    handleResetChat,
    handleSave,
  };
}
