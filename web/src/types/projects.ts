export type ProjectSource = "asana" | "github" | "notion" | "none";

interface ProjectRepo {
  name: string;
  role: string | null;
  default: boolean;
  description: string;
  github: string;
  path: string;
  path_ok: boolean;
}
/** a project (TP-91): 1..N repos, default repo first; unsorted = 미분류 (the repos no project links) */
export interface Project {
  id: string;
  name: string;
  source: ProjectSource | null;
  asana_gid: string | null;
  unsorted: boolean;
  repos: ProjectRepo[];
  /** the default repo: the chat runs in its checkout (description/github/path/path_ok/agent are its values) */
  repo: string | null;
  description: string;
  github: string;
  path: string;
  path_ok: boolean;
  agent: string; // e.g. "codex", "claude opus/high"
  conversations: number;
  running: number;
  /** finished replies not seen yet (TP-103) */
  unread: number;
  last_at: string | null;
}

export type NotificationPriority = "urgent" | "action" | "info";
export type NotificationKind =
  | "blocked"
  | "deploy_failed"
  | "update_failed"
  | "routine_failed"
  | "ms_ready"
  | "review_approved"
  | "gardener_proposal"
  | "agent_stalled"
  | "deploy_done"
  | "ms_status_skipped"
  | "review_changes"
  | "gardener_ticket"
  | "routine_done"
  | "update_skipped"
  | "review"
  | "deploy"
  | "routine"
  | "gardener";

export interface NotificationSummary {
  total: number;
  urgent: number;
  action: number;
  info: number;
  actionable: number;
}

export interface NotificationsGlobalConf {
  push_min_priority: NotificationPriority;
}

/** 수신함 (/api/chat/inbox): a conversation with unread replies; preview/at/failed are of its newest reply */
export interface InboxItem {
  id: string;
  title: string;
  project_id: string;
  project: string;
  unread: number;
  last_id: number;
  preview: string;
  failed: boolean;
  at: string;
}
/** 수신함 alert (TP-105, TOOTHPASTE-285, notifications table) */
export interface InboxNotification {
  id: number;
  ts: string;
  kind: NotificationKind | (string & {});
  priority?: NotificationPriority;
  ticket_gid: string | null;
  title: string;
  body: string;
  /** a dashboard hash (including #projects/<id>/blocked/<ticket gid>) or a URL */
  href: string;
  /** review alerts: the PR */
  pr_url?: string;
  ticket_key: string | null;
  ticket_url: string | null;
}

export interface InboxResponse {
  items: InboxItem[];
  notifications: InboxNotification[];
  notifications_summary?: NotificationSummary;
  notifications_push_min_priority?: NotificationPriority;
}
