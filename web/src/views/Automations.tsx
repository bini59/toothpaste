import { Plus } from "lucide-react";
import { parseAutomationSub } from "../app/navigation";
import type { Project } from "../types";
import { cn } from "../ui";
import { SystemJobs } from "./SystemJobs";
import { RoutineBuilder } from "./automations/RoutineBuilder";
import { RoutineDetail } from "./automations/RoutineDetail";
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
  const isBuilder = route.section === "new" || route.section === "edit";

  return (
    <div className={cn("mx-auto space-y-5", isBuilder ? "max-w-7xl" : "max-w-6xl")}>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h1 className="text-xl font-bold text-text-main sm:text-2xl">자동화</h1>
        <a href="#automations/new" className="ui-button ui-button-sm ui-button-primary">
          <Plus className="h-4 w-4" aria-hidden />
          새 자동화 만들기
        </a>
      </div>

      <nav aria-label="자동화 탭" className="grid grid-cols-3 border-b border-border sm:flex sm:gap-2">
        {TABS.map(({ key, label, href }) => {
          const isCurrent = key === activeTab && !isBuilder;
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
      {route.section === "new" && <RoutineBuilder mode="create" projects={projects} />}
      {route.section === "edit" && <RoutineBuilder key={route.routineId} mode="edit" routineId={route.routineId} projects={projects} />}
      {route.section === "runs" && <RoutineRuns />}
      {route.section === "system" && <SystemJobs sub={route.jobId} baseHash="automations/system" />}
      {route.section === "detail" && <RoutineDetail routineId={route.routineId} projects={projects} />}
      {route.section === "run" && (
        <RoutineRunDetail routineId={route.routineId} runId={route.runId} rawRunId={route.rawRunId} />
      )}
    </div>
  );
}
