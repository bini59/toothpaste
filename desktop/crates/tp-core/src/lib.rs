pub mod automations;
pub mod board;
pub mod capabilities;
pub mod chat;
pub mod clarify;
pub mod client;
pub mod error;
pub mod factory;
pub mod gardener;
pub mod global_chat;
pub mod inbox;
pub mod milestone;
pub mod model_eval;
pub mod monitoring;
pub mod notifications;
pub mod onboard;
pub mod palette;
pub mod profile;
pub mod release;
pub mod request_slot;
pub mod session;
pub mod settings;
pub mod sse;
pub mod tickets;
pub mod types;
pub mod updater;
pub mod usage;

pub const TP_CORE_VERSION: &str = env!("CARGO_PKG_VERSION");

pub use automations::{
    AGENT_MODE_POOL, AGENT_MODE_SINGLE, AGENT_POOL_ROLES, AgentConf, AgentPoolEntry,
    BUILDER_CREATE_EXAMPLES, BUILDER_EDIT_EXAMPLES, CRON_PRESETS, CronNextRunPreview,
    DEFAULT_ROUTINE_TIMEOUT_MIN, DEFAULT_ROUTINE_TIMEZONE, MAX_ROUTINE_DESC_LEN,
    MAX_ROUTINE_INTERVAL_MIN, MAX_ROUTINE_NAME_LEN, MAX_ROUTINE_PROMPT_LEN, Routine,
    RoutineBuilderApplyResponse, RoutineBuilderBusy, RoutineBuilderChat,
    RoutineBuilderCreateResponse, RoutineBuilderMessage, RoutineBuilderMessagesResponse,
    RoutineBuilderSendResponse, RoutineBuilderStopResponse, RoutineCreatePayload,
    RoutineCreateResponse, RoutineDeleteResponse, RoutineDetailResponse, RoutineDraft,
    RoutineMutationResponse, RoutineNotifyMode, RoutineRun, RoutineRunDetailResponse,
    RoutineRunLogTail, RoutineRunNowResponse, RoutineRunStatus, RoutineRunStopResponse,
    RoutineRunTokens, RoutineRunTrigger, RoutineRunsResponse, RoutineScheduleKind,
    RoutineScheduleSpec, RoutineStats, RoutineUpdatePayload, RoutinesResponse, WEEKDAY_LABELS,
    describe_cron_korean, format_duration_korean, format_routine_schedule,
    format_routine_schedule_preview, parse_hhmm, preview_cron_next_run, role_supports_agent_pool,
    routine_target_label, split_cron_fields, strip_routine_draft_fences, validate_cron_expr,
    validate_routine_draft,
};
pub use board::{
    BLOCKED_STAGES, BOARD_COLUMNS, BoardColumnData, BoardColumnId, BoardColumnSpec, BoardItem,
    BoardMilestoneGroup, BoardProjectLane, BoardSnapshot, BoardSummary, DONE_KEEP_DAYS,
    DROPPABLE_STAGES, HiddenDoneTicketsLink, PENDING_STAGES, RepoBadge, RepoOption, StageTone,
    TicketCardContext, available_board_projects, board_hidden_done_link, build_board_project_lanes,
    build_board_snapshot, build_project_board_snapshot, compute_ticket_card_context,
    decode_hash_segment, encode_hash_segment, format_repo_badges, group_board_tickets,
    is_milestone_ticket, is_overdue, is_stale_done, milestone_repo, on_board, project_label,
    review_verdict_meta, stage_meta, ticket_in_project, ticket_repos, verdict_meta,
};
pub use capabilities::{
    CapabilityReport, CompatibilityStatus, EXPECTED_API_VERSION, EvaluateCapabilitiesOptions,
    OPTIONAL_CAPABILITIES, REQUIRED_CAPABILITIES, RestrictedFeature, SemverParts,
    build_compatibility_dismiss_key, compare_versions, describe_capability,
    evaluate_server_capabilities, format_version_label, map_missing_capabilities, parse_semver,
};
pub use chat::{
    CHAT_BUBBLE_MAX_WIDTH_RATIO, CHAT_FALLBACK_POLL_DELAY_MS, CHAT_LOAD_OLDER_THRESHOLD_PX,
    CHAT_RECONNECT_DELAY_MS, CHAT_SCROLL_PIN_THRESHOLD_PX, CHAT_STREAM_LOG_LIMIT,
    CHAT_STREAM_MAX_TOOLS, CHAT_STREAM_TEXT_LIMIT, COMPOSER_MAX_FILE_BYTES, COMPOSER_MAX_FILES,
    COMPOSER_MAX_TOTAL_BYTES, ChatBubbleAlignment, ChatDraft, ChatDraftKey, ChatDraftStore,
    ChatDraftTarget, ChatLiveStatus, ChatLiveTurn, ChatScrollAction, ChatScrollTracker,
    ChatStreamConnection, ChatStreamPhase, ChatStreamTool, ChatThreadSyncAction, ChatToolStatus,
    ConversationDateGroup, ConversationGroupSection, DEFAULT_CHAT_PAGE_LIMIT, DraftAttachment,
    HTML_ARTIFACT_MAX_BYTES, HtmlArtifactKind, MarkdownSegment, PROJECT_MEMORY_MAX_CHARS,
    SearchSnippetPart, active_turn_role, apply_done_to_thread, archived_conversations,
    build_artifact_preview_html, build_chat_send_files, chat_agent_select_effort,
    chat_agent_select_model, chat_agent_select_tool, chat_bubble_alignment,
    classify_conversation_date_group, conversation_matches_query, encode_base64,
    filter_and_group_conversations, format_artifact_size, has_web_only_features,
    html_artifact_kind, infer_content_type, is_html_artifact_attachment, is_html_artifact_code,
    is_image_filename, is_timeline_near_bottom, latest_readable_assistant_message_id,
    merge_latest_thread, merge_older_thread_page, new_chat_repo_path_ok, parse_btw_command,
    parse_markdown_segments, parse_search_snippet_highlights, plan_chat_thread_sync,
    project_supports_new_chat_repo_picker, resolve_new_chat_repo, validate_draft_attachments,
    validate_replace_draft_attachment,
};
pub use clarify::{
    ClarifyBlock, ClarifyOption, ClarifyQuestion, ClarifyQuestionSelection, ClarifySelectionState,
    DEFAULT_CLARIFY_TITLE, MAX_CLARIFY_OPTIONS, MAX_CLARIFY_QUESTIONS, MIN_CLARIFY_OPTIONS,
    MIN_CLARIFY_QUESTIONS, ParsedClarifyMarkdown, format_clarify_answers, parse_clarify_blocks,
    parse_clarify_blocks_with_streaming, parse_clarify_object,
};
pub use client::TpClient;
pub use error::CoreError;
pub use factory::{
    FACTORY_ANIM_FRAMES, FACTORY_BOARD_SPAN, FACTORY_TILE_H, FACTORY_TILE_W, FACTORY_WALL_H,
    FactoryBench, FactoryBenchSlot, FactoryBenchStage, FactoryCanvasBox, FactoryCrate,
    FactoryCrateReason, FactoryCrateSlot, FactoryCrew, FactoryCrewKey, FactoryCrewSlot,
    FactoryCrewStatus, FactoryHitArea, FactoryItem, FactoryLabel, FactoryLaneLayout,
    FactoryLayout, FactoryLight, FactoryProjection, FactoryPt, FactoryRasterFrame, FactoryRect,
    FactoryReleaseBoard, FactoryRepo, FactoryScene, FactorySpot, FactoryTarget, PixelColorToken,
    PixelFamily, build_factory_scene, compute_factory_layout, compute_factory_projection,
    factory_layout_footprints, factory_queue_at, hit_test_factory, rasterize_factory_frame,
    repo_color_family,
};
pub use gardener::{
    FINDING_CATEGORIES, GardenGlobalConf, GardenInterval, GardenMode, GardenerFindingsCounts,
    GardenerFindingsResponse, GardenerFindingsUpdateResponse, GardenerOpenPr, GardenerOpenTicket,
    GardenerOverviewResponse, GardenerProposal, GardenerProposalApproveResponse,
    GardenerProposalDismissResponse, GardenerProposalStatus, GardenerProseAuditResponse,
    GardenerRecurrenceCategory, GardenerRecurrenceMetrics, GardenerRecurrenceStatus,
    GardenerRecurrenceSummary, GardenerRecurrenceTicket, GardenerRepoStatus, GardenerRun,
    GardenerRunLogResponse, GardenerRunLogTail, GardenerRunStatus, GardenerRunTrigger,
    GardenerRunTriggerResponse, GardenerRunsResponse, GardenerTicketRef, RepoGardenConf,
    ReviewFinding, ReviewFindingStatus, ReviewFindingSummary, build_repo_garden_patch,
    finding_category_label, format_gardener_target, format_observed_days, format_pr_label,
    format_recurrence_change,
    format_recurrence_rate, summarize_recurrence,
};
pub use inbox::{
    InboxDestination, InboxFilter, InboxKindChip, InboxPriorityFilter, InboxScope, InboxTarget,
    MergedMultiInbox, MultiInboxHub, MultiInboxProfileInput, MultiInboxSnapshot,
    MultiProfileBatchReadError, MultiProfileBatchReadResult, OpenInboxItemPlan,
    ProfileConnectionStatus, ProfileInboxBadge, ProfileInboxState, ProfileSwitcherEntry,
    ProfileSwitcherSummary, UnifiedInboxChatItem, UnifiedInboxNotification,
    UnifiedProfileStatusSummary, format_profile_badge_tooltip, is_external_http_url,
    is_profile_subscribable, mark_inbox_target_read, mark_multi_profile_all_read,
    mark_multi_profile_info_read, merge_multi_profile_inbox, merge_scoped_inbox,
    notification_kind_label, plan_open_inbox_item, profile_web_url, resolve_inbox_destination,
    resolve_notification_priority, sanitize_inbox_href, summarize_profile_inbox,
    summarize_profile_switcher,
};
pub use milestone::{
    MILESTONE_COLUMNS, MilestoneColumnId, MilestoneColumnSpec, MilestoneData, MilestonesSnapshot,
    build_milestones_snapshot, dev_server_url_for_base, extract_milestones, find_milestone,
    milestone_branch, milestone_column_index, milestone_column_tone, milestone_tag_from_state,
    short_milestone_repo,
};
pub use model_eval::{
    BarDatum, BarInput, DEFAULT_MODEL_EVAL_DAYS, MAX_MODEL_EVAL_DAYS,
    MODEL_EVAL_BENCH_RADAR_AXES, MODEL_EVAL_LOW_SAMPLE_THRESHOLD, ModelEvalAxis,
    ModelEvalBenchModelScore, ModelEvalBenchSortKey, ModelEvalCandidate,
    ModelEvalCandidateCatalog, ModelEvalCaseResult, ModelEvalCaseRow, ModelEvalDays,
    ModelEvalLiveCounts, ModelEvalLiveEntry, ModelEvalLiveResponse, ModelEvalLiveSortKey,
    ModelEvalLiveWindow, ModelEvalResultRow, ModelEvalRole, ModelEvalRunCandidateSummary,
    ModelEvalRunDetail, ModelEvalRunStatus, ModelEvalRunSummary, ModelEvalRunsResponse,
    ModelEvalSortDir, ModelEvalStartRequest, ModelEvalStartResponse, ModelEvalStopRequest,
    ModelEvalStopResponse, ModelEvalSuite, ModelEvalSuiteCaseSummary, ModelEvalSuitesResponse,
    RadarPoint, RadarPolygon, ScatterInput, ScatterPlotData, ScatterPoint,
    bench_score_radar_polygon, best_metric_index, candidate_key, default_selected_model_keys,
    filter_and_sort_bench_scores, filter_and_sort_live_entries, filter_by_selected_keys,
    format_candidate_label, format_eval_duration, format_eval_percent, format_eval_score,
    format_eval_tokens, live_entry_radar_polygon, normalize_bars, normalize_radar_polygon,
    normalize_scatter_points, radar_axis_endpoints, toggle_selected_model_key,
};
pub use monitoring::{
    CONFIG_HISTORY_PAGE_SIZE, CORE_OVERVIEW_SPECS, ChatBtwMetrics, ChatCompactionRow,
    ChatCompactionsResponse, ChatResetMetrics, CiMeasureRowSpec, CiPeriod, CiStats, CiWorkflow, CompactionBucket, CompactionPeriod,
    CompactionSummary, ConfigHistoryFilter, ConfigHistoryKind, ConfigHistoryPage,
    ConfigHistoryResponse, ConfigHistoryRow, EventRow, EventsResponse, GuideResponse, GuideSection,
    HistoryDateRange, METRICS_COMPARE_TOOLS, MetricComparison, MetricCounts, MetricMarkRequest,
    MetricMarker, MetricPeriod, MetricSeriesSpec, MetricValue, MetricsBetter, MetricsDayRange,
    MetricsDelta, MetricsDeltaTone, MetricsReport, MetricsToolFilter, MetricsUnit,
    MonitoringRole, OfficeAttentionFlag, OfficeCrewStatus, OfficeRepoLine, OfficeScene,
    OfficeStageBucket, OfficeTicketItem, REVIEW_RUN_SPEC, REVIEW_VERDICT_FILTERS,
    ResolvedMetricSeries, SystemJob, SystemJobFile, SystemJobLog, SystemJobsResponse,
    TREND_METRIC_SPECS, TickAutomation, TickAutomationItem, TickAutomationUsage,
    TickAutomationsResponse, WAIT_TOTAL_SPEC, WORK_RUN_SPEC, automation_matches_role,
    available_config_history_actors, available_config_history_scopes, bucket_compactions,
    build_office_scene, ci_measure_specs_for, compute_period_delta, config_actor_label,
    config_history_row_day, config_scope_kind, default_day_range, event_matches_role,
    filter_config_history, format_byte_size, format_config_value, format_int_commas,
    format_metric_value, format_signed_int_commas, format_timestamp_value,
    paginate_config_history, parse_guide_sections, parse_history_date_ymd, pr_number_from_url,
    short_utc_day, slice_metric_buckets, spread_summary_line, summarize_compactions,
    system_job_source_label, system_job_status_label,
};
pub use notifications::{
    NativeNotificationTracker, PendingNativeNotification, TrayBadgeSummary,
    resolve_notification_deeplink, summarize_tray_badge,
};
pub use global_chat::{
    GLOBAL_CHAT_EXAMPLES, GLOBAL_CHAT_MAX_TEXT, GlobalChatChatResponse, GlobalChatConversation,
    GlobalChatConversationsResponse, GlobalChatDeleteResponse, GlobalChatMainResponse,
    GlobalChatMessage, GlobalChatMessagesResponse, GlobalChatNewResponse,
    GlobalChatResetResponse, GlobalChatSendResponse, GlobalChatStreamDone, GlobalChatStreamEvent,
    GlobalChatStreamReady, ParsedGlobalChatMarkdown, ParsedProjectDraftBlock, ProjectDraft,
    ProjectDraftCreateRepo, ProjectDraftRepo, ProjectDraftSummary, apply_done_to_global_thread,
    apply_global_stream_event_to_live_turn, archived_global_conversations, canonical_draft_key,
    extract_latest_project_draft, filter_archived_global_conversations, main_global_conversation,
    parse_global_chat_file_params, parse_project_draft_blocks, parse_project_draft_object,
    resolve_deleted_global_conversation_fallback, resolve_draft_create_repo_spec,
    resolve_global_draft, summarize_project_draft, upsert_global_conversation,
};
pub use onboard::{
    ConfigUpdateItem, MAX_CREATE_REPO_DESCRIPTION_LEN, MAX_CREATE_REPO_NAME_LEN,
    ONBOARD_REPO_ROLES, ONBOARD_UNSORTED_PROJECT_ID, OnboardAsanaProject,
    OnboardAsanaProjectsResponse, OnboardCheckPathRequest, OnboardCloneJob, OnboardCloneRequest,
    OnboardCloneStatus, OnboardCreateRepoRequest, OnboardCreateRepoResponse,
    OnboardCreateRepoSpec, OnboardGithubRepo, OnboardGithubReposResponse, OnboardPathCheck,
    build_create_repo_request, default_repo_name_from_github, extract_owner_suggestions,
    is_valid_project_id, is_valid_repo_name, normalize_draft_role, slugify_project_id,
    validate_create_repo_description, validate_create_repo_name, validate_create_repo_owner,
    validate_project_id, validate_repo_name,
};
pub use palette::{
    PaletteInput, PaletteItem, PaletteKind, PaletteTarget, build_palette_items,
    filter_palette_items,
};
pub use tickets::{
    ParsedCurrentBlock, ParsedTicketHistory, ParsedTicketSummary, TicketSortMode,
    TicketTableFilter, TicketTableRow, TimelineEntry, TimelineEntryData,
    available_ticket_projects, available_ticket_repos, available_ticket_stages,
    blocked_tickets_for_scope, build_ticket_table_rows, extract_ticket_done_date,
    format_ticket_done_date, is_ticket_done, parse_ticket_history, pending_reply_record_id,
    resolve_ticket_project_id, ticket_filter_for_project_all_tickets, timeline_kind_label,
};
pub use usage::{
    AgentUsage, AntigravityGroup, AntigravityLimit, AntigravityUsage, ClaudeUsage, CodexBucket,
    CodexUsage, CodexWindow, UsageMeterTone, UsageMeterView, UsageRowView, UsageWindow,
    build_usage_card_rows, usage_error_reason,
};
pub use release::{
    DeployRule, LIVE_RELEASE_STATUSES, ReleaseCandidate, RuleProd, RuleStaging,
    build_release_candidates, bump_tone, diff_verdict_meta, is_live_release,
    latest_pr_for_ticket, live_release_of, note_level_meta, parse_deploy_rules, parse_diff_items,
    parse_release_prs, pending_diff_items, preview_next_version, release_at_from_state,
    release_bump, release_status_meta,
};
pub use request_slot::{RequestSeq, RequestSlot, RequestToken};
pub use profile::{
    ApiClientConfig, ConfigBackend, DEFAULT_ALWAYS_SHOW_TRAY_ICON, DEFAULT_KEYRING_SERVICE,
    DEFAULT_MINIMIZE_TO_TRAY, DEFAULT_NATIVE_NOTIFICATIONS_ENABLED, DEFAULT_THEME_ID,
    DEFAULT_UI_SCALE_PERCENT, FileConfigBackend, FileTokenStore, KeyringTokenStore,
    MAX_UI_SCALE_PERCENT, MIN_UI_SCALE_PERCENT, MemoryConfigBackend, MemoryTokenStore,
    ProfileColor, ProfileStore, ServerProfile, TokenStore, UI_SCALE_STEP_PERCENT,
    UpsertProfileInput, format_profile_host, is_loopback_url, normalize_profile_url,
    normalize_theme_id, normalize_ui_scale_percent, sort_projects_with_stars, step_ui_scale_down,
    step_ui_scale_up,
};
pub use session::{ActiveProfileSession, ActiveProfileStreamEvent};
pub use settings::{
    AGENT_ROLE_CHAT, AGENT_ROLES, AgentAccount, AgentAccounts, AgentFallbackClearResponse,
    AgentFallbackConf,
    AgentFallbackCooldown, AgentFallbackStatus, AgentInstructionFileResponse, AgentLoginState,
    AgentModel, AgentModelsState, AgentPreviewPoolEffortSource, AgentPreviewPoolItem,
    AgentPreviewRequest, AgentPreviewResolution, AgentPreviewResponse, AgentPreviewSource,
    AgentPreviewSources, AgentPreviewValues, AsanaStatus, AsanaWorkspace, BackupInfo, CheckCmd, ConfigBundle,
    ConfigChange, ConfigRepoInfo, ConfigSaveFlow, ConfigSavePhase, ConfigSaveResponse, ConfigState,
    DEFAULT_AGENT_FALLBACK_COOLDOWN_MIN, DEFAULT_AGENT_FALLBACK_ORDER,
    DEFAULT_AGENT_FALLBACK_THRESHOLD, DEFAULT_OWNER_NAME, DEFAULT_STALL_ENABLED,
    DEFAULT_STALL_IDLE_MIN, DEFAULT_STALL_REPEAT_COUNT, DEFAULT_STALL_TOOL_MIN,
    DockerUpdateState, GitHubDevice,
    GitHubDevicePollResult, GitHubStatus, GlobalCheckConf, GlobalConf, GlobalDeployConf,
    GlobalReleaseConf, GlobalReviewConf, GlobalStallConf, GlobalUpdateConf, LanSession, LanShareResponse, LanStatus,
    McpMutationRequest, McpServer, McpServerList, ModeCheck, ModeInfo, ModePreviewResponse,
    ModeStartResponse, ModeState, NotionAccounts, NotionChoice, NotionConnectResponse,
    NotionConnection, NotionFilters, NotionPreview, NotionPreviewTicket, NotionProperty,
    NotificationsGlobalConf, PendingConfigSave, ProjectConf, ProjectRepoEntry, RepoConf,
    RepoDeployEcs, RepoDeployProd, RepoDeployRule, RepoDeployStaging, RepoDevConf, RepoReviewConf,
    ServerUpdateInfo, ServerUpdateJobRef, ServerUpdateStartResponse, SkillActionRequest,
    SkillDetail, SkillEntry, SkillLocation, SkillsInventory, TrialResult, TrialRun, TunnelStatus,
    UpdateLogEnd, UpdateReleaseNote, agent_role_label, diff_json_object,
    extract_config_validation_errors,
    hideable_project_candidates, move_fallback_provider, normalize_cors_origin_input,
    normalize_stall_conf,
    parse_mode_log_end, parse_update_log_end, project_repo_add_candidates,
    repo_dependency_candidates, serialize_repo_draft, validate_notion_filters,
};
pub use sse::{
    ChatBtwStream, ChatStream, DashboardStream, GlobalChatStream, RunStream, SseParser, SseStream,
    parse_btw_event, parse_chat_event, parse_dashboard_event, parse_global_chat_event,
    parse_run_stream_event,
};
pub use types::*;
pub use updater::{
    AppUpdater, DEFAULT_GITHUB_API_BASE, DEFAULT_RELEASES_PER_PAGE, DEFAULT_RELEASES_REPO,
    DESKTOP_CHECKSUM_ASSET_NAMES, DesktopPlatform, DesktopUpdateRelease, DownloadProgress,
    DownloadedUpdate, GitHubRelease, GitHubReleaseAsset, ReleaseAssetInfo, UpdateCheckResult,
    UpdateInstallPlan, apply_downloaded_update, build_macos_replace_script,
    build_windows_portable_replace_script, check_dir_writable, compute_file_sha256,
    expected_sha256_for_asset, is_newer_version, is_windows_msi_install_path,
    locate_macos_app_bundle, parse_sha256_sums, plan_macos_app_replace, plan_windows_msi_install,
    plan_windows_portable_replace, preflight_update_install, select_latest_desktop_release,
    summarize_release_notes, verify_file_sha256,
};
