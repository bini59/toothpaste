import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Plus } from "lucide-react";
import { createRoutine } from "../api";
import { parseAutomationSub, routineHref, routineRunHref } from "../app/navigation";
import { invalidateRoutineQueries, queryErrorMessage } from "../app/query";
import type { Project } from "../types";
import { cn } from "../ui";
import { SystemJobs } from "./SystemJobs";
import { RoutineDetail } from "./automations/RoutineDetail";
import { RoutineForm, type RoutineFormSubmitPayload } from "./automations/RoutineForm";
import { RoutineList } from "./automations/RoutineList";
import { RoutineRunDetail } from "./automations/RoutineRunDetail";
import { RoutineRuns } from "./automations/RoutineRuns";

const TABS = [
  { key: "list", label: "내 자동화", href: "#automations" },
  { key: "runs", label: "실행 모니터링", href: "#automations/runs" },
  { key: "system", label: "시스템 자동화", href: "#automations/system" },
] as const;

export function Automations({ sub, projects }: { sub: string; projects: Project[] | null }) {
  const route = parseAutomationSub(sub);
  const activeTab = route.section === "runs" ? "runs" : route.section === "system" ? "system" : "list";

  return (
    <div className="mx-auto max-w-6xl space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h1 className="text-xl font-bold text-text-main sm:text-2xl">자동화</h1>
        <a href="#automations/new" className="ui-button ui-button-sm ui-button-primary">
          <Plus className="h-4 w-4" aria-hidden />
          새 자동화 만들기
        </a>
      </div>

      <nav aria-label="자동화 탭" className="grid grid-cols-3 border-b border-border sm:flex sm:gap-2">
        {TABS.map(({ key, label, href }) => {
          const isCurrent = key === activeTab && route.section !== "new";
          return (
            <a
              key={key}
              href={href}
              aria-current={isCurrent ? "page" : undefined}
              className={cn(
                "whitespace-nowrap border-b-2 px-2 py-2.5 text-center text-sm font-semibold sm:px-4",
                isCurrent ? "border-primary text-primary" : "border-transparent text-text-muted hover:text-text-main",
              )}
            >
              {label}
            </a>
          );
        })}
      </nav>

      {route.section === "list" && <RoutineList projects={projects} />}
      {route.section === "new" && <CreateRoutineView projects={projects} />}
      {route.section === "runs" && <RoutineRuns />}
      {route.section === "system" && <SystemJobs sub={route.jobId} baseHash="automations/system" />}
      {route.section === "detail" && <RoutineDetail routineId={route.routineId} projects={projects} />}
      {route.section === "run" && (
        <RoutineRunDetail routineId={route.routineId} runId={route.runId} rawRunId={route.rawRunId} />
      )}
    </div>
  );
}

function CreateRoutineView({ projects }: { projects: Project[] | null }) {
  const queryClient = useQueryClient();
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState("");

  const handleCreate = async (payload: RoutineFormSubmitPayload) => {
    setSubmitting(true);
    setError("");
    try {
      const res = await createRoutine(payload);
      await invalidateRoutineQueries(queryClient);
      location.hash = res.run ? routineRunHref(res.routine.id, res.run.id) : routineHref(res.routine.id);
    } catch (e) {
      setError(queryErrorMessage(e));
      setSubmitting(false);
    }
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <a href="#automations" className="inline-flex items-center gap-1 text-xs font-medium text-text-muted hover:text-primary">
            <ArrowLeft className="h-3.5 w-3.5" aria-hidden />
            내 자동화 목록
          </a>
          <h2 className="mt-1 text-lg font-bold text-text-main">새 자동화 만들기</h2>
          <p className="text-xs text-text-muted">
            직접 스케줄과 실행 프롬프트를 입력해 새 자동화를 등록합니다. (대화형 빌더 UI가 곧 이 화면에 연결됩니다.)
          </p>
        </div>
      </div>

      <RoutineForm
        mode="create"
        projects={projects}
        submitting={submitting}
        error={error}
        submitLabel="자동화 만들기"
        onCancel={() => { location.hash = "#automations"; }}
        onSubmit={handleCreate}
      />
    </div>
  );
}
