use crate::shell::DesktopShell;
use crate::theme::TpPalette;
use crate::ui::{
    HorizontalScrollRow, PillTone, SegmentedOption, card_min_width_px, pill_badge,
    segmented_control, table_min_width, text_badge_size, text_secondary_size,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, Icon, IconName, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, BorderStyle, Bounds, Context, Corners, Edges, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, PathBuilder, Point, SharedString,
    StatefulInteractiveElement as _, Styled as _, canvas, div, fill, hsla, point,
    prelude::FluentBuilder as _, px, quad, rems, size,
};
use std::collections::{HashMap, HashSet};
use tokio::task::AbortHandle;
use tp_core::{
    BarInput, MODEL_EVAL_BENCH_RADAR_AXES, MODEL_EVAL_LOW_SAMPLE_THRESHOLD, ModelEvalAxis,
    ModelEvalBenchModelScore, ModelEvalBenchSortKey, ModelEvalCandidate,
    ModelEvalCandidateCatalog, ModelEvalCaseResult, ModelEvalCaseRow, ModelEvalDays,
    ModelEvalLiveEntry, ModelEvalLiveResponse, ModelEvalLiveSortKey, ModelEvalRole,
    ModelEvalRunDetail, ModelEvalRunStatus, ModelEvalRunSummary, ModelEvalSortDir,
    ModelEvalSuite, ModelEvalSuitesResponse, RadarPolygon, RequestSlot, ScatterInput,
    bench_score_radar_polygon, best_metric_index, candidate_key, format_candidate_label,
    format_eval_duration, format_eval_percent, format_eval_score, format_eval_tokens,
    live_entry_radar_polygon, normalize_bars, normalize_scatter_points, radar_axis_endpoints,
    toggle_selected_model_key,
};

pub const MAX_BENCHMARK_CANDIDATES: usize = 20;

pub const LIVE_DAYS_OPTIONS: [ModelEvalDays; 4] = [
    ModelEvalDays::Days(14),
    ModelEvalDays::Days(30),
    ModelEvalDays::Days(90),
    ModelEvalDays::All,
];

const CHART_CARD_PADDING_PX: f32 = 16.0;
const CHART_CARD_BORDER_PX: f32 = 1.0;
const RADAR_BOX_W: f32 = 320.0;
const RADAR_BOX_H: f32 = 276.0;
const RADAR_PADDING: f32 = 48.0;
const RADAR_CARD_MIN_W: f32 =
    card_min_width_px(RADAR_BOX_W, CHART_CARD_PADDING_PX, CHART_CARD_BORDER_PX);

const SCATTER_BOX_W: f32 = 400.0;
const SCATTER_BOX_H: f32 = 250.0;
const SCATTER_CARD_MIN_W: f32 =
    card_min_width_px(SCATTER_BOX_W, CHART_CARD_PADDING_PX, CHART_CARD_BORDER_PX);

const DETAIL_TABLE_MODEL_COL_PX: f32 = 210.0;
const DETAIL_TABLE_METRIC_COL_PX: f32 = 92.0;
const DETAIL_TABLE_ROW_PX: f32 = 12.0;

const CASE_MATRIX_CASE_COL_PX: f32 = 230.0;
const CASE_MATRIX_SUITE_COL_PX: f32 = 100.0;
const CASE_MATRIX_VERDICT_COL_PX: f32 = 110.0;
const CASE_MATRIX_CAND_COL_PX: f32 = 150.0;
const CASE_MATRIX_ROW_PX: f32 = 12.0;

fn detail_table_min_width_px(metric_col_count: usize) -> f32 {
    let mut cols = Vec::with_capacity(metric_col_count + 1);
    cols.push(DETAIL_TABLE_MODEL_COL_PX);
    cols.resize(metric_col_count + 1, DETAIL_TABLE_METRIC_COL_PX);
    table_min_width(&cols, 0.0, DETAIL_TABLE_ROW_PX)
}

fn case_matrix_min_width_px(candidate_count: usize) -> f32 {
    let mut cols = Vec::with_capacity(candidate_count + 3);
    cols.push(CASE_MATRIX_CASE_COL_PX);
    cols.push(CASE_MATRIX_SUITE_COL_PX);
    cols.push(CASE_MATRIX_VERDICT_COL_PX);
    cols.resize(candidate_count + 3, CASE_MATRIX_CAND_COL_PX);
    table_min_width(&cols, 0.0, CASE_MATRIX_ROW_PX)
}

pub const BENCHMARK_FORMULA: &str = "종합 점수 = 100 × (0.45 × 정확도 + 0.25 × 재현율 + 0.20 × 특이도(1 - FP율) + 0.10 × 형식 준수율). 5축 레이더의 효율성 축은 선택된 모델 중 최소 평균 토큰·소요시간 대비 상대 비율 평균(0~100)으로 정규화해요.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModelEvalMode {
    #[default]
    Live,
    Benchmark,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchmarkCatalogOption {
    pub key: String,
    pub tool: String,
    pub model: String,
    pub effort: String,
    pub ultracode: bool,
    pub label: String,
    pub available: bool,
    pub in_current_run: bool,
}

impl BenchmarkCatalogOption {
    pub fn to_candidate(&self) -> ModelEvalCandidate {
        ModelEvalCandidate::new(&self.tool, &self.model, &self.effort, self.ultracode)
    }
}

#[derive(Debug, Clone)]
pub struct RankedLiveEntry<'a> {
    pub entry: &'a ModelEvalLiveEntry,
    pub radar: HashMap<String, Option<f64>>,
    pub score: Option<f64>,
    pub rank: Option<usize>,
    pub color_index: usize,
}

#[derive(Debug, Clone)]
pub struct RankedBenchScore<'a> {
    pub score_row: &'a ModelEvalBenchModelScore,
    pub efficiency: Option<f64>,
    pub rank: Option<usize>,
    pub color_index: usize,
}

#[derive(Clone)]
struct ChartSeries {
    key: String,
    label: String,
    color_index: usize,
    radar: HashMap<String, Option<f64>>,
    polygon: RadarPolygon,
    score: Option<f64>,
    avg_tokens: Option<f64>,
    n: i64,
}

struct BarMetricDef {
    key: String,
    label: String,
    raw_by_key: HashMap<String, String>,
}

pub struct ModelEvalViewState {
    pub mode: ModelEvalMode,

    // Live mode state
    pub role: ModelEvalRole,
    pub days: ModelEvalDays,
    pub live_response: Option<ModelEvalLiveResponse>,
    pub live_loading: bool,
    pub live_error: Option<String>,
    /// `None` means default selection (sufficient-sample models only, or low-sample fallback if none).
    pub live_selected_override: Option<HashSet<String>>,
    /// `None` means auto (expanded only when all available models are low-sample).
    pub live_low_sample_expanded: Option<bool>,
    pub live_sort_key: ModelEvalLiveSortKey,
    pub live_sort_dir: ModelEvalSortDir,
    pub live_req: RequestSlot<()>,

    // Benchmark mode state
    pub suites_response: Option<ModelEvalSuitesResponse>,
    pub suites_loading: bool,
    pub suites_error: Option<String>,
    pub suites_initialized: bool,
    pub selected_suites: HashSet<String>,
    pub suites_req: RequestSlot<()>,

    pub selected_candidates: HashSet<String>,
    pub candidates_initialized: bool,

    pub runs: Vec<ModelEvalRunSummary>,
    pub runs_loaded: bool,
    pub runs_loading: bool,
    pub runs_error: Option<String>,
    pub runs_req: RequestSlot<()>,

    pub selected_run_id: Option<i64>,
    pub active_run_detail: Option<ModelEvalRunDetail>,
    pub run_detail_loading: bool,
    pub run_detail_error: Option<String>,
    pub run_detail_req: RequestSlot<i64>,

    pub bench_sort_key: ModelEvalBenchSortKey,
    pub bench_sort_dir: ModelEvalSortDir,
    pub expanded_case_id: Option<String>,
    pub run_picker_open: bool,

    pub starting: bool,
    pub stopping: bool,
    pub action_error: Option<String>,
    pub start_req: RequestSlot<()>,
    pub stop_req: RequestSlot<i64>,

    // Polling
    pub poll_slot: RequestSlot<Option<i64>>,
    pub poll_abort: Option<AbortHandle>,

    // Shared UI interaction
    pub hovered_model_key: Option<String>,
}

impl Default for ModelEvalViewState {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelEvalViewState {
    pub fn new() -> Self {
        Self {
            mode: ModelEvalMode::Live,
            role: ModelEvalRole::Work,
            days: ModelEvalDays::Days(30),
            live_response: None,
            live_loading: false,
            live_error: None,
            live_selected_override: None,
            live_low_sample_expanded: None,
            live_sort_key: ModelEvalLiveSortKey::Score,
            live_sort_dir: ModelEvalSortDir::Desc,
            live_req: RequestSlot::new(),

            suites_response: None,
            suites_loading: false,
            suites_error: None,
            suites_initialized: false,
            selected_suites: HashSet::new(),
            suites_req: RequestSlot::new(),

            selected_candidates: HashSet::new(),
            candidates_initialized: false,

            runs: Vec::new(),
            runs_loaded: false,
            runs_loading: false,
            runs_error: None,
            runs_req: RequestSlot::new(),

            selected_run_id: None,
            active_run_detail: None,
            run_detail_loading: false,
            run_detail_error: None,
            run_detail_req: RequestSlot::new(),

            bench_sort_key: ModelEvalBenchSortKey::Score,
            bench_sort_dir: ModelEvalSortDir::Desc,
            expanded_case_id: None,
            run_picker_open: false,

            starting: false,
            stopping: false,
            action_error: None,
            start_req: RequestSlot::new(),
            stop_req: RequestSlot::new(),

            poll_slot: RequestSlot::new(),
            poll_abort: None,

            hovered_model_key: None,
        }
    }

    pub fn abort_poll(&mut self) {
        self.poll_slot.invalidate();
        if let Some(handle) = self.poll_abort.take() {
            handle.abort();
        }
    }

    pub fn leave_view(&mut self) {
        self.abort_poll();
        self.live_req.invalidate();
        self.suites_req.invalidate();
        self.runs_req.invalidate();
        self.run_detail_req.invalidate();
        self.start_req.invalidate();
        self.stop_req.invalidate();
        self.live_loading = false;
        self.suites_loading = false;
        self.runs_loading = false;
        self.run_detail_loading = false;
        self.starting = false;
        self.stopping = false;
        self.hovered_model_key = None;
        self.run_picker_open = false;
    }

    pub fn reset_for_profile_switch(&mut self) {
        self.abort_poll();
        let mode = self.mode;
        *self = Self::new();
        self.mode = mode;
    }

    pub fn active_run_id(&self) -> Option<i64> {
        if let Some(id) = self.selected_run_id
            && self.runs.iter().any(|r| r.id == id)
        {
            return Some(id);
        }
        self.runs.first().map(|r| r.id)
    }

    pub fn active_run_summary(&self) -> Option<&ModelEvalRunSummary> {
        let id = self.active_run_id()?;
        self.active_run_detail
            .as_ref()
            .filter(|d| d.run.id == id)
            .map(|d| &d.run)
            .or_else(|| self.runs.iter().find(|r| r.id == id))
    }

    pub fn has_running_benchmark(&self) -> bool {
        self.runs.iter().any(|r| r.status.is_running())
            || self
                .active_run_detail
                .as_ref()
                .is_some_and(|d| d.run.status.is_running())
    }

    pub fn needs_active_run_detail_refresh(&self, run_id: i64) -> bool {
        let Some(detail) = self.active_run_detail.as_ref() else {
            return true;
        };
        if detail.run.id != run_id {
            return true;
        }
        let Some(latest) = self.runs.iter().find(|r| r.id == run_id) else {
            return false;
        };
        model_eval_run_detail_needs_refresh(&detail.run, latest)
    }

    pub fn effective_live_selected(&self) -> HashSet<String> {
        let Some(resp) = self.live_response.as_ref() else {
            return HashSet::new();
        };
        resolve_live_effective_selection(&resp.models, self.live_selected_override.as_ref())
    }

    pub fn effective_live_low_sample_expanded(&self) -> bool {
        let Some(resp) = self.live_response.as_ref() else {
            return false;
        };
        resolve_live_low_sample_expanded(&resp.models, self.live_low_sample_expanded)
    }

    pub fn toggle_live_low_sample_expanded(&mut self) {
        let next = !self.effective_live_low_sample_expanded();
        self.live_low_sample_expanded = Some(next);
    }

    pub fn initialize_suites_if_needed(&mut self) {
        if self.suites_initialized {
            return;
        }
        if let Some(resp) = self.suites_response.as_ref()
            && !resp.suites.is_empty()
        {
            self.selected_suites = resp.suites.iter().map(|s| s.id.clone()).collect();
            self.suites_initialized = true;
        }
    }

    pub fn initialize_candidates_if_needed(&mut self) {
        if self.candidates_initialized {
            return;
        }
        let catalog = self.suites_response.as_ref().map(|r| &r.candidates);
        let run_candidates = self
            .active_run_summary()
            .map(|r| r.candidates.as_slice())
            .unwrap_or(&[]);
        let options = build_benchmark_catalog_options(catalog, run_candidates);
        if options.is_empty() {
            return;
        }
        if !run_candidates.is_empty() {
            self.selected_candidates = run_candidates.iter().map(|c| c.key.clone()).collect();
            self.candidates_initialized = true;
            return;
        }
        if self.runs_loaded {
            let mut picked: Vec<String> = options
                .iter()
                .filter(|o| o.available)
                .take(2)
                .map(|o| o.key.clone())
                .collect();
            if picked.is_empty() {
                picked = options.iter().take(2).map(|o| o.key.clone()).collect();
            }
            self.selected_candidates = picked.into_iter().collect();
            self.candidates_initialized = true;
        }
    }
}

// ------------------------------------------------------------ Pure Helpers & Colors

/// Returns `true` when the cached run detail is stale relative to the latest
/// run summary returned by `/api/model-eval/runs` (status, progress, completion,
/// error, or still running while returning to the view).
///
/// Compares the fields shared by both `/api/model-eval/runs` and `/api/model-eval/run`
/// (`list_runs` also attaches `best_score`/`candidate_summaries` that `get_run_detail` omits).
pub fn model_eval_run_detail_needs_refresh(
    cached: &ModelEvalRunSummary,
    latest: &ModelEvalRunSummary,
) -> bool {
    cached.id != latest.id
        || cached.status != latest.status
        || cached.completed_tasks != latest.completed_tasks
        || cached.total_tasks != latest.total_tasks
        || cached.finished_at != latest.finished_at
        || cached.error != latest.error
        || latest.status.is_running()
}

fn with_alpha(color: Hsla, alpha: f32) -> Hsla {
    hsla(color.h, color.s, color.l, alpha.clamp(0.0, 1.0))
}

pub fn series_color_at(palette: &TpPalette, index: usize) -> Hsla {
    let slot = index % 8;
    if palette.is_dark {
        match slot {
            0 => palette.primary_scale.s500,
            1 => palette.success.s500,
            2 => palette.warning.s500,
            3 => palette.danger.s500,
            4 => palette.info.s500,
            5 => palette.secondary_scale.s500,
            6 => palette.primary_scale.s300,
            _ => palette.success.s300,
        }
    } else {
        match slot {
            0 => palette.primary_scale.s600,
            1 => palette.success.s600,
            2 => palette.warning.s600,
            3 => palette.danger.s500,
            4 => palette.info.s600,
            5 => palette.secondary_scale.s600,
            6 => palette.primary_scale.s400,
            _ => palette.success.s400,
        }
    }
}

pub fn format_eval_decimal(val: Option<f64>, digits: usize) -> String {
    match val.filter(|v| v.is_finite()) {
        Some(v) => format!("{v:.digits$}"),
        None => "—".to_string(),
    }
}

pub fn build_benchmark_catalog_options(
    catalog: Option<&ModelEvalCandidateCatalog>,
    run_candidates: &[ModelEvalCandidate],
) -> Vec<BenchmarkCatalogOption> {
    let mut out: Vec<BenchmarkCatalogOption> = Vec::new();
    let mut index_by_key: HashMap<String, usize> = HashMap::new();
    let run_keys: HashSet<&str> = run_candidates.iter().map(|c| c.key.as_str()).collect();

    if let Some(cat) = catalog {
        for tool in &cat.tools {
            let available = cat.available.get(tool).copied().unwrap_or(false);
            let models = cat.models.get(tool).map(Vec::as_slice).unwrap_or(&[]);
            let fallback_efforts = cat.efforts.get(tool).map(Vec::as_slice).unwrap_or(&[]);
            if models.is_empty() {
                let efforts: Vec<&str> = if fallback_efforts.is_empty() {
                    vec![""]
                } else {
                    fallback_efforts.iter().map(String::as_str).collect()
                };
                for effort in efforts {
                    let key = candidate_key(tool, "", effort, false);
                    if index_by_key.contains_key(&key) {
                        continue;
                    }
                    let idx = out.len();
                    index_by_key.insert(key.clone(), idx);
                    out.push(BenchmarkCatalogOption {
                        in_current_run: run_keys.contains(key.as_str()),
                        key,
                        tool: tool.clone(),
                        model: String::new(),
                        effort: effort.to_string(),
                        ultracode: false,
                        label: format_candidate_label(tool, "", effort, false),
                        available,
                    });
                }
                continue;
            }
            for model in models {
                let efforts: Vec<&str> = if !model.efforts.is_empty() {
                    model.efforts.iter().map(String::as_str).collect()
                } else if !fallback_efforts.is_empty() {
                    fallback_efforts.iter().map(String::as_str).collect()
                } else {
                    vec![""]
                };
                for effort in efforts {
                    let key = candidate_key(tool, &model.id, effort, false);
                    if index_by_key.contains_key(&key) {
                        continue;
                    }
                    let idx = out.len();
                    index_by_key.insert(key.clone(), idx);
                    out.push(BenchmarkCatalogOption {
                        in_current_run: run_keys.contains(key.as_str()),
                        key,
                        tool: tool.clone(),
                        model: model.id.clone(),
                        effort: effort.to_string(),
                        ultracode: false,
                        label: format_candidate_label(tool, &model.id, effort, false),
                        available,
                    });
                }
            }
        }
    }

    for rc in run_candidates {
        let key = if rc.key.is_empty() {
            candidate_key(&rc.tool, &rc.model, &rc.effort, rc.ultracode)
        } else {
            rc.key.clone()
        };
        if let Some(&idx) = index_by_key.get(&key) {
            out[idx].in_current_run = true;
            continue;
        }
        let available = catalog
            .and_then(|c| c.available.get(&rc.tool))
            .copied()
            .unwrap_or(true);
        let idx = out.len();
        index_by_key.insert(key.clone(), idx);
        out.push(BenchmarkCatalogOption {
            key,
            tool: rc.tool.clone(),
            model: rc.model.clone(),
            effort: rc.effort.clone(),
            ultracode: rc.ultracode,
            label: rc.display_label(),
            available,
            in_current_run: true,
        });
    }

    out
}

pub fn partition_live_models(
    models: &[ModelEvalLiveEntry],
) -> (Vec<&ModelEvalLiveEntry>, Vec<&ModelEvalLiveEntry>) {
    let mut sufficient = Vec::new();
    let mut low_sample = Vec::new();
    for m in models {
        if m.low_sample {
            low_sample.push(m);
        } else {
            sufficient.push(m);
        }
    }
    (sufficient, low_sample)
}

pub fn resolve_live_default_selection(models: &[ModelEvalLiveEntry]) -> HashSet<String> {
    let (sufficient, low_sample) = partition_live_models(models);
    let defaults = if !sufficient.is_empty() {
        sufficient
    } else {
        low_sample
    };
    defaults.into_iter().map(|m| m.key.clone()).collect()
}

pub fn resolve_live_effective_selection(
    models: &[ModelEvalLiveEntry],
    override_set: Option<&HashSet<String>>,
) -> HashSet<String> {
    match override_set {
        None => resolve_live_default_selection(models),
        Some(ov) => models
            .iter()
            .filter(|m| ov.contains(&m.key))
            .map(|m| m.key.clone())
            .collect(),
    }
}

pub fn resolve_live_low_sample_expanded(
    models: &[ModelEvalLiveEntry],
    expanded_override: Option<bool>,
) -> bool {
    if let Some(expanded) = expanded_override {
        return expanded;
    }
    let (sufficient, low_sample) = partition_live_models(models);
    sufficient.is_empty() && !low_sample.is_empty()
}

pub fn resolve_live_select_all_target(
    models: &[ModelEvalLiveEntry],
    low_sample_expanded: bool,
) -> (HashSet<String>, bool) {
    let (sufficient, _) = partition_live_models(models);
    if !low_sample_expanded && !sufficient.is_empty() {
        return (sufficient.into_iter().map(|m| m.key.clone()).collect(), true);
    }
    (models.iter().map(|m| m.key.clone()).collect(), false)
}

fn round1(val: f64) -> f64 {
    (val * 10.0).round() / 10.0
}

fn live_metric_value(entry: &ModelEvalLiveEntry, metric: &str) -> Option<f64> {
    match metric {
        "first_pass_rate" => entry.first_pass_rate,
        "avg_rework" => entry.avg_rework,
        "intervention_rate" => entry.intervention_rate,
        "ci_pass_rate" => entry.ci_pass_rate,
        "findings_per_pr" => entry.findings_per_pr,
        "override_rate" => entry.override_rate,
        "miss_rate" => entry.miss_rate,
        "findings_per_review" => entry.findings_per_review,
        "new_tokens_mean" => entry.new_tokens_mean,
        "duration_s_mean" => entry.duration_s_mean,
        _ => None,
    }
    .filter(|v| v.is_finite())
}

pub fn rank_live_entries<'a>(
    entries: &'a [ModelEvalLiveEntry],
    axes: &[ModelEvalAxis],
    selected: &HashSet<String>,
    color_index_by_key: &HashMap<String, usize>,
) -> Vec<RankedLiveEntry<'a>> {
    let filtered: Vec<&'a ModelEvalLiveEntry> = entries
        .iter()
        .filter(|e| selected.contains(&e.key))
        .collect();
    if filtered.is_empty() {
        return Vec::new();
    }

    let mut mins: HashMap<&str, f64> = HashMap::new();
    let mut maxs: HashMap<&str, f64> = HashMap::new();
    for axis in axes {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        let mut any = false;
        for entry in &filtered {
            if let Some(v) = live_metric_value(entry, &axis.metric) {
                lo = lo.min(v);
                hi = hi.max(v);
                any = true;
            }
        }
        if any {
            mins.insert(axis.metric.as_str(), lo);
            maxs.insert(axis.metric.as_str(), hi);
        }
    }

    let mut scored: Vec<RankedLiveEntry<'a>> = filtered
        .into_iter()
        .map(|entry| {
            let (radar, score) = if axes.is_empty() {
                (
                    entry.radar.iter().map(|(k, v)| (k.clone(), *v)).collect(),
                    entry.score.filter(|v| v.is_finite()),
                )
            } else {
                let mut radar = HashMap::with_capacity(axes.len());
                let mut weighted_sum = 0.0_f64;
                let mut weight_total = 0.0_f64;
                for axis in axes {
                    let raw = live_metric_value(entry, &axis.metric);
                    let axis_score = raw.and_then(|v| match axis.method.as_str() {
                        "rate" => Some((v * 100.0).clamp(0.0, 100.0)),
                        "inverse_rate" => Some(((1.0 - v) * 100.0).clamp(0.0, 100.0)),
                        "min_ratio" => {
                            let lo = mins.get(axis.metric.as_str()).copied().unwrap_or(0.0);
                            if v <= 0.0 {
                                Some(100.0)
                            } else if lo <= 0.0 {
                                Some(0.0)
                            } else {
                                Some(((lo / v) * 100.0).clamp(0.0, 100.0))
                            }
                        }
                        "max_ratio" => {
                            let hi = maxs.get(axis.metric.as_str()).copied().unwrap_or(0.0);
                            if hi <= 0.0 {
                                Some(0.0)
                            } else {
                                Some(((v / hi) * 100.0).clamp(0.0, 100.0))
                            }
                        }
                        _ => entry.radar.get(&axis.key).copied().flatten(),
                    });
                    if let Some(sc) = axis_score.filter(|v| v.is_finite()) {
                        let rounded = round1(sc);
                        radar.insert(axis.key.clone(), Some(rounded));
                        weighted_sum += rounded * axis.weight;
                        weight_total += axis.weight;
                    } else {
                        radar.insert(axis.key.clone(), None);
                    }
                }
                let score = (weight_total > 0.0).then(|| round1(weighted_sum / weight_total));
                (radar, score)
            };
            RankedLiveEntry {
                entry,
                radar,
                score,
                rank: None,
                color_index: color_index_by_key.get(&entry.key).copied().unwrap_or(0),
            }
        })
        .collect();

    scored.sort_by(|a, b| {
        let cmp = match (a.score, b.score) {
            (Some(x), Some(y)) => y.total_cmp(&x),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        };
        cmp.then_with(|| b.entry.n.cmp(&a.entry.n))
            .then_with(|| a.entry.key.cmp(&b.entry.key))
    });

    let mut prev_score: Option<f64> = None;
    let mut prev_rank = 0usize;
    for (idx, item) in scored.iter_mut().enumerate() {
        if let Some(sc) = item.score {
            let rank = if prev_score.is_some_and(|p| (sc - p).abs() < 1e-6) {
                prev_rank
            } else {
                idx + 1
            };
            prev_score = Some(sc);
            prev_rank = rank;
            item.rank = Some(rank);
        }
    }
    scored
}

pub fn rank_bench_scores<'a>(
    scores: &'a [ModelEvalBenchModelScore],
    selected: &HashSet<String>,
    color_index_by_key: &HashMap<String, usize>,
) -> Vec<RankedBenchScore<'a>> {
    let filtered: Vec<&'a ModelEvalBenchModelScore> = scores
        .iter()
        .filter(|s| selected.contains(&s.key))
        .collect();
    if filtered.is_empty() {
        return Vec::new();
    }

    let min_tok = filtered
        .iter()
        .filter_map(|s| s.avg_tokens.filter(|v| v.is_finite() && *v > 0.0))
        .reduce(f64::min);
    let min_dur = filtered
        .iter()
        .filter_map(|s| s.avg_duration_s.filter(|v| v.is_finite() && *v > 0.0))
        .reduce(f64::min);

    let mut scored: Vec<RankedBenchScore<'a>> = filtered
        .into_iter()
        .map(|score_row| {
            let mut eff_parts = Vec::with_capacity(2);
            if let (Some(lo), Some(val)) = (
                min_tok,
                score_row.avg_tokens.filter(|v| v.is_finite() && *v > 0.0),
            ) {
                eff_parts.push(((lo / val) * 100.0).clamp(0.0, 100.0));
            }
            if let (Some(lo), Some(val)) = (
                min_dur,
                score_row
                    .avg_duration_s
                    .filter(|v| v.is_finite() && *v > 0.0),
            ) {
                eff_parts.push(((lo / val) * 100.0).clamp(0.0, 100.0));
            }
            let efficiency = if !eff_parts.is_empty() {
                Some(round1(eff_parts.iter().sum::<f64>() / eff_parts.len() as f64))
            } else {
                score_row.radar.get("efficiency").copied()
            };
            RankedBenchScore {
                score_row,
                efficiency,
                rank: None,
                color_index: color_index_by_key
                    .get(&score_row.key)
                    .copied()
                    .unwrap_or(0),
            }
        })
        .collect();

    scored.sort_by(|a, b| {
        let cmp = match (
            a.score_row.score.filter(|v| v.is_finite()),
            b.score_row.score.filter(|v| v.is_finite()),
        ) {
            (Some(x), Some(y)) => y.total_cmp(&x),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        };
        cmp.then_with(|| b.score_row.completed_cases.cmp(&a.score_row.completed_cases))
            .then_with(|| a.score_row.key.cmp(&b.score_row.key))
    });

    let mut prev_score: Option<f64> = None;
    let mut prev_rank = 0usize;
    for (idx, item) in scored.iter_mut().enumerate() {
        if let Some(sc) = item.score_row.score.filter(|v| v.is_finite()) {
            let rank = if prev_score.is_some_and(|p| (sc - p).abs() < 1e-6) {
                prev_rank
            } else {
                idx + 1
            };
            prev_score = Some(sc);
            prev_rank = rank;
            item.rank = Some(rank);
        }
    }
    scored
}

pub fn format_run_option_label(run: &ModelEvalRunSummary) -> String {
    let score = match run.best_score {
        Some(v) if v.is_finite() => format!("최고 {}", format_eval_score(Some(v))),
        _ => "집계 전".to_string(),
    };
    let suites = run.suites.join(", ");
    let date = run
        .started_at
        .get(..16)
        .unwrap_or(&run.started_at)
        .replace('T', " ");
    format!(
        "#{} · {} ({}/{}) · {} · {} · {}",
        run.id,
        run.status.label(),
        run.completed_tasks,
        run.total_tasks,
        score,
        suites,
        date
    )
}

fn live_raw_metric_for_axis(entry: &ModelEvalLiveEntry, metric: &str) -> String {
    let val = match metric {
        "first_pass_rate" => entry.first_pass_rate,
        "avg_rework" => entry.avg_rework,
        "intervention_rate" => entry.intervention_rate,
        "ci_pass_rate" => entry.ci_pass_rate,
        "findings_per_pr" => entry.findings_per_pr,
        "override_rate" => entry.override_rate,
        "miss_rate" => entry.miss_rate,
        "findings_per_review" => entry.findings_per_review,
        "new_tokens_mean" => entry.new_tokens_mean,
        "duration_s_mean" => entry.duration_s_mean,
        _ => None,
    };
    if metric.ends_with("_rate") {
        format_eval_percent(val)
    } else if metric == "new_tokens_mean" {
        format_eval_tokens(val)
    } else if metric == "duration_s_mean" {
        format_eval_duration(val)
    } else {
        format_eval_decimal(val, 2)
    }
}

fn bench_raw_metric_for_axis(row: &ModelEvalBenchModelScore, axis_key: &str) -> String {
    match axis_key {
        "accuracy" => format_eval_percent(row.accuracy),
        "recall" => format_eval_percent(row.recall),
        "specificity" => format_eval_percent(row.fp_rate.map(|fp| 1.0 - fp)),
        "format" => format_eval_percent(row.format_ok_rate),
        "efficiency" => format!(
            "{} / {}",
            format_eval_tokens(row.avg_tokens),
            format_eval_duration(row.avg_duration_s)
        ),
        _ => "—".to_string(),
    }
}

fn is_best_value(values: &[Option<f64>], target: Option<f64>, higher_is_better: bool) -> bool {
    let Some(t) = target.filter(|v| v.is_finite()) else {
        return false;
    };
    let Some(best_idx) = best_metric_index(values, higher_is_better) else {
        return false;
    };
    let Some(best_val) = values[best_idx].filter(|v| v.is_finite()) else {
        return false;
    };
    (t - best_val).abs() < 1e-9
}

fn run_status_to_pill(status: ModelEvalRunStatus) -> PillTone {
    match status {
        ModelEvalRunStatus::Running => PillTone::Info,
        ModelEvalRunStatus::Done => PillTone::Success,
        ModelEvalRunStatus::Stopped => PillTone::Warning,
        ModelEvalRunStatus::Failed => PillTone::Danger,
        ModelEvalRunStatus::Unknown => PillTone::Neutral,
    }
}

fn case_cell_badge(cell: Option<&ModelEvalCaseResult>) -> (&'static str, PillTone) {
    match cell {
        None => ("대기", PillTone::Neutral),
        Some(c) if c.error.as_deref().is_some_and(|e| !e.trim().is_empty()) => {
            ("ERROR", PillTone::Danger)
        }
        Some(c) if c.passed => ("PASS", PillTone::Success),
        Some(_) => ("FAIL", PillTone::Danger),
    }
}

fn bench_axes_vec() -> Vec<ModelEvalAxis> {
    MODEL_EVAL_BENCH_RADAR_AXES
        .iter()
        .map(|(k, label)| ModelEvalAxis {
            key: (*k).to_string(),
            label: (*label).to_string(),
            ..Default::default()
        })
        .collect()
}

// ------------------------------------------------------------ Entry Point

pub fn render_model_eval_section(
    shell: &DesktopShell,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.model_eval_state;

    let mode_options = vec![
        SegmentedOption::new(ModelEvalMode::Live, "실운영 비교"),
        SegmentedOption::new(ModelEvalMode::Benchmark, "벤치마크 실행"),
    ];

    let header = h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .text_xl()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child("모델 평가"),
                )
                .child(pill_badge(
                    if st.mode == ModelEvalMode::Live {
                        "실운영 기록"
                    } else {
                        "골든셋 벤치마크"
                    },
                    PillTone::Neutral,
                    palette,
                    None,
                )),
        )
        .child(segmented_control(
            "model-eval-mode-seg",
            &mode_options,
            &st.mode,
            palette,
            {
                let view = cx.entity().downgrade();
                move |next, _, _, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.set_model_eval_mode(next, cx);
                    });
                }
            },
        ));

    let body: AnyElement = match st.mode {
        ModelEvalMode::Live => render_live_section(shell, palette, cx),
        ModelEvalMode::Benchmark => render_benchmark_section(shell, palette, cx),
    };

    v_flex()
        .w_full()
        .gap_4()
        .child(header)
        .child(body)
        .into_any_element()
}

// ------------------------------------------------------------ Live Section

fn render_live_section(
    shell: &DesktopShell,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.model_eval_state;

    let role_options = vec![
        SegmentedOption::new(ModelEvalRole::Work, "작업 (work)"),
        SegmentedOption::new(ModelEvalRole::Review, "리뷰 (review)"),
    ];
    let days_options: Vec<SegmentedOption<ModelEvalDays>> = LIVE_DAYS_OPTIONS
        .iter()
        .map(|d| SegmentedOption::new(*d, d.label()))
        .collect();

    let control_bar = h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_3()
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .child(segmented_control(
                    "model-eval-role-seg",
                    &role_options,
                    &st.role,
                    palette,
                    {
                        let view = cx.entity().downgrade();
                        move |next, _, _, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.set_model_eval_role(next, cx);
                            });
                        }
                    },
                ))
                .child(segmented_control(
                    "model-eval-days-seg",
                    &days_options,
                    &st.days,
                    palette,
                    {
                        let view = cx.entity().downgrade();
                        move |next, _, _, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.set_model_eval_days(next, cx);
                            });
                        }
                    },
                )),
        )
        .child(
            Button::new("model-eval-live-refresh")
                .icon(IconName::RefreshCw)
                .label("새로고침")
                .small()
                .outline()
                .disabled(st.live_loading)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.fetch_model_eval_live(cx);
                })),
        );

    let mut col = v_flex().w_full().gap_4().child(control_bar);

    if let Some(err) = st.live_error.as_deref() {
        col = col.child(eval_banner(
            format!("실운영 모델 평가를 불러오지 못했어요: {err}"),
            true,
            palette,
        ));
    }

    let Some(resp) = st.live_response.as_ref() else {
        if st.live_error.is_none() {
            col = col.child(eval_banner("실운영 모델 평가 데이터를 불러오는 중…", false, palette));
        }
        return col.into_any_element();
    };

    if resp.models.is_empty() {
        let role_label = if resp.role == ModelEvalRole::Work {
            "작업"
        } else {
            "리뷰"
        };
        col = col.child(eval_empty_card(
            format!(
                "선택한 기간에 완료된 {role_label} 실행 기록이 없어요. 기간을 넓히거나 벤치마크 실행 모드를 사용해 보세요."
            ),
            palette,
        ));
        return col.into_any_element();
    }

    let color_index_by_key: HashMap<String, usize> = resp
        .models
        .iter()
        .enumerate()
        .map(|(i, m)| (m.key.clone(), i))
        .collect();
    let effective_selected = st.effective_live_selected();
    let ranked = rank_live_entries(&resp.models, &resp.axes, &effective_selected, &color_index_by_key);
    let threshold = if resp.low_sample_threshold > 0 {
        resp.low_sample_threshold
    } else {
        MODEL_EVAL_LOW_SAMPLE_THRESHOLD
    };

    // Selector chips
    let to_chip = |m: &ModelEvalLiveEntry| ModelChipData {
        key: m.key.clone(),
        label: m.display_label(),
        tool: m.tool.clone().unwrap_or_else(|| "unknown".to_string()),
        sublabel: Some(format!("n={}", m.n)),
        badge: m.low_sample.then(|| "표본 부족".to_string()),
        unavailable: false,
    };
    let (sufficient_models, low_sample_models) = partition_live_models(&resp.models);
    let sufficient_chips: Vec<ModelChipData> = sufficient_models.into_iter().map(to_chip).collect();
    let low_sample_chips: Vec<ModelChipData> = low_sample_models.into_iter().map(to_chip).collect();
    let low_sample_expanded = st.effective_live_low_sample_expanded();
    let (select_all_target, sufficient_only) =
        resolve_live_select_all_target(&resp.models, low_sample_expanded);
    let collapsed_section = (!low_sample_chips.is_empty()).then(|| CollapsedSelectorSection {
        options: &low_sample_chips,
        label: "표본 적은 모델",
        hint: format!("n<{threshold}"),
        expanded: low_sample_expanded,
        empty_notice: Some(format!(
            "충분한 표본 없음 (n≥{threshold}) · 저표본 기본 표시"
        )),
        select_all_label: if sufficient_only {
            "충분한 표본 선택"
        } else {
            "전체 선택"
        },
        select_all_target,
    });

    col = col.child(render_model_selector(
        "비교할 모델 선택",
        "",
        &sufficient_chips,
        collapsed_section,
        &effective_selected,
        &color_index_by_key,
        false,
        None,
        "선택할 수 있는 모델이 없어요.",
        palette,
        cx,
        false,
    ));

    if ranked.is_empty() {
        col = col.child(eval_empty_card(
            "표시할 모델이 없어요. 위 선택기에서 모델을 켜 보세요.",
            palette,
        ));
        return col.into_any_element();
    }

    // Scorecard cards
    let cards: Vec<ScorecardData> = ranked
        .iter()
        .map(|item| {
            let m = item.entry;
            let metrics = if resp.role == ModelEvalRole::Work {
                vec![
                    ("1회 통과율", format_eval_percent(m.first_pass_rate)),
                    ("개입률", format_eval_percent(m.intervention_rate)),
                    ("CI 통과율", format_eval_percent(m.ci_pass_rate)),
                    ("평균 신규 토큰", format_eval_tokens(m.new_tokens_mean)),
                ]
            } else {
                vec![
                    ("오탐(Override)률", format_eval_percent(m.override_rate)),
                    ("누락률", format_eval_percent(m.miss_rate)),
                    ("리뷰당 지적", format_eval_decimal(m.findings_per_review, 2)),
                    ("평균 신규 토큰", format_eval_tokens(m.new_tokens_mean)),
                ]
            };
            ScorecardData {
                key: m.key.clone(),
                label: m.display_label(),
                rank: item.rank,
                score: item.score,
                sample_label: format!("표본 n={}", m.n),
                low_sample: m.low_sample || m.n < threshold,
                threshold,
                color_index: item.color_index,
                metrics,
            }
        })
        .collect();
    col = col.child(render_scorecard_grid(&cards, palette));

    // Charts
    let chart_series: Vec<ChartSeries> = ranked
        .iter()
        .map(|item| {
            let m = item.entry;
            let radar = item.radar.clone();
            let mut recomputed = m.clone();
            recomputed.radar = radar.iter().map(|(k, v)| (k.clone(), *v)).collect();
            let polygon = live_entry_radar_polygon(&recomputed, &resp.axes);
            ChartSeries {
                key: m.key.clone(),
                label: m.display_label(),
                color_index: item.color_index,
                radar,
                polygon,
                score: item.score,
                avg_tokens: m.new_tokens_mean,
                n: m.n,
            }
        })
        .collect();

    let bar_defs: Vec<BarMetricDef> = resp
        .axes
        .iter()
        .map(|axis| {
            let mut raw_by_key = HashMap::new();
            for item in &ranked {
                raw_by_key.insert(
                    item.entry.key.clone(),
                    live_raw_metric_for_axis(item.entry, &axis.metric),
                );
            }
            BarMetricDef {
                key: axis.key.clone(),
                label: axis.label.clone(),
                raw_by_key,
            }
        })
        .collect();

    col = col.child(render_charts_section(
        &resp.axes,
        &chart_series,
        &bar_defs,
        &resp.formula,
        true,
        st.hovered_model_key.as_deref(),
        palette,
        cx,
    ));

    // Detail metrics table
    col = col.child(render_live_detail_table(
        resp.role,
        &ranked,
        st.live_sort_key,
        st.live_sort_dir,
        threshold,
        palette,
        cx,
    ));

    col.into_any_element()
}

// ------------------------------------------------------------ Benchmark Section

fn render_benchmark_section(
    shell: &DesktopShell,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.model_eval_state;
    let mut col = v_flex().w_full().gap_4();

    if let Some(err) = st.suites_error.as_deref() {
        col = col.child(eval_banner(
            format!("벤치마크 정보를 불러오지 못했어요: {err}"),
            true,
            palette,
        ));
    }

    let suites_resp = st.suites_response.as_ref();
    let suites_slice: &[ModelEvalSuite] = suites_resp
        .map(|r| r.suites.as_slice())
        .unwrap_or(&[]);
    let catalog_ref = suites_resp.map(|r| &r.candidates);

    if suites_resp.is_none() && st.suites_error.is_none() {
        col = col.child(eval_banner(
            "골든셋 스위트와 모델 카탈로그를 불러오는 중…",
            false,
            palette,
        ));
    }

    let active_run = st.active_run_summary();
    let run_candidates = active_run
        .map(|r| r.candidates.as_slice())
        .unwrap_or(&[]);
    let catalog_options = build_benchmark_catalog_options(catalog_ref, run_candidates);

    let color_index_by_key: HashMap<String, usize> = catalog_options
        .iter()
        .enumerate()
        .map(|(i, o)| (o.key.clone(), i))
        .collect();

    let chips: Vec<ModelChipData> = catalog_options
        .iter()
        .map(|o| ModelChipData {
            key: o.key.clone(),
            label: o.label.clone(),
            tool: o.tool.clone(),
            sublabel: None,
            badge: if !o.available {
                Some("미설치".to_string())
            } else if o.in_current_run {
                Some("결과 있음".to_string())
            } else {
                None
            },
            unavailable: !o.available,
        })
        .collect();

    let effective_selected: HashSet<String> = catalog_options
        .iter()
        .filter(|o| st.selected_candidates.contains(&o.key))
        .map(|o| o.key.clone())
        .collect();

    let unavailable_selected = catalog_options
        .iter()
        .filter(|o| effective_selected.contains(&o.key) && !o.available)
        .count();

    let desc = match catalog_ref
        .and_then(|c| c.agy_neon_reason.as_deref())
        .filter(|s| !s.trim().is_empty())
    {
        Some(reason) => format!("Antigravity: {reason}"),
        None => String::new(),
    };

    let refresh_btn = Button::new("model-eval-catalog-refresh")
        .icon(IconName::RefreshCw)
        .label("카탈로그 새로고침")
        .small()
        .outline()
        .disabled(st.suites_loading)
        .on_click(cx.listener(|this, _, _, cx| {
            this.fetch_model_eval_suites(cx);
        }))
        .into_any_element();

    col = col.child(render_model_selector(
        "후보 모델 선택 (실행 · 비교)",
        &desc,
        &chips,
        None,
        &effective_selected,
        &color_index_by_key,
        true,
        Some(refresh_btn),
        "카탈로그에 등록된 후보 모델이 없어요.",
        palette,
        cx,
        true,
    ));

    col = col.child(render_benchmark_control_panel(
        shell,
        suites_slice,
        effective_selected.len(),
        unavailable_selected,
        palette,
        cx,
    ));

    let Some(active_run_id) = st.active_run_id() else {
        col = col.child(eval_empty_card(
            "아직 실행된 벤치마크가 없어요. 스위트와 후보 모델을 고르고 '선택 모델 벤치마크 실행'을 눌러 보세요.",
            palette,
        ));
        return col.into_any_element();
    };

    if let Some(err) = st.run_detail_error.as_deref() {
        col = col.child(eval_banner(
            format!("실행 #{active_run_id} 상세를 불러오지 못했어요: {err}"),
            true,
            palette,
        ));
    }

    let Some(detail) = st
        .active_run_detail
        .as_ref()
        .filter(|d| d.run.id == active_run_id)
    else {
        if st.run_detail_error.is_none() {
            col = col.child(eval_banner(
                format!("벤치마크 실행 #{active_run_id} 결과를 불러오는 중…"),
                false,
                palette,
            ));
        }
        return col.into_any_element();
    };

    let ranked = rank_bench_scores(&detail.summary, &effective_selected, &color_index_by_key);

    let has_selected_run_candidate = detail.run.candidates.iter().any(|c| {
        let key = if c.key.is_empty() {
            candidate_key(&c.tool, &c.model, &c.effort, c.ultracode)
        } else {
            c.key.clone()
        };
        effective_selected.contains(&key)
    });
    if !detail.run.candidates.is_empty() && !has_selected_run_candidate {
        col = col.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_3()
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_4()
                .child(
                    div()
                        .text_sm()
                        .text_color(palette.text_muted)
                        .child(format!(
                            "현재 선택한 후보 중 실행 #{active_run_id}에 포함된 모델이 없어요."
                        )),
                )
                .child(
                    Button::new("model-eval-select-run-cands")
                        .label("이 실행의 후보 모두 선택")
                        .small()
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_all_candidates_in_active_run(cx);
                        })),
                ),
        );
        return col.into_any_element();
    }

    // Scorecards
    let cards: Vec<ScorecardData> = ranked
        .iter()
        .map(|item| {
            let s = item.score_row;
            let sample_label = if s.error_cases > 0 {
                format!("케이스 {}/{} · 오류 {}", s.passed_cases, s.completed_cases, s.error_cases)
            } else {
                format!("케이스 {}/{}", s.passed_cases, s.completed_cases)
            };
            ScorecardData {
                key: s.key.clone(),
                label: s.display_label(),
                rank: item.rank,
                score: s.score,
                sample_label,
                low_sample: false,
                threshold: MODEL_EVAL_LOW_SAMPLE_THRESHOLD,
                color_index: item.color_index,
                metrics: vec![
                    ("정확도", format_eval_percent(s.accuracy)),
                    ("재현율 (Recall)", format_eval_percent(s.recall)),
                    ("오탐률 (FP)", format_eval_percent(s.fp_rate)),
                    ("평균 신규 토큰", format_eval_tokens(s.avg_tokens)),
                ],
            }
        })
        .collect();
    col = col.child(render_scorecard_grid(&cards, palette));

    // Charts
    let axes = bench_axes_vec();
    let chart_series: Vec<ChartSeries> = ranked
        .iter()
        .map(|item| {
            let s = item.score_row;
            let mut radar: HashMap<String, Option<f64>> = s
                .radar
                .iter()
                .map(|(k, v)| (k.clone(), Some(*v)))
                .collect();
            let mut recomputed = s.clone();
            if let Some(eff) = item.efficiency {
                radar.insert("efficiency".to_string(), Some(eff));
                recomputed.radar.insert("efficiency".to_string(), eff);
            }
            let polygon = bench_score_radar_polygon(&recomputed);
            ChartSeries {
                key: s.key.clone(),
                label: s.display_label(),
                color_index: item.color_index,
                radar,
                polygon,
                score: s.score,
                avg_tokens: s.avg_tokens,
                n: s.completed_cases as i64,
            }
        })
        .collect();

    let bar_defs: Vec<BarMetricDef> = axes
        .iter()
        .map(|axis| {
            let mut raw_by_key = HashMap::new();
            for item in &ranked {
                raw_by_key.insert(
                    item.score_row.key.clone(),
                    bench_raw_metric_for_axis(item.score_row, &axis.key),
                );
            }
            BarMetricDef {
                key: axis.key.clone(),
                label: axis.label.clone(),
                raw_by_key,
            }
        })
        .collect();

    col = col.child(render_charts_section(
        &axes,
        &chart_series,
        &bar_defs,
        BENCHMARK_FORMULA,
        false,
        st.hovered_model_key.as_deref(),
        palette,
        cx,
    ));

    // Detail table
    col = col.child(render_bench_detail_table(
        &ranked,
        st.bench_sort_key,
        st.bench_sort_dir,
        palette,
        cx,
    ));

    // Case comparison table
    let selected_run_candidates: Vec<(ModelEvalCandidate, usize)> = detail
        .run
        .candidates
        .iter()
        .filter(|c| effective_selected.contains(&c.key))
        .map(|c| {
            let color_idx = color_index_by_key.get(&c.key).copied().unwrap_or(0);
            (c.clone(), color_idx)
        })
        .collect();

    col = col.child(render_case_comparison_table(
        &detail.cases,
        &selected_run_candidates,
        st.expanded_case_id.as_deref(),
        palette,
        cx,
    ));

    col.into_any_element()
}

// ------------------------------------------------------------ Shared Cards & Banners

fn eval_banner(msg: impl Into<String>, is_error: bool, palette: &TpPalette) -> AnyElement {
    let (bg, border, fg) = if is_error {
        (palette.danger.s50, palette.danger.s200, palette.danger.s800)
    } else {
        (palette.grey.s50, palette.border, palette.text_muted)
    };
    div()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(border)
        .bg(bg)
        .px_4()
        .py_3()
        .text_size(text_secondary_size())
        .text_color(fg)
        .child(msg.into())
        .into_any_element()
}

fn eval_empty_card(msg: impl Into<String>, palette: &TpPalette) -> AnyElement {
    div()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_6()
        .text_center()
        .text_size(text_secondary_size())
        .text_color(palette.text_muted)
        .child(msg.into())
        .into_any_element()
}

// ------------------------------------------------------------ Model Selector

struct ModelChipData {
    key: String,
    label: String,
    tool: String,
    sublabel: Option<String>,
    badge: Option<String>,
    unavailable: bool,
}

struct CollapsedSelectorSection<'a> {
    options: &'a [ModelChipData],
    label: &'a str,
    hint: String,
    expanded: bool,
    empty_notice: Option<String>,
    select_all_label: &'a str,
    select_all_target: HashSet<String>,
}

fn render_model_chip(
    opt: &ModelChipData,
    selected_keys: &HashSet<String>,
    color_index_by_key: &HashMap<String, usize>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
    is_benchmark: bool,
) -> AnyElement {
    let selected = selected_keys.contains(&opt.key);
    let color_idx = color_index_by_key.get(&opt.key).copied().unwrap_or(0);
    let series_color = series_color_at(palette, color_idx);
    let key = opt.key.clone();
    let (bg, border, fg) = if selected {
        (
            with_alpha(series_color, if palette.is_dark { 0.22 } else { 0.12 }),
            with_alpha(series_color, if palette.is_dark { 0.65 } else { 0.55 }),
            palette.text_main,
        )
    } else {
        (palette.surface, palette.border, palette.text_muted)
    };

    h_flex()
        .id((
            "eval-model-chip",
            hash_id(&format!("{is_benchmark}:{}", opt.key)),
        ))
        .cursor_pointer()
        .items_center()
        .gap_1p5()
        .rounded_full()
        .border_1()
        .border_color(border)
        .bg(bg)
        .px_2p5()
        .py_1()
        .text_size(text_badge_size())
        .font_medium()
        .text_color(fg)
        .when(!selected, |el| {
            el.hover(|s| s.bg(palette.grey.s50).text_color(palette.text_main))
        })
        .when(opt.unavailable && !selected, |el| el.opacity(0.75))
        .on_click(cx.listener(move |this, _, _, cx| {
            let now_selected = if is_benchmark {
                toggle_selected_model_key(&mut this.model_eval_state.selected_candidates, &key)
            } else {
                this.toggle_live_model_key(&key)
            };
            if !now_selected
                && this.model_eval_state.hovered_model_key.as_deref() == Some(key.as_str())
            {
                this.model_eval_state.hovered_model_key = None;
            }
            cx.notify();
        }))
        .child(
            div()
                .flex_shrink_0()
                .size(px(8.0))
                .rounded_full()
                .bg(if selected {
                    series_color
                } else {
                    palette.grey.s300
                }),
        )
        .child(div().child(opt.label.clone()))
        .when_some(opt.sublabel.as_deref(), |el, sub| {
            el.child(
                div()
                    .text_size(rems(0.68))
                    .text_color(palette.text_muted)
                    .child(sub.to_string()),
            )
        })
        .when_some(opt.badge.as_deref(), |el, b| {
            el.child(
                div()
                    .rounded_sm()
                    .bg(palette.grey.s100)
                    .px_1()
                    .text_size(rems(0.625))
                    .font_semibold()
                    .text_color(palette.text_muted)
                    .child(b.to_string()),
            )
        })
        .when(selected, |el| {
            el.child(
                Icon::new(IconName::Check)
                    .size(rems(0.75))
                    .text_color(series_color),
            )
        })
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_model_selector(
    title: &str,
    description: &str,
    options: &[ModelChipData],
    collapsed: Option<CollapsedSelectorSection<'_>>,
    selected_keys: &HashSet<String>,
    color_index_by_key: &HashMap<String, usize>,
    group_by_tool: bool,
    extra_action: Option<AnyElement>,
    empty_text: &str,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
    is_benchmark: bool,
) -> AnyElement {
    let collapsed_count = collapsed.as_ref().map_or(0, |c| c.options.len());
    let total_count = options.len() + collapsed_count;
    let active_primary = options
        .iter()
        .filter(|o| selected_keys.contains(&o.key))
        .count();
    let collapsed_selected_count = collapsed.as_ref().map_or(0, |c| {
        c.options
            .iter()
            .filter(|o| selected_keys.contains(&o.key))
            .count()
    });
    let active_count = active_primary + collapsed_selected_count;
    let (select_all_label, select_all_disabled, live_select_all_target) =
        if let Some(sec) = collapsed.as_ref() {
            (
                sec.select_all_label,
                total_count == 0 || *selected_keys == sec.select_all_target,
                Some(sec.select_all_target.clone()),
            )
        } else {
            (
                "전체 선택",
                total_count == 0 || active_count == total_count,
                None,
            )
        };

    let header = h_flex()
        .w_full()
        .flex_wrap()
        .items_start()
        .justify_between()
        .gap_2()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(title.to_string()),
                        )
                        .child(pill_badge(
                            format!("{active_count} / {total_count} 선택"),
                            if active_count > 0 {
                                PillTone::Info
                            } else {
                                PillTone::Neutral
                            },
                            palette,
                            None,
                        )),
                )
                .when(!description.trim().is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(text_badge_size())
                            .text_color(palette.text_muted)
                            .child(description.to_string()),
                    )
                }),
        )
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .when_some(extra_action, |r, el| r.child(el))
                .child(
                    Button::new(("eval-sel-all", is_benchmark as usize))
                        .label(select_all_label)
                        .small()
                        .outline()
                        .disabled(select_all_disabled)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if is_benchmark {
                                this.select_all_benchmark_candidates(cx);
                            } else {
                                if let Some(target) = live_select_all_target.as_ref()
                                    && this
                                        .model_eval_state
                                        .hovered_model_key
                                        .as_deref()
                                        .is_some_and(|k| !target.contains(k))
                                {
                                    this.model_eval_state.hovered_model_key = None;
                                }
                                this.model_eval_state.live_selected_override =
                                    live_select_all_target.clone();
                                cx.notify();
                            }
                        })),
                )
                .child(
                    Button::new(("eval-sel-clear", is_benchmark as usize))
                        .label("선택 해제")
                        .small()
                        .outline()
                        .disabled(active_count == 0)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if is_benchmark {
                                this.model_eval_state.selected_candidates.clear();
                            } else {
                                this.model_eval_state.live_selected_override = Some(HashSet::new());
                            }
                            this.model_eval_state.hovered_model_key = None;
                            cx.notify();
                        })),
                ),
        );

    let mut groups: Vec<(String, Vec<&ModelChipData>)> = Vec::new();
    if group_by_tool {
        for opt in options {
            if let Some((_, items)) = groups.iter_mut().find(|(t, _)| *t == opt.tool) {
                items.push(opt);
            } else {
                groups.push((opt.tool.clone(), vec![opt]));
            }
        }
    } else {
        groups.push((String::new(), options.iter().collect()));
    }

    let mut content = v_flex().w_full().gap_2p5();
    if total_count == 0 {
        content = content.child(
            div()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child(empty_text.to_string()),
        );
    } else {
        if !options.is_empty() {
            for (tool, items) in groups {
                let mut row = h_flex().w_full().flex_wrap().gap_1p5();
                for opt in items {
                    row = row.child(render_model_chip(
                        opt,
                        selected_keys,
                        color_index_by_key,
                        palette,
                        cx,
                        is_benchmark,
                    ));
                }
                content = content.child(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .when(group_by_tool && !tool.is_empty(), |col| {
                            col.child(
                                div()
                                    .text_size(rems(0.68))
                                    .font_semibold()
                                    .text_color(palette.text_muted)
                                    .child(tool.to_ascii_uppercase()),
                            )
                        })
                        .child(row),
                );
            }
        } else if let Some(notice) = collapsed.as_ref().and_then(|c| c.empty_notice.as_deref()) {
            content = content.child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child(notice.to_string()),
            );
        }

        if let Some(sec) = collapsed
            && !sec.options.is_empty()
        {
            let toggle_text = if sec.expanded {
                format!("{} 접기 ({})", sec.label, sec.hint)
            } else {
                format!("{} {}개 보기 ({})", sec.label, sec.options.len(), sec.hint)
            };

            let mut section_el = v_flex()
                .w_full()
                .gap_2()
                .when(!options.is_empty(), |el| {
                    el.border_t_1().border_color(palette.border).pt_2p5()
                })
                .child(
                    h_flex()
                        .w_full()
                        .child(
                            h_flex()
                                .id("eval-low-sample-toggle")
                                .cursor_pointer()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .rounded_lg()
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.grey.s50)
                                .px_2p5()
                                .py_1p5()
                                .text_size(text_badge_size())
                                .font_medium()
                                .text_color(palette.text_muted)
                                .hover(|s| s.bg(palette.grey.s100).text_color(palette.text_main))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.model_eval_state.toggle_live_low_sample_expanded();
                                    cx.notify();
                                }))
                                .child(
                                    Icon::new(if sec.expanded {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .size(rems(0.85))
                                    .text_color(palette.text_muted),
                                )
                                .child(div().child(toggle_text))
                                .when(collapsed_selected_count > 0, |el| {
                                    el.child(pill_badge(
                                        format!("{collapsed_selected_count}개 선택됨"),
                                        PillTone::Info,
                                        palette,
                                        None,
                                    ))
                                }),
                        ),
                );

            if sec.expanded {
                let mut low_row = h_flex().w_full().flex_wrap().gap_1p5();
                for opt in sec.options {
                    low_row = low_row.child(render_model_chip(
                        opt,
                        selected_keys,
                        color_index_by_key,
                        palette,
                        cx,
                        is_benchmark,
                    ));
                }
                section_el = section_el.child(low_row);
            }

            content = content.child(section_el);
        }
    }

    v_flex()
        .w_full()
        .gap_3()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .child(header)
        .child(content)
        .into_any_element()
}

// ------------------------------------------------------------ Scorecard Cards

struct ScorecardData {
    key: String,
    label: String,
    rank: Option<usize>,
    score: Option<f64>,
    sample_label: String,
    low_sample: bool,
    threshold: i64,
    color_index: usize,
    metrics: Vec<(&'static str, String)>,
}

fn render_scorecard_grid(cards: &[ScorecardData], palette: &TpPalette) -> AnyElement {
    let mut grid = h_flex().w_full().flex_wrap().gap_3();
    for card in cards {
        let dot_color = series_color_at(palette, card.color_index);
        let rank_badge = match card.rank {
            Some(1) => pill_badge("#1", PillTone::Success, palette, Some(IconName::StarFill)),
            Some(2) => pill_badge("#2", PillTone::Info, palette, None),
            Some(r) => pill_badge(format!("#{r}"), PillTone::Neutral, palette, None),
            None => pill_badge("순위 없음", PillTone::Neutral, palette, None),
        };

        let mut metric_grid = h_flex().w_full().flex_wrap().gap_2().pt_2().border_t_1().border_color(palette.border);
        for (mlabel, mval) in &card.metrics {
            metric_grid = metric_grid.child(
                v_flex()
                    .w(rems(7.8))
                    .flex_grow(1.0)
                    .gap_0p5()
                    .rounded_lg()
                    .bg(palette.grey.s50)
                    .px_2p5()
                    .py_1p5()
                    .child(
                        div()
                            .text_size(rems(0.68))
                            .font_medium()
                            .text_color(palette.text_muted)
                            .truncate()
                            .child(*mlabel),
                    )
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .font_semibold()
                            .text_color(palette.text_main)
                            .child(mval.clone()),
                    ),
            );
        }

        grid = grid.child(
            v_flex()
                .id(("eval-scorecard", hash_id(&card.key)))
                .w(rems(18.5))
                .flex_grow(1.0)
                .gap_3()
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_4()
                .child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .justify_between()
                        .gap_2()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .size(px(9.0))
                                                .rounded_full()
                                                .bg(dot_color),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_sm()
                                                .font_semibold()
                                                .text_color(palette.text_main)
                                                .truncate()
                                                .child(card.label.clone()),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .text_size(text_badge_size())
                                                .text_color(palette.text_muted)
                                                .child(card.sample_label.clone()),
                                        )
                                        .when(card.low_sample, |r| {
                                            r.child(pill_badge(
                                                format!("표본 적음 (n<{})", card.threshold),
                                                PillTone::Warning,
                                                palette,
                                                Some(IconName::TriangleAlert),
                                            ))
                                        }),
                                ),
                        )
                        .child(div().flex_shrink_0().child(rank_badge)),
                )
                .child(
                    h_flex()
                        .items_baseline()
                        .gap_1()
                        .child(
                            div()
                                .text_2xl()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child(format_eval_score(card.score)),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_medium()
                                .text_color(palette.text_muted)
                                .child("/ 100"),
                        ),
                )
                .child(metric_grid),
        );
    }

    grid.into_any_element()
}

fn hash_id(s: &str) -> u64 {
    let mut h: u64 = 14695981039346656037;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(1099511628211);
    }
    h
}

// ------------------------------------------------------------ Charts (Radar, Scatter, Grouped Bar)

#[allow(clippy::too_many_arguments)]
fn render_charts_section(
    axes: &[ModelEvalAxis],
    series: &[ChartSeries],
    bar_metrics: &[BarMetricDef],
    formula: &str,
    bubble_sizing: bool,
    hovered_key: Option<&str>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    if series.is_empty() {
        return div().into_any_element();
    }

    let top_row = h_flex()
        .w_full()
        .flex_wrap()
        .items_stretch()
        .gap_3()
        .child(render_radar_card(axes, series, hovered_key, palette, cx))
        .child(render_scatter_card(
            axes,
            series,
            formula,
            bubble_sizing,
            hovered_key,
            palette,
            cx,
        ));

    v_flex()
        .w_full()
        .gap_3()
        .child(top_row)
        .child(render_grouped_bar_card(
            series,
            bar_metrics,
            hovered_key,
            palette,
            cx,
        ))
        .into_any_element()
}

fn render_chart_legend(
    series: &[ChartSeries],
    hovered_key: Option<&str>,
    palette: &TpPalette,
    id_prefix: &'static str,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mut row = h_flex().w_full().flex_wrap().gap_1p5();
    for (idx, s) in series.iter().enumerate() {
        let color = series_color_at(palette, s.color_index);
        let is_hovered = hovered_key == Some(s.key.as_str());
        let dimmed = hovered_key.is_some() && !is_hovered;
        let key = s.key.clone();
        row = row.child(
            h_flex()
                .id((id_prefix, idx))
                .cursor_pointer()
                .items_center()
                .gap_1p5()
                .rounded_full()
                .border_1()
                .border_color(if is_hovered { color } else { palette.border })
                .bg(palette.grey.s50)
                .px_2()
                .py_0p5()
                .text_size(rems(0.7))
                .font_medium()
                .text_color(palette.text_main)
                .when(dimmed, |el| el.opacity(0.38))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.model_eval_state.hovered_model_key.as_deref() == Some(key.as_str()) {
                        this.model_eval_state.hovered_model_key = None;
                    } else {
                        this.model_eval_state.hovered_model_key = Some(key.clone());
                    }
                    cx.notify();
                }))
                .child(div().flex_shrink_0().size(px(8.0)).rounded_full().bg(color))
                .child(div().max_w(rems(12.0)).truncate().child(s.label.clone())),
        );
    }
    row.into_any_element()
}

struct RadarDrawSeries {
    points: Vec<Option<(f32, f32)>>,
    color: Hsla,
    is_hovered: bool,
    dimmed: bool,
}

fn render_radar_card(
    axes: &[ModelEvalAxis],
    series: &[ChartSeries],
    hovered_key: Option<&str>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let has_missing = series.iter().any(|s| {
        axes.iter()
            .any(|a| s.radar.get(&a.key).copied().flatten().is_none_or(|v| !v.is_finite()))
    });

    let cx_pt = RADAR_BOX_W * 0.5;
    let cy_pt = RADAR_BOX_H * 0.5;
    let radius: f32 = (RADAR_BOX_W.min(RADAR_BOX_H) * 0.5 - RADAR_PADDING).max(40.0);

    let axis_count = axes.len();
    let endpoints = radar_axis_endpoints(axis_count);
    let border_color = palette.border;
    let surface_color = palette.surface;

    // Precompute polygons from tp-core normalized RadarPolygon for canvas paint closure.
    let polys: Vec<RadarDrawSeries> = series
        .iter()
        .map(|s| {
            let color = series_color_at(palette, s.color_index);
            let is_hovered = hovered_key == Some(s.key.as_str());
            let dimmed = hovered_key.is_some() && !is_hovered;
            let points: Vec<Option<(f32, f32)>> = s
                .polygon
                .points
                .iter()
                .map(|pt_opt| pt_opt.map(|pt| (pt.x as f32, pt.y as f32)))
                .collect();
            RadarDrawSeries {
                points,
                color,
                is_hovered,
                dimmed,
            }
        })
        .collect();

    let grid_endpoints = endpoints.clone();
    let radar_canvas = canvas(
        |bounds, _, _| bounds,
        move |bounds: Bounds<gpui_kit::Pixels>, _, window, _| {
            let origin_x = bounds.origin.x.as_f32();
            let origin_y = bounds.origin.y.as_f32();
            let center_x = origin_x + bounds.size.width.as_f32() * 0.5;
            let center_y = origin_y + bounds.size.height.as_f32() * 0.5;
            let r = (bounds.size.width.as_f32().min(bounds.size.height.as_f32()) * 0.5
                - RADAR_PADDING)
                .max(40.0);

            if grid_endpoints.is_empty() {
                return;
            }

            // Concentric grid polygons (25, 50, 75, 100)
            for level in [0.25_f32, 0.5, 0.75, 1.0] {
                let mut builder = PathBuilder::stroke(px(1.0));
                let ring_pts: Vec<Point<gpui_kit::Pixels>> = grid_endpoints
                    .iter()
                    .map(|ep| point(px(center_x + ep.x as f32 * r * level), px(center_y + ep.y as f32 * r * level)))
                    .collect();
                builder.add_polygon(&ring_pts, true);
                if let Ok(path) = builder.build() {
                    window.paint_path(path, border_color);
                }
            }

            // Spokes
            for ep in &grid_endpoints {
                let mut builder = PathBuilder::stroke(px(1.0));
                builder.move_to(point(px(center_x), px(center_y)));
                builder.line_to(point(
                    px(center_x + ep.x as f32 * r),
                    px(center_y + ep.y as f32 * r),
                ));
                if let Ok(path) = builder.build() {
                    window.paint_path(path, border_color);
                }
            }

            // Series polygons
            for item in &polys {
                let poly_pts: Vec<Point<gpui_kit::Pixels>> = item
                    .points
                    .iter()
                    .zip(grid_endpoints.iter())
                    .map(|(maybe_pt, _ep)| match maybe_pt {
                        Some((nx, ny)) => point(px(center_x + nx * r), px(center_y + ny * r)),
                        None => point(px(center_x), px(center_y)),
                    })
                    .collect();
                let fill_alpha = if item.dimmed {
                    0.03
                } else if item.is_hovered {
                    0.26
                } else {
                    0.12
                };
                let stroke_alpha = if item.dimmed { 0.22 } else { 0.95 };
                let stroke_w = if item.is_hovered { 2.5 } else { 1.75 };

                if poly_pts.len() >= 3 {
                    let mut fill_builder = PathBuilder::fill();
                    fill_builder.add_polygon(&poly_pts, true);
                    if let Ok(path) = fill_builder.build() {
                        window.paint_path(path, with_alpha(item.color, fill_alpha));
                    }
                    let mut stroke_builder = PathBuilder::stroke(px(stroke_w));
                    stroke_builder.add_polygon(&poly_pts, true);
                    if let Ok(path) = stroke_builder.build() {
                        window.paint_path(path, with_alpha(item.color, stroke_alpha));
                    }
                } else if poly_pts.len() == 2 {
                    let mut stroke_builder = PathBuilder::stroke(px(stroke_w));
                    stroke_builder.move_to(poly_pts[0]);
                    stroke_builder.line_to(poly_pts[1]);
                    if let Ok(path) = stroke_builder.build() {
                        window.paint_path(path, with_alpha(item.color, stroke_alpha));
                    }
                }

                // Dots for present values only
                let dot_r = if item.is_hovered { 4.0 } else { 3.0 };
                for (nx, ny) in item.points.iter().flatten() {
                    let pt = point(px(center_x + nx * r), px(center_y + ny * r));
                    window.paint_quad(quad(
                        Bounds::centered_at(pt, size(px(dot_r * 2.0), px(dot_r * 2.0))),
                        Corners::all(px(dot_r)),
                        with_alpha(item.color, stroke_alpha),
                        Edges::all(px(1.0)),
                        surface_color,
                        BorderStyle::Solid,
                    ));
                }
            }
        },
    )
    .size_full();

    // Axis label overlays positioned around the radar ring
    let mut chart_box = div()
        .relative()
        .w(px(RADAR_BOX_W))
        .h(px(RADAR_BOX_H))
        .child(radar_canvas);

    // Level ring numeric ticks (25/50/75/100) along top axis
    if let Some(top_ep) = endpoints.first() {
        for level in [25_i32, 50, 75, 100] {
            let frac = level as f32 / 100.0;
            let lx = cx_pt + top_ep.x as f32 * radius * frac + 5.0;
            let ly = cy_pt + top_ep.y as f32 * radius * frac - 6.0;
            chart_box = chart_box.child(
                div()
                    .absolute()
                    .left(px(lx))
                    .top(px(ly))
                    .text_size(rems(0.6))
                    .text_color(palette.text_muted)
                    .child(format!("{level}")),
            );
        }
    }

    for (axis, ep) in axes.iter().zip(endpoints.iter()) {
        let label_r = radius + 24.0;
        let lx = cx_pt + ep.x as f32 * label_r;
        let ly = cy_pt + ep.y as f32 * label_r;
        let offset_x = if ep.x.abs() < 0.25 {
            -40.0
        } else if ep.x > 0.0 {
            -4.0
        } else {
            -76.0
        };
        let align_right = ep.x < -0.25;
        let align_center = ep.x.abs() < 0.25;
        chart_box = chart_box.child(
            div()
                .absolute()
                .left(px((lx + offset_x).clamp(2.0, RADAR_BOX_W - 82.0)))
                .top(px((ly - 8.0).clamp(2.0, RADAR_BOX_H - 18.0)))
                .w(px(80.0))
                .text_size(rems(0.7))
                .font_semibold()
                .text_color(palette.text_main)
                .when(align_center, |d| d.text_center())
                .when(align_right, |d| d.text_right())
                .child(axis.label.clone()),
        );
    }

    let hover_summary = hovered_key.and_then(|hk| {
        let s = series.iter().find(|x| x.key == hk)?;
        let parts: Vec<String> = axes
            .iter()
            .map(|a| {
                let v = s.radar.get(&a.key).copied().flatten();
                format!("{} {}", a.label, format_eval_score(v))
            })
            .collect();
        Some((s.label.clone(), parts.join(" · "), series_color_at(palette, s.color_index)))
    });

    v_flex()
        .w(rems(24.0))
        .flex_grow(1.0)
        .min_w(px(RADAR_CARD_MIN_W))
        .gap_3()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p(px(CHART_CARD_PADDING_PX))
        .child(
            v_flex()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child("5축 역량 밸런스"),
                )
                .child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(if has_missing {
                            "선택된 모델 간 0~100 정규화 비교 (바깥쪽일수록 우수 · 점 없음 = 결측 축)"
                        } else {
                            "선택된 모델 간 0~100 정규화 비교 (바깥쪽일수록 우수 · 범례 클릭 시 강조)"
                        }),
                ),
        )
        .child(h_flex().w_full().justify_center().child(chart_box))
        .when_some(hover_summary, |col, (label, detail, color)| {
            col.child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .rounded_lg()
                    .bg(palette.grey.s50)
                    .px_2p5()
                    .py_1p5()
                    .text_size(rems(0.68))
                    .child(div().size(px(7.0)).rounded_full().bg(color))
                    .child(div().font_semibold().text_color(palette.text_main).child(label))
                    .child(div().text_color(palette.text_muted).child(detail)),
            )
        })
        .child(render_chart_legend(
            series,
            hovered_key,
            palette,
            "eval-radar-legend",
            cx,
        ))
        .into_any_element()
}

fn weight_bar_segment_color(idx: usize, palette: &TpPalette) -> Hsla {
    match idx % 6 {
        0 => palette.primary_scale.s600,
        1 => palette.success.s600,
        2 => palette.info.s600,
        3 => palette.warning.s500,
        4 => palette.secondary_scale.s600,
        _ => palette.grey.s500,
    }
}

fn axis_weight_tooltip(key: &str, label: &str, pct: i64) -> String {
    let desc = match key {
        "accuracy" => "전체 케이스 중 기대 판정과 일치한 비율",
        "recall" => "결함/수정 필요 케이스를 놓치지 않고 잡아낸 비율",
        "specificity" => "정상(승인) 케이스를 오탐 없이 통과시킨 비율 (1 - FP율)",
        "format" => "출력 스키마·형식 규칙을 준수한 비율",
        _ => return format!("{label} {pct}%"),
    };
    format!("{label} {pct}% — {desc}")
}

fn render_score_weight_bar(
    axes: &[ModelEvalAxis],
    formula: &str,
    palette: &TpPalette,
) -> AnyElement {
    let weighted: Vec<&ModelEvalAxis> = axes.iter().filter(|a| a.weight > 0.0).collect();
    let total_weight: f64 = weighted.iter().map(|a| a.weight).sum();
    let formula_tip = SharedString::from(if formula.trim().is_empty() {
        "가중 정규화 평균(0~100)".to_string()
    } else {
        formula.to_string()
    });

    if weighted.is_empty() || total_weight <= 0.0 {
        return h_flex()
            .items_center()
            .gap_1p5()
            .text_size(rems(0.7))
            .text_color(palette.text_muted)
            .child(
                div()
                    .font_semibold()
                    .text_color(palette.text_main)
                    .child("종합 점수 가중치"),
            )
            .child(
                div()
                    .id("eval-formula-help-only")
                    .size(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(palette.grey.s100)
                    .text_size(rems(0.6875))
                    .font_semibold()
                    .text_color(palette.text_muted)
                    .cursor_pointer()
                    .tooltip(move |window, cx| Tooltip::new(formula_tip.clone()).build(window, cx))
                    .child("?"),
            )
            .into_any_element();
    }

    let mut bar = h_flex()
        .w_full()
        .h(px(10.0))
        .rounded_full()
        .bg(palette.grey.s200)
        .overflow_hidden();

    let mut legend = h_flex().w_full().flex_wrap().items_center().gap_x_3().gap_y_1();

    for (idx, axis) in weighted.iter().enumerate() {
        let ratio = (axis.weight / total_weight).clamp(0.0, 1.0) as f32;
        let pct = (ratio * 100.0).round() as i64;
        let color = weight_bar_segment_color(idx, palette);
        let tip = SharedString::from(axis_weight_tooltip(&axis.key, &axis.label, pct));
        let tip_legend = tip.clone();

        bar = bar.child(
            div()
                .id(("eval-weight-seg", idx))
                .h_full()
                .flex_grow(ratio.max(0.01))
                .bg(color)
                .cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
        );

        legend = legend.child(
            h_flex()
                .id(("eval-weight-leg", idx))
                .items_center()
                .gap_1()
                .text_size(rems(0.6875))
                .text_color(palette.text_muted)
                .cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(tip_legend.clone()).build(window, cx))
                .child(div().size(px(7.0)).rounded_full().bg(color))
                .child(axis.label.clone())
                .child(
                    div()
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child(format!("{pct}%")),
                ),
        );
    }

    v_flex()
        .w_full()
        .gap_1p5()
        .rounded_lg()
        .border_1()
        .border_color(palette.border)
        .bg(palette.grey.s50)
        .px_3()
        .py_2p5()
        .child(
            h_flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .text_size(rems(0.7))
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child("종합 점수 가중치"),
                )
                .child(
                    div()
                        .id("eval-formula-help")
                        .size(px(16.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(palette.grey.s100)
                        .text_size(rems(0.6875))
                        .font_semibold()
                        .text_color(palette.text_muted)
                        .cursor_pointer()
                        .hover(|s| s.bg(palette.grey.s200).text_color(palette.text_main))
                        .tooltip(move |window, cx| {
                            Tooltip::new(formula_tip.clone()).build(window, cx)
                        })
                        .child("?"),
                ),
        )
        .child(bar)
        .child(legend)
        .into_any_element()
}

fn render_scatter_card(
    axes: &[ModelEvalAxis],
    series: &[ChartSeries],
    formula: &str,
    bubble_sizing: bool,
    hovered_key: Option<&str>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let inputs: Vec<ScatterInput> = series
        .iter()
        .map(|s| ScatterInput {
            key: s.key.clone(),
            label: s.label.clone(),
            x: s.avg_tokens,
            y: s.score,
            n: Some(s.n),
            low_sample: s.n < MODEL_EVAL_LOW_SAMPLE_THRESHOLD,
        })
        .collect();
    let plot_data = normalize_scatter_points(&inputs);

    let box_w: f32 = SCATTER_BOX_W;
    let box_h: f32 = SCATTER_BOX_H;
    let pad_l: f32 = 48.0;
    let pad_r: f32 = 22.0;
    let pad_t: f32 = 16.0;
    let pad_b: f32 = 40.0;
    let plot_w = box_w - pad_l - pad_r;
    let plot_h = box_h - pad_t - pad_b;

    // Padded axis bounds for nicer bubble placement
    let (axis_min_x, axis_max_x) = if plot_data.points.is_empty() {
        (0.0, 1.0)
    } else if (plot_data.max_x - plot_data.min_x).abs() < 1e-6 {
        ((plot_data.min_x * 0.85).max(0.0), (plot_data.max_x * 1.15).max(plot_data.min_x + 1.0))
    } else {
        let span = plot_data.max_x - plot_data.min_x;
        ((plot_data.min_x - span * 0.1).max(0.0), plot_data.max_x + span * 0.12)
    };
    let (axis_min_y, axis_max_y) = if plot_data.points.is_empty() {
        (0.0, 100.0)
    } else if (plot_data.max_y - plot_data.min_y).abs() < 1e-6 {
        ((plot_data.min_y - 10.0).max(0.0), (plot_data.max_y + 10.0).min(100.0))
    } else {
        let span = plot_data.max_y - plot_data.min_y;
        ((plot_data.min_y - span * 0.15).max(0.0), (plot_data.max_y + span * 0.15).min(100.0))
    };

    let min_n = plot_data.points.iter().filter_map(|p| p.n).min().unwrap_or(1) as f64;
    let max_n = plot_data.points.iter().filter_map(|p| p.n).max().unwrap_or(1) as f64;

    let series_by_key: HashMap<&str, &ChartSeries> =
        series.iter().map(|s| (s.key.as_str(), s)).collect();

    struct DrawNode {
        key: String,
        label: String,
        nx: f32,
        ny: f32,
        radius: f32,
        color: Hsla,
        is_hovered: bool,
        dimmed: bool,
        raw_x: f64,
        raw_y: f64,
        n: i64,
    }

    let nodes: Vec<DrawNode> = plot_data
        .points
        .iter()
        .map(|p| {
            let color_idx = series_by_key
                .get(p.key.as_str())
                .map(|s| s.color_index)
                .unwrap_or(0);
            let is_hovered = hovered_key == Some(p.key.as_str());
            let dimmed = hovered_key.is_some() && !is_hovered;
            let span_x = (axis_max_x - axis_min_x).max(1e-6);
            let span_y = (axis_max_y - axis_min_y).max(1e-6);
            let nx = ((p.raw_x - axis_min_x) / span_x).clamp(0.0, 1.0) as f32;
            let ny = ((p.raw_y - axis_min_y) / span_y).clamp(0.0, 1.0) as f32;
            let n_val = p.n.unwrap_or(0);
            let radius = if bubble_sizing {
                if (max_n - min_n).abs() < 1e-6 {
                    8.0
                } else {
                    let frac = ((n_val as f64 - min_n) / (max_n - min_n)).clamp(0.0, 1.0) as f32;
                    5.5 + frac * 7.0
                }
            } else {
                6.5
            };
            DrawNode {
                key: p.key.clone(),
                label: p.label.clone(),
                nx,
                ny,
                radius,
                color: series_color_at(palette, color_idx),
                is_hovered,
                dimmed,
                raw_x: p.raw_x,
                raw_y: p.raw_y,
                n: n_val,
            }
        })
        .collect();

    let border_color = palette.border;
    let zone_bg = with_alpha(palette.success.s500, if palette.is_dark { 0.14 } else { 0.08 });
    let zone_border = with_alpha(palette.success.s500, if palette.is_dark { 0.45 } else { 0.35 });
    let surface_color = palette.surface;

    let canvas_nodes: Vec<(f32, f32, f32, Hsla, bool, bool)> = nodes
        .iter()
        .map(|n| (n.nx, n.ny, n.radius, n.color, n.is_hovered, n.dimmed))
        .collect();

    let scatter_canvas = canvas(
        |bounds, _, _| bounds,
        move |bounds: Bounds<gpui_kit::Pixels>, _, window, _| {
            let ox = bounds.origin.x.as_f32() + pad_l;
            let oy = bounds.origin.y.as_f32() + pad_t;
            let pw = (bounds.size.width.as_f32() - pad_l - pad_r).max(40.0);
            let ph = (bounds.size.height.as_f32() - pad_t - pad_b).max(40.0);

            // Top-left high-efficiency zone (low tokens, high score)
            let zone_bounds = Bounds::new(point(px(ox), px(oy)), size(px(pw * 0.45), px(ph * 0.45)));
            window.paint_quad(fill(zone_bounds, zone_bg));
            let mut zone_stroke = PathBuilder::stroke(px(1.0)).dash_array(&[px(4.0), px(3.0)]);
            let zpts = [
                point(px(ox), px(oy)),
                point(px(ox + pw * 0.45), px(oy)),
                point(px(ox + pw * 0.45), px(oy + ph * 0.45)),
                point(px(ox), px(oy + ph * 0.45)),
            ];
            zone_stroke.add_polygon(&zpts, true);
            if let Ok(path) = zone_stroke.build() {
                window.paint_path(path, zone_border);
            }

            // Grid lines (4x4)
            for i in 0..=4 {
                let frac = i as f32 / 4.0;
                let y = oy + ph * (1.0 - frac);
                let mut h_line = PathBuilder::stroke(px(1.0));
                h_line.move_to(point(px(ox), px(y)));
                h_line.line_to(point(px(ox + pw), px(y)));
                if let Ok(path) = h_line.build() {
                    window.paint_path(path, border_color);
                }
                let x = ox + pw * frac;
                let mut v_line = PathBuilder::stroke(px(1.0));
                v_line.move_to(point(px(x), px(oy)));
                v_line.line_to(point(px(x), px(oy + ph)));
                if let Ok(path) = v_line.build() {
                    window.paint_path(path, border_color);
                }
            }

            // Points
            for (nx, ny, base_r, color, is_hovered, dimmed) in &canvas_nodes {
                let px_x = ox + nx * pw;
                let px_y = oy + (1.0 - ny) * ph;
                let r = if *is_hovered { base_r + 2.0 } else { *base_r };
                let alpha = if *dimmed { 0.2 } else { 0.85 };
                window.paint_quad(quad(
                    Bounds::centered_at(point(px(px_x), px(px_y)), size(px(r * 2.0), px(r * 2.0))),
                    Corners::all(px(r)),
                    with_alpha(*color, alpha),
                    Edges::all(px(1.5)),
                    surface_color,
                    BorderStyle::Solid,
                ));
            }
        },
    )
    .size_full();

    let chart_content: AnyElement = if nodes.is_empty() {
        div()
            .w_full()
            .h(px(box_h))
            .flex()
            .items_center()
            .justify_center()
            .rounded_lg()
            .border_1()
            .border_color(palette.border)
            .text_size(text_badge_size())
            .text_color(palette.text_muted)
            .child("토큰 비용과 점수가 모두 있는 모델이 없어요.")
            .into_any_element()
    } else {
        let mut container = div()
            .relative()
            .w(px(box_w))
            .h(px(box_h))
            .child(scatter_canvas)
            .child(
                div()
                    .absolute()
                    .left(px(pad_l + 6.0))
                    .top(px(pad_t + 5.0))
                    .text_size(rems(0.65))
                    .font_semibold()
                    .text_color(palette.success.s700)
                    .child("고효율 영역"),
            );

        // Y-axis ticks
        for i in 0..=4 {
            let frac = i as f32 / 4.0;
            let val = axis_min_y + (axis_max_y - axis_min_y) * f64::from(frac);
            let y = pad_t + plot_h * (1.0 - frac) - 7.0;
            container = container.child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(y))
                    .w(px(pad_l - 6.0))
                    .text_right()
                    .text_size(rems(0.625))
                    .text_color(palette.text_muted)
                    .child(format!("{val:.0}")),
            );
        }

        // X-axis ticks (0, 0.5, 1.0)
        for i in [0_usize, 2, 4] {
            let frac = i as f32 / 4.0;
            let val = axis_min_x + (axis_max_x - axis_min_x) * f64::from(frac);
            let x = pad_l + plot_w * frac - 24.0;
            container = container.child(
                div()
                    .absolute()
                    .left(px(x.clamp(0.0, box_w - 50.0)))
                    .top(px(pad_t + plot_h + 4.0))
                    .w(px(48.0))
                    .text_center()
                    .text_size(rems(0.625))
                    .text_color(palette.text_muted)
                    .child(format_eval_tokens(Some(val))),
            );
        }

        // X-axis title
        container = container.child(
            div()
                .absolute()
                .left(px(pad_l))
                .top(px(box_h - 16.0))
                .w(px(plot_w))
                .text_center()
                .text_size(rems(0.65))
                .font_semibold()
                .text_color(palette.text_muted)
                .child("평균 신규 토큰 (캐시 읽기 제외)"),
        );

        // Node labels
        for node in &nodes {
            let px_x = pad_l + node.nx * plot_w;
            let px_y = pad_t + (1.0 - node.ny) * plot_h;
            let align_left = node.nx > 0.68;
            let short = truncate_chars(&node.label, 16);
            let lx = if align_left {
                (px_x - node.radius - 110.0).max(pad_l)
            } else {
                (px_x + node.radius + 4.0).min(box_w - 110.0)
            };
            container = container.child(
                div()
                    .absolute()
                    .left(px(lx))
                    .top(px((px_y - 7.0).clamp(2.0, box_h - 24.0)))
                    .w(px(106.0))
                    .when(align_left, |d| d.text_right())
                    .when(node.dimmed, |d| d.opacity(0.25))
                    .text_size(rems(0.625))
                    .when(node.is_hovered, |d| d.font_bold())
                    .text_color(palette.text_main)
                    .truncate()
                    .child(short),
            );
        }

        h_flex()
            .w_full()
            .justify_center()
            .child(container)
            .into_any_element()
    };

    let hover_detail = hovered_key.and_then(|hk| {
        let n = nodes.iter().find(|x| x.key == hk)?;
        let tail = if bubble_sizing {
            format!(
                "점수 {} · 신규 토큰 {} · n={}",
                format_eval_score(Some(n.raw_y)),
                format_eval_tokens(Some(n.raw_x)),
                n.n
            )
        } else {
            format!(
                "점수 {} · 신규 토큰 {}",
                format_eval_score(Some(n.raw_y)),
                format_eval_tokens(Some(n.raw_x))
            )
        };
        Some((n.label.clone(), tail, n.color))
    });

    v_flex()
        .w(rems(28.0))
        .flex_grow(1.2)
        .min_w(px(SCATTER_CARD_MIN_W))
        .gap_3()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p(px(CHART_CARD_PADDING_PX))
        .child(
            v_flex()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child("품질 vs 토큰 비용"),
                )
                .child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(if bubble_sizing {
                            "좌상단 = 고효율 · 원 크기 = 표본 수(n)"
                        } else {
                            "좌상단 = 적은 토큰으로 높은 품질"
                        }),
                ),
        )
        .child(chart_content)
        .when_some(hover_detail, |col, (label, detail, color)| {
            col.child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .rounded_lg()
                    .bg(palette.grey.s50)
                    .px_2p5()
                    .py_1p5()
                    .text_size(rems(0.68))
                    .child(div().size(px(7.0)).rounded_full().bg(color))
                    .child(div().font_semibold().text_color(palette.text_main).child(label))
                    .child(div().text_color(palette.text_muted).child(detail)),
            )
        })
        .child(render_score_weight_bar(axes, formula, palette))
        .child(render_chart_legend(
            series,
            hovered_key,
            palette,
            "eval-scatter-legend",
            cx,
        ))
        .into_any_element()
}

fn render_grouped_bar_card(
    series: &[ChartSeries],
    metrics: &[BarMetricDef],
    hovered_key: Option<&str>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    if metrics.is_empty() {
        return div().into_any_element();
    }

    let plot_h_px: f32 = 168.0;
    let mut groups_row = h_flex()
        .flex_1()
        .w_full()
        .items_end()
        .justify_around()
        .gap_4()
        .pt_2()
        .pb_1()
        .border_b_1()
        .border_color(palette.border);

    for metric in metrics {
        let bar_inputs: Vec<BarInput> = series
            .iter()
            .map(|s| BarInput {
                key: s.key.clone(),
                label: s.label.clone(),
                value: s.radar.get(&metric.key).copied().flatten(),
                low_sample: s.n < MODEL_EVAL_LOW_SAMPLE_THRESHOLD,
            })
            .collect();
        let normalized_bars = normalize_bars(&bar_inputs, Some(100.0), true);
        let mut bars = h_flex()
            .h(px(plot_h_px))
            .items_end()
            .justify_center()
            .gap_1();
        for (s, bar) in series.iter().zip(normalized_bars.iter()) {
            let val = bar.value;
            let ratio = bar.ratio as f32;
            let bar_h = if val.is_some() {
                (ratio * (plot_h_px - 18.0)).max(3.0)
            } else {
                2.0
            };
            let color = series_color_at(palette, s.color_index);
            let is_hovered = hovered_key == Some(s.key.as_str());
            let dimmed = hovered_key.is_some() && !is_hovered;
            let fill_color = if val.is_some() {
                with_alpha(color, if dimmed { 0.2 } else { 0.92 })
            } else {
                with_alpha(palette.grey.s300, if dimmed { 0.2 } else { 0.6 })
            };
            let bar_w = if series.len() <= 3 {
                22.0
            } else if series.len() <= 5 {
                16.0
            } else {
                11.0
            };
            let key = s.key.clone();
            bars = bars.child(
                v_flex()
                    .id(("eval-bar", hash_id(&format!("{}:{}", metric.key, s.key))))
                    .cursor_pointer()
                    .items_center()
                    .justify_end()
                    .gap_0p5()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.model_eval_state.hovered_model_key.as_deref() == Some(key.as_str())
                        {
                            this.model_eval_state.hovered_model_key = None;
                        } else {
                            this.model_eval_state.hovered_model_key = Some(key.clone());
                        }
                        cx.notify();
                    }))
                    .when(is_hovered || series.len() <= 4, |col| {
                        col.child(
                            div()
                                .text_size(rems(0.6))
                                .text_color(if is_hovered {
                                    palette.text_main
                                } else {
                                    palette.text_muted
                                })
                                .child(val.map(|v| format!("{v:.0}")).unwrap_or_else(|| "—".to_string())),
                        )
                    })
                    .child(
                        div()
                            .w(px(bar_w))
                            .h(px(bar_h))
                            .rounded_t_sm()
                            .bg(fill_color),
                    ),
            );
        }

        groups_row = groups_row.child(
            v_flex()
                .flex_1()
                .min_w(px(76.0))
                .items_center()
                .gap_1p5()
                .child(bars)
                .child(
                    div()
                        .text_size(text_badge_size())
                        .font_semibold()
                        .text_color(palette.text_main)
                        .text_center()
                        .child(metric.label.clone()),
                ),
        );
    }

    let hover_row = hovered_key.and_then(|hk| {
        let s = series.iter().find(|x| x.key == hk)?;
        let parts: Vec<String> = metrics
            .iter()
            .map(|m| {
                let raw = m.raw_by_key.get(hk).map(String::as_str).unwrap_or("—");
                let sc = format_eval_score(s.radar.get(&m.key).copied().flatten());
                format!("{} {raw} ({sc})", m.label)
            })
            .collect();
        Some((
            s.label.clone(),
            parts.join(" · "),
            series_color_at(palette, s.color_index),
        ))
    });

    v_flex()
        .w_full()
        .gap_3()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_start()
                .justify_between()
                .gap_2()
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child("세부 지표 그룹 비교"),
                        )
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child("항목별 0~100 정규화 점수를 나란히 비교해요 (막대·범례 클릭 시 원시값 강조)"),
                        ),
                )
                .child(render_chart_legend(
                    series,
                    hovered_key,
                    palette,
                    "eval-bar-legend",
                    cx,
                )),
        )
        .child(HorizontalScrollRow::new("eval-bar-table-x").child(groups_row))
        .when_some(hover_row, |col, (label, detail, color)| {
            col.child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .rounded_lg()
                    .bg(palette.grey.s50)
                    .px_2p5()
                    .py_1p5()
                    .text_size(rems(0.68))
                    .child(div().size(px(7.0)).rounded_full().bg(color))
                    .child(div().font_semibold().text_color(palette.text_main).child(label))
                    .child(div().text_color(palette.text_muted).child(detail)),
            )
        })
        .into_any_element()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

// ------------------------------------------------------------ Detail Metrics Tables

fn render_live_detail_table(
    role: ModelEvalRole,
    ranked: &[RankedLiveEntry<'_>],
    sort_key: ModelEvalLiveSortKey,
    sort_dir: ModelEvalSortDir,
    threshold: i64,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mut rows: Vec<&RankedLiveEntry<'_>> = ranked.iter().collect();
    rows.sort_by(|a, b| {
        let av = if sort_key == ModelEvalLiveSortKey::Score {
            a.score
        } else {
            sort_key.value_of(a.entry).filter(|v| v.is_finite())
        };
        let bv = if sort_key == ModelEvalLiveSortKey::Score {
            b.score
        } else {
            sort_key.value_of(b.entry).filter(|v| v.is_finite())
        };
        let cmp = match (av, bv) {
            (Some(x), Some(y)) => match sort_dir {
                ModelEvalSortDir::Asc => x.total_cmp(&y),
                ModelEvalSortDir::Desc => y.total_cmp(&x),
            },
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        };
        cmp.then_with(|| b.entry.n.cmp(&a.entry.n))
            .then_with(|| a.entry.key.cmp(&b.entry.key))
    });

    let cols: Vec<(ModelEvalLiveSortKey, &'static str, Option<bool>)> = if role == ModelEvalRole::Work
    {
        vec![
            (ModelEvalLiveSortKey::Score, "종합 점수", Some(true)),
            (ModelEvalLiveSortKey::SampleCount, "표본 (n)", None),
            (ModelEvalLiveSortKey::FirstPassRate, "1회 통과율", Some(true)),
            (ModelEvalLiveSortKey::AvgRework, "평균 재작업", Some(false)),
            (ModelEvalLiveSortKey::InterventionRate, "개입률", Some(false)),
            (ModelEvalLiveSortKey::CiPassRate, "CI 통과율", Some(true)),
            (ModelEvalLiveSortKey::FindingsPerPr, "PR당 지적", Some(false)),
            (ModelEvalLiveSortKey::NewTokensMean, "신규 토큰", Some(false)),
            (ModelEvalLiveSortKey::DurationSMean, "소요시간", Some(false)),
        ]
    } else {
        vec![
            (ModelEvalLiveSortKey::Score, "종합 점수", Some(true)),
            (ModelEvalLiveSortKey::SampleCount, "표본 (n)", None),
            (ModelEvalLiveSortKey::OverrideRate, "오탐률", Some(false)),
            (ModelEvalLiveSortKey::MissRate, "누락률", Some(false)),
            (ModelEvalLiveSortKey::FindingsPerReview, "리뷰당 지적", Some(true)),
            (ModelEvalLiveSortKey::NewTokensMean, "신규 토큰", Some(false)),
            (ModelEvalLiveSortKey::DurationSMean, "소요시간", Some(false)),
        ]
    };

    let col_values: Vec<Vec<Option<f64>>> = cols
        .iter()
        .map(|(k, _, _)| {
            rows.iter()
                .map(|r| {
                    if *k == ModelEvalLiveSortKey::Score {
                        r.score
                    } else {
                        k.value_of(r.entry)
                    }
                })
                .collect()
        })
        .collect();

    let mut header_row = h_flex()
        .w_full()
        .items_center()
        .border_b_1()
        .border_color(palette.border)
        .bg(palette.grey.s50)
        .px_3()
        .py_2()
        .child(
            div()
                .w(px(DETAIL_TABLE_MODEL_COL_PX))
                .flex_shrink_0()
                .text_size(text_badge_size())
                .font_semibold()
                .text_color(palette.text_muted)
                .child("순위 / 모델"),
        );

    for (idx, (key, label, _)) in cols.iter().enumerate() {
        let active = *key == sort_key;
        let arrow = if active {
            if sort_dir == ModelEvalSortDir::Desc {
                " ↓"
            } else {
                " ↑"
            }
        } else {
            ""
        };
        let next_key = *key;
        header_row = header_row.child(
            div()
                .id(("eval-live-sort", idx))
                .w(px(DETAIL_TABLE_METRIC_COL_PX))
                .flex_grow(1.0)
                .flex_shrink_0()
                .cursor_pointer()
                .text_right()
                .text_size(text_badge_size())
                .font_semibold()
                .text_color(if active {
                    palette.primary
                } else {
                    palette.text_muted
                })
                .hover(|s| s.text_color(palette.text_main))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let st = &mut this.model_eval_state;
                    if st.live_sort_key == next_key {
                        st.live_sort_dir = st.live_sort_dir.toggled();
                    } else {
                        st.live_sort_key = next_key;
                        st.live_sort_dir = next_key.default_dir();
                    }
                    cx.notify();
                }))
                .child(format!("{label}{arrow}")),
        );
    }

    let mut body = v_flex().w_full();
    for (row_idx, item) in rows.iter().enumerate() {
        let e = item.entry;
        let dot_color = series_color_at(palette, item.color_index);
        let low = e.low_sample || e.n < threshold;
        let mut r_el = h_flex()
            .w_full()
            .items_center()
            .when(row_idx > 0, |r| r.border_t_1().border_color(palette.border))
            .hover(|s| s.bg(palette.grey.s50))
            .px_3()
            .py_2()
            .child(
                h_flex()
                    .w(px(DETAIL_TABLE_MODEL_COL_PX))
                    .flex_shrink_0()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .w(px(24.0))
                            .flex_shrink_0()
                            .text_size(text_badge_size())
                            .font_semibold()
                            .text_color(palette.text_muted)
                            .child(
                                item.rank
                                    .map(|r| format!("#{r}"))
                                    .unwrap_or_else(|| "—".to_string()),
                            ),
                    )
                    .child(div().flex_shrink_0().size(px(8.0)).rounded_full().bg(dot_color))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(text_secondary_size())
                            .font_medium()
                            .text_color(palette.text_main)
                            .truncate()
                            .child(e.display_label()),
                    )
                    .when(low, |el| {
                        el.child(
                            Icon::new(IconName::TriangleAlert)
                                .size(rems(0.8))
                                .text_color(palette.warning.s600),
                        )
                    }),
            );

        for (col_idx, (col_key, _, higher_opt)) in cols.iter().enumerate() {
            let val = if *col_key == ModelEvalLiveSortKey::Score {
                item.score
            } else {
                col_key.value_of(e)
            };
            let is_best = higher_opt
                .is_some_and(|higher| is_best_value(&col_values[col_idx], val, higher));
            let formatted = match col_key {
                ModelEvalLiveSortKey::Score => format_eval_score(item.score),
                ModelEvalLiveSortKey::SampleCount => e.n.to_string(),
                ModelEvalLiveSortKey::FirstPassRate => format_eval_percent(e.first_pass_rate),
                ModelEvalLiveSortKey::AvgRework => format_eval_decimal(e.avg_rework, 2),
                ModelEvalLiveSortKey::InterventionRate => format_eval_percent(e.intervention_rate),
                ModelEvalLiveSortKey::CiPassRate => format_eval_percent(e.ci_pass_rate),
                ModelEvalLiveSortKey::FindingsPerPr => format_eval_decimal(e.findings_per_pr, 2),
                ModelEvalLiveSortKey::OverrideRate => format_eval_percent(e.override_rate),
                ModelEvalLiveSortKey::MissRate => format_eval_percent(e.miss_rate),
                ModelEvalLiveSortKey::FindingsPerReview => {
                    format_eval_decimal(e.findings_per_review, 2)
                }
                ModelEvalLiveSortKey::NewTokensMean => format_eval_tokens(e.new_tokens_mean),
                ModelEvalLiveSortKey::DurationSMean => format_eval_duration(e.duration_s_mean),
            };
            r_el = r_el.child(
                div()
                    .w(px(DETAIL_TABLE_METRIC_COL_PX))
                    .flex_grow(1.0)
                    .flex_shrink_0()
                    .rounded_sm()
                    .px_1p5()
                    .py_0p5()
                    .text_right()
                    .text_size(text_secondary_size())
                    .when(is_best, |d| {
                        d.bg(palette.success.s50)
                            .font_semibold()
                            .text_color(palette.success.s800)
                    })
                    .when(!is_best, |d| d.text_color(palette.text_main))
                    .child(formatted),
            );
        }
        body = body.child(r_el);
    }

    detail_table_card(
        "모델별 상세 지표표",
        "열 헤더를 눌러 정렬할 수 있어요. 표본 수가 부족한 모델은 경고 아이콘으로 표시돼요.",
        header_row.into_any_element(),
        body.into_any_element(),
        detail_table_min_width_px(cols.len()),
        palette,
    )
}

fn render_bench_detail_table(
    ranked: &[RankedBenchScore<'_>],
    sort_key: ModelEvalBenchSortKey,
    sort_dir: ModelEvalSortDir,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mut rows: Vec<&RankedBenchScore<'_>> = ranked.iter().collect();
    rows.sort_by(|a, b| {
        let av = sort_key.value_of(a.score_row).filter(|v| v.is_finite());
        let bv = sort_key.value_of(b.score_row).filter(|v| v.is_finite());
        let cmp = match (av, bv) {
            (Some(x), Some(y)) => match sort_dir {
                ModelEvalSortDir::Asc => x.total_cmp(&y),
                ModelEvalSortDir::Desc => y.total_cmp(&x),
            },
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        };
        cmp.then_with(|| b.score_row.completed_cases.cmp(&a.score_row.completed_cases))
            .then_with(|| a.score_row.key.cmp(&b.score_row.key))
    });

    let cols: Vec<(ModelEvalBenchSortKey, &'static str, Option<bool>)> = vec![
        (ModelEvalBenchSortKey::Score, "종합 점수", Some(true)),
        (ModelEvalBenchSortKey::CompletedCases, "통과/완료", None),
        (ModelEvalBenchSortKey::Accuracy, "정확도", Some(true)),
        (ModelEvalBenchSortKey::Recall, "재현율", Some(true)),
        (ModelEvalBenchSortKey::FpRate, "오탐률(FP)", Some(false)),
        (ModelEvalBenchSortKey::FormatOkRate, "형식 준수율", Some(true)),
        (ModelEvalBenchSortKey::AvgTokens, "평균 토큰", Some(false)),
        (ModelEvalBenchSortKey::AvgDurationS, "평균 시간", Some(false)),
    ];

    let col_values: Vec<Vec<Option<f64>>> = cols
        .iter()
        .map(|(k, _, _)| rows.iter().map(|r| k.value_of(r.score_row)).collect())
        .collect();

    let mut header_row = h_flex()
        .w_full()
        .items_center()
        .border_b_1()
        .border_color(palette.border)
        .bg(palette.grey.s50)
        .px_3()
        .py_2()
        .child(
            div()
                .w(px(DETAIL_TABLE_MODEL_COL_PX))
                .flex_shrink_0()
                .text_size(text_badge_size())
                .font_semibold()
                .text_color(palette.text_muted)
                .child("순위 / 후보"),
        );

    for (idx, (key, label, _)) in cols.iter().enumerate() {
        let active = *key == sort_key;
        let arrow = if active {
            if sort_dir == ModelEvalSortDir::Desc {
                " ↓"
            } else {
                " ↑"
            }
        } else {
            ""
        };
        let next_key = *key;
        header_row = header_row.child(
            div()
                .id(("eval-bench-sort", idx))
                .w(px(DETAIL_TABLE_METRIC_COL_PX))
                .flex_grow(1.0)
                .flex_shrink_0()
                .cursor_pointer()
                .text_right()
                .text_size(text_badge_size())
                .font_semibold()
                .text_color(if active {
                    palette.primary
                } else {
                    palette.text_muted
                })
                .hover(|s| s.text_color(palette.text_main))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let st = &mut this.model_eval_state;
                    if st.bench_sort_key == next_key {
                        st.bench_sort_dir = st.bench_sort_dir.toggled();
                    } else {
                        st.bench_sort_key = next_key;
                        st.bench_sort_dir = next_key.default_dir();
                    }
                    cx.notify();
                }))
                .child(format!("{label}{arrow}")),
        );
    }

    let mut body = v_flex().w_full();
    for (row_idx, item) in rows.iter().enumerate() {
        let s = item.score_row;
        let dot_color = series_color_at(palette, item.color_index);
        let mut r_el = h_flex()
            .w_full()
            .items_center()
            .when(row_idx > 0, |r| r.border_t_1().border_color(palette.border))
            .hover(|st| st.bg(palette.grey.s50))
            .px_3()
            .py_2()
            .child(
                h_flex()
                    .w(px(DETAIL_TABLE_MODEL_COL_PX))
                    .flex_shrink_0()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .w(px(24.0))
                            .flex_shrink_0()
                            .text_size(text_badge_size())
                            .font_semibold()
                            .text_color(palette.text_muted)
                            .child(
                                item.rank
                                    .map(|r| format!("#{r}"))
                                    .unwrap_or_else(|| "—".to_string()),
                            ),
                    )
                    .child(div().flex_shrink_0().size(px(8.0)).rounded_full().bg(dot_color))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(text_secondary_size())
                            .font_medium()
                            .text_color(palette.text_main)
                            .truncate()
                            .child(s.display_label()),
                    ),
            );

        for (col_idx, (col_key, _, higher_opt)) in cols.iter().enumerate() {
            let val = col_key.value_of(s);
            let is_best = higher_opt
                .is_some_and(|higher| is_best_value(&col_values[col_idx], val, higher));
            let formatted = match col_key {
                ModelEvalBenchSortKey::Score => format_eval_score(s.score),
                ModelEvalBenchSortKey::CompletedCases => {
                    if s.error_cases > 0 {
                        format!("{} / {} (오류 {})", s.passed_cases, s.completed_cases, s.error_cases)
                    } else {
                        format!("{} / {}", s.passed_cases, s.completed_cases)
                    }
                }
                ModelEvalBenchSortKey::Accuracy => format_eval_percent(s.accuracy),
                ModelEvalBenchSortKey::Recall => format_eval_percent(s.recall),
                ModelEvalBenchSortKey::FpRate => format_eval_percent(s.fp_rate),
                ModelEvalBenchSortKey::FormatOkRate => format_eval_percent(s.format_ok_rate),
                ModelEvalBenchSortKey::AvgTokens => format_eval_tokens(s.avg_tokens),
                ModelEvalBenchSortKey::AvgDurationS => format_eval_duration(s.avg_duration_s),
            };
            r_el = r_el.child(
                div()
                    .w(px(DETAIL_TABLE_METRIC_COL_PX))
                    .flex_grow(1.0)
                    .flex_shrink_0()
                    .rounded_sm()
                    .px_1p5()
                    .py_0p5()
                    .text_right()
                    .text_size(text_secondary_size())
                    .when(is_best, |d| {
                        d.bg(palette.success.s50)
                            .font_semibold()
                            .text_color(palette.success.s800)
                    })
                    .when(!is_best, |d| d.text_color(palette.text_main))
                    .child(formatted),
            );
        }
        body = body.child(r_el);
    }

    detail_table_card(
        "후보 모델별 벤치마크 상세 지표",
        "열 헤더를 눌러 정렬할 수 있어요. 정확도·재현율·오탐률·효율을 비교해 보세요.",
        header_row.into_any_element(),
        body.into_any_element(),
        detail_table_min_width_px(cols.len()),
        palette,
    )
}

fn detail_table_card(
    title: &str,
    subtitle: &str,
    header_row: AnyElement,
    body: AnyElement,
    min_width_px: f32,
    palette: &TpPalette,
) -> AnyElement {
    v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_hidden()
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .border_b_1()
                .border_color(palette.border)
                .px_4()
                .py_3()
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(title.to_string()),
                        )
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child(subtitle.to_string()),
                        ),
                )
                .child(pill_badge("항목별 최고값 강조", PillTone::Success, palette, None)),
        )
        .child(
            HorizontalScrollRow::new(("eval-table-x", hash_id(title))).child(
                v_flex()
                    .flex_1()
                    .min_w(px(min_width_px))
                    .w_full()
                    .child(header_row)
                    .child(body),
            ),
        )
        .into_any_element()
}

// ------------------------------------------------------------ Benchmark Control Panel

fn render_benchmark_control_panel(
    shell: &DesktopShell,
    suites: &[ModelEvalSuite],
    selected_candidate_count: usize,
    unavailable_candidate_count: usize,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.model_eval_state;
    let active_run = st.active_run_summary();
    let is_running = active_run.is_some_and(|r| r.status.is_running());
    let selected_case_count: usize = suites
        .iter()
        .filter(|s| st.selected_suites.contains(&s.id))
        .map(|s| s.case_count)
        .sum();
    let estimated_tasks = selected_case_count * selected_candidate_count;
    let exceeds_max = selected_candidate_count > MAX_BENCHMARK_CANDIDATES;
    let can_start = !st.selected_suites.is_empty()
        && selected_candidate_count > 0
        && !exceeds_max
        && !st.starting;

    let top_row = h_flex()
        .w_full()
        .flex_wrap()
        .items_start()
        .justify_between()
        .gap_3()
        .child(
            v_flex()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child("골든셋 스위트 및 실행 제어"),
                )
                .child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(format!(
                            "실행할 스위트와 위 후보 모델을 고른 뒤 벤치마크를 시작하세요. (예상 작업: {estimated_tasks}건)"
                        )),
                ),
        )
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    Button::new("eval-bench-start")
                        .icon(IconName::Bot)
                        .label(if st.starting {
                            "시작 중…"
                        } else {
                            "선택 모델 벤치마크 실행"
                        })
                        .small()
                        .primary()
                        .disabled(!can_start)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.start_model_eval_benchmark(cx);
                        })),
                )
                .child(
                    Button::new("eval-bench-stop")
                        .label(if st.stopping { "중지 중…" } else { "중지" })
                        .small()
                        .outline()
                        .disabled(!is_running || st.stopping)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.stop_model_eval_benchmark(cx);
                        })),
                ),
        );

    // Suite cards
    let mut suite_grid = h_flex().w_full().flex_wrap().gap_2();
    for (idx, suite) in suites.iter().enumerate() {
        let checked = st.selected_suites.contains(&suite.id);
        let sid = suite.id.clone();
        let verdict_summary = suite
            .verdict_counts
            .iter()
            .map(|(k, v)| format!("{k} {v}"))
            .collect::<Vec<_>>()
            .join(" · ");

        suite_grid = suite_grid.child(
            v_flex()
                .id(("eval-suite-card", idx))
                .w(rems(16.0))
                .flex_grow(1.0)
                .cursor_pointer()
                .gap_1()
                .rounded_lg()
                .border_1()
                .border_color(if checked {
                    palette.primary_scale.s400
                } else {
                    palette.border
                })
                .bg(if checked {
                    palette.primary_scale.s50
                } else {
                    palette.surface
                })
                .hover(|s| {
                    if checked {
                        s
                    } else {
                        s.bg(palette.grey.s50)
                    }
                })
                .p_3()
                .on_click(cx.listener(move |this, _, _, cx| {
                    toggle_selected_model_key(&mut this.model_eval_state.selected_suites, &sid);
                    cx.notify();
                }))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(suite.label.clone()),
                        )
                        .child(pill_badge(
                            format!("{}건", suite.case_count),
                            if checked {
                                PillTone::Info
                            } else {
                                PillTone::Neutral
                            },
                            palette,
                            None,
                        )),
                )
                .when(!suite.description.trim().is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(text_badge_size())
                            .text_color(palette.text_muted)
                            .child(suite.description.clone()),
                    )
                })
                .when(!verdict_summary.is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(rems(0.68))
                            .font_medium()
                            .text_color(palette.text_muted)
                            .child(verdict_summary),
                    )
                }),
        );
    }

    // Recent runs picker
    let run_picker_label = active_run
        .map(format_run_option_label)
        .unwrap_or_else(|| "실행 이력이 아직 없어요".to_string());

    let mut run_section = v_flex()
        .w_full()
        .gap_2()
        .pt_3()
        .border_t_1()
        .border_color(palette.border)
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(text_badge_size())
                        .font_semibold()
                        .text_color(palette.text_muted)
                        .child("최근 실행 이력"),
                )
                .child(
                    h_flex()
                        .id("eval-run-picker-toggle")
                        .flex_1()
                        .max_w(rems(36.0))
                        .cursor_pointer()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .px_3()
                        .py_1p5()
                        .when(!st.runs.is_empty(), |el| {
                            el.hover(|s| s.bg(palette.grey.s50)).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.model_eval_state.run_picker_open =
                                        !this.model_eval_state.run_picker_open;
                                    cx.notify();
                                },
                            ))
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(text_badge_size())
                                .text_color(palette.text_main)
                                .child(run_picker_label),
                        )
                        .child(
                            Icon::new(if st.run_picker_open {
                                IconName::ChevronUp
                            } else {
                                IconName::ChevronDown
                            })
                            .size(rems(0.85))
                            .text_color(palette.text_muted),
                        ),
                ),
        );

    if st.run_picker_open && !st.runs.is_empty() {
        let mut list = v_flex()
            .w_full()
            .rounded_lg()
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .overflow_hidden();
        let active_id = st.active_run_id();
        for (idx, run) in st.runs.iter().enumerate() {
            let selected = active_id == Some(run.id);
            let run_id = run.id;
            list = list.child(
                h_flex()
                    .id(("eval-run-opt", idx))
                    .cursor_pointer()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .when(idx > 0, |r| r.border_t_1().border_color(palette.border))
                    .bg(if selected {
                        palette.primary_scale.s50
                    } else {
                        palette.surface
                    })
                    .hover(|s| s.bg(palette.grey.s50))
                    .px_3()
                    .py_2()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.model_eval_state.run_picker_open = false;
                        this.select_model_eval_run(run_id, cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(text_badge_size())
                            .font_medium()
                            .text_color(palette.text_main)
                            .child(format_run_option_label(run)),
                    )
                    .when(selected, |r| {
                        r.child(
                            Icon::new(IconName::Check)
                                .size(rems(0.8))
                                .text_color(palette.primary),
                        )
                    }),
            );
        }
        run_section = run_section.child(list);
    }

    // Active run progress bar
    if let Some(run) = active_run {
        let ratio = run.progress_ratio().clamp(0.0, 1.0) as f32;
        let pct = (ratio * 100.0).round() as u32;
        let fill_color = match run.status {
            ModelEvalRunStatus::Failed => palette.danger.s500,
            ModelEvalRunStatus::Stopped => palette.warning.s500,
            ModelEvalRunStatus::Done => palette.success.s500,
            _ => palette.primary,
        };
        run_section = run_section.child(
            v_flex()
                .w_full()
                .gap_1p5()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .p_3()
                .child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(text_badge_size())
                                        .font_semibold()
                                        .text_color(palette.text_main)
                                        .child(format!("실행 #{}", run.id)),
                                )
                                .child(pill_badge(
                                    run.status.label(),
                                    run_status_to_pill(run.status),
                                    palette,
                                    None,
                                ))
                                .child(
                                    div()
                                        .text_size(text_badge_size())
                                        .text_color(palette.text_muted)
                                        .child(format!("스위트: {}", run.suites.join(", "))),
                                ),
                        )
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .font_medium()
                                .text_color(palette.text_main)
                                .child(format!(
                                    "{} / {} ({pct}%)",
                                    run.completed_tasks, run.total_tasks
                                )),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(8.0))
                        .rounded_full()
                        .bg(palette.grey.s200)
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(gpui_kit::relative(ratio))
                                .rounded_full()
                                .bg(fill_color),
                        ),
                )
                .when_some(run.error.as_deref().filter(|e| !e.trim().is_empty()), |col, err| {
                    col.child(
                        div()
                            .text_size(text_badge_size())
                            .font_medium()
                            .text_color(palette.danger.s700)
                            .child(format!("실행 오류: {err}")),
                    )
                }),
        );
    }

    if exceeds_max {
        run_section = run_section.child(
            div()
                .text_size(text_badge_size())
                .font_medium()
                .text_color(palette.warning.s700)
                .child(format!(
                    "후보 모델은 한 번에 최대 {MAX_BENCHMARK_CANDIDATES}개까지 실행할 수 있어요. (현재 {selected_candidate_count}개 선택)"
                )),
        );
    } else if unavailable_candidate_count > 0 {
        run_section = run_section.child(
            div()
                .text_size(text_badge_size())
                .text_color(palette.warning.s700)
                .child(format!(
                    "미설치 CLI 후보 {unavailable_candidate_count}개가 포함되어 있어요. 실행 시 해당 케이스가 오류로 기록될 수 있어요."
                )),
        );
    }

    if let Some(err) = st.action_error.as_deref() {
        run_section = run_section.child(
            div()
                .text_size(text_badge_size())
                .font_medium()
                .text_color(palette.danger.s700)
                .child(err.to_string()),
        );
    }

    v_flex()
        .w_full()
        .gap_4()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .child(top_row)
        .child(
            v_flex()
                .w_full()
                .gap_2()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .font_semibold()
                                .text_color(palette.text_muted)
                                .child("골든셋 스위트"),
                        )
                        .child(
                            Button::new("eval-suites-select-all")
                                .label("전체 선택")
                                .small()
                                .ghost()
                                .disabled(suites.is_empty())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.select_all_benchmark_suites(cx);
                                })),
                        ),
                )
                .child(if suites.is_empty() {
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child("등록된 골든셋 스위트가 없어요.")
                        .into_any_element()
                } else {
                    suite_grid.into_any_element()
                }),
        )
        .child(run_section)
        .into_any_element()
}

// ------------------------------------------------------------ Case Comparison Table

fn render_case_comparison_table(
    cases: &[ModelEvalCaseRow],
    candidates: &[(ModelEvalCandidate, usize)],
    expanded_case_id: Option<&str>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    if cases.is_empty() {
        return eval_empty_card(
            "아직 케이스별 판정 결과가 없어요. 벤치마크가 진행되면 실시간으로 표시돼요.",
            palette,
        );
    }
    if candidates.is_empty() {
        return div().into_any_element();
    }

    let mut header = h_flex()
        .w_full()
        .items_center()
        .border_b_1()
        .border_color(palette.border)
        .bg(palette.grey.s50)
        .px_3()
        .py_2()
        .child(
            div()
                .w(px(CASE_MATRIX_CASE_COL_PX))
                .flex_shrink_0()
                .text_size(text_badge_size())
                .font_semibold()
                .text_color(palette.text_muted)
                .child("케이스"),
        )
        .child(
            div()
                .w(px(CASE_MATRIX_SUITE_COL_PX))
                .flex_shrink_0()
                .text_size(text_badge_size())
                .font_semibold()
                .text_color(palette.text_muted)
                .child("스위트"),
        )
        .child(
            div()
                .w(px(CASE_MATRIX_VERDICT_COL_PX))
                .flex_shrink_0()
                .text_size(text_badge_size())
                .font_semibold()
                .text_color(palette.text_muted)
                .child("기대 Verdict"),
        );

    for (cand, color_idx) in candidates {
        let dot_color = series_color_at(palette, *color_idx);
        header = header.child(
            h_flex()
                .w(px(CASE_MATRIX_CAND_COL_PX))
                .flex_grow(1.0)
                .flex_shrink_0()
                .items_center()
                .gap_1p5()
                .child(div().flex_shrink_0().size(px(8.0)).rounded_full().bg(dot_color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(text_badge_size())
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child(cand.display_label()),
                ),
        );
    }

    let mut body = v_flex().w_full();
    for (idx, entry) in cases.iter().enumerate() {
        let expanded = expanded_case_id == Some(entry.case_id.as_str());
        let cid = entry.case_id.clone();

        let mut row = h_flex()
            .id(("eval-case-row", idx))
            .w_full()
            .cursor_pointer()
            .items_center()
            .when(idx > 0, |r| r.border_t_1().border_color(palette.border))
            .bg(if expanded {
                palette.grey.s50
            } else {
                palette.surface
            })
            .hover(|s| s.bg(palette.grey.s50))
            .px_3()
            .py_2p5()
            .on_click(cx.listener(move |this, _, _, cx| {
                let st = &mut this.model_eval_state;
                if st.expanded_case_id.as_deref() == Some(cid.as_str()) {
                    st.expanded_case_id = None;
                } else {
                    st.expanded_case_id = Some(cid.clone());
                }
                cx.notify();
            }))
            .child(
                v_flex()
                    .w(px(CASE_MATRIX_CASE_COL_PX))
                    .flex_shrink_0()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Icon::new(if expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .size(rems(0.85))
                                .text_color(palette.text_muted),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(text_badge_size())
                                    .font_semibold()
                                    .text_color(palette.text_main)
                                    .child(entry.case_id.clone()),
                            ),
                    )
                    .when(!entry.description.trim().is_empty(), |col| {
                        col.child(
                            div()
                                .pl_5()
                                .truncate()
                                .text_size(rems(0.68))
                                .text_color(palette.text_muted)
                                .child(entry.description.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .w(px(CASE_MATRIX_SUITE_COL_PX))
                    .flex_shrink_0()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child(entry.suite.clone()),
            )
            .child(
                div()
                    .w(px(CASE_MATRIX_VERDICT_COL_PX))
                    .flex_shrink_0()
                    .child(match entry.expected_verdict.as_deref() {
                        Some(v) => pill_badge(
                            v,
                            if v == "approve" {
                                PillTone::Success
                            } else {
                                PillTone::Warning
                            },
                            palette,
                            None,
                        ),
                        None => div()
                            .text_size(text_badge_size())
                            .text_color(palette.text_muted)
                            .child("—")
                            .into_any_element(),
                    }),
            );

        for (cand, _) in candidates {
            let cell = entry.results.get(&cand.key);
            let (label, tone) = case_cell_badge(cell);
            row = row.child(
                h_flex()
                    .w(px(CASE_MATRIX_CAND_COL_PX))
                    .flex_grow(1.0)
                    .flex_shrink_0()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .child(pill_badge(label, tone, palette, None))
                    .when_some(cell.and_then(|c| c.verdict.as_deref()), |r, v| {
                        r.child(
                            div()
                                .text_size(rems(0.68))
                                .text_color(palette.text_muted)
                                .child(v.to_string()),
                        )
                    }),
            );
        }

        body = body.child(row);

        if expanded {
            let mut cards_grid = h_flex().w_full().flex_wrap().items_stretch().gap_3();
            for (cand, color_idx) in candidates {
                let cell = entry.results.get(&cand.key);
                let (label, tone) = case_cell_badge(cell);
                let dot_color = series_color_at(palette, *color_idx);

                let card_body: AnyElement = match cell {
                    None => div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child("아직 결과가 기록되지 않았어요.")
                        .into_any_element(),
                    Some(c) => {
                        let meta_line = h_flex()
                            .flex_wrap()
                            .gap_3()
                            .text_size(rems(0.68))
                            .text_color(palette.text_muted)
                            .child(format!(
                                "verdict: {}",
                                c.verdict.as_deref().unwrap_or("—")
                            ))
                            .child(format!(
                                "토큰: {}",
                                format_eval_tokens(c.new_tokens.map(|v| v as f64))
                            ))
                            .child(format!("시간: {}", format_eval_duration(c.duration_s)))
                            .child(format!("지적: {}건", c.findings_count));

                        let failures_el: AnyElement = if c.failures.is_empty() {
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.success.s700)
                                .child("모든 루브릭 조건을 통과했어요.")
                                .into_any_element()
                        } else {
                            let mut list = v_flex().gap_0p5();
                            for f in &c.failures {
                                list = list.child(
                                    div()
                                        .text_size(text_badge_size())
                                        .text_color(palette.danger.s700)
                                        .child(format!("• {f}")),
                                );
                            }
                            list.into_any_element()
                        };

                        v_flex()
                            .gap_2()
                            .child(meta_line)
                            .when_some(
                                c.error.as_deref().filter(|e| !e.trim().is_empty()),
                                |col, err| {
                                    col.child(
                                        div()
                                            .rounded_md()
                                            .border_1()
                                            .border_color(palette.danger.s200)
                                            .bg(palette.danger.s50)
                                            .px_2p5()
                                            .py_1p5()
                                            .text_size(text_badge_size())
                                            .text_color(palette.danger.s800)
                                            .child(format!("실행 오류: {err}")),
                                    )
                                },
                            )
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(rems(0.68))
                                            .font_semibold()
                                            .text_color(palette.text_muted)
                                            .child("루브릭 채점 사유"),
                                    )
                                    .child(failures_el),
                            )
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(rems(0.68))
                                            .font_semibold()
                                            .text_color(palette.text_muted)
                                            .child("출력 요약"),
                                    )
                                    .child(
                                        div()
                                            .id((
                                                "eval-case-out",
                                                hash_id(&format!("{}:{}", entry.case_id, cand.key)),
                                            ))
                                            .max_h(px(180.0))
                                            .overflow_y_scroll()
                                            .rounded_md()
                                            .border_1()
                                            .border_color(palette.border)
                                            .bg(palette.grey.s50)
                                            .p_2()
                                            .text_size(rems(0.68))
                                            .text_color(palette.text_main)
                                            .child(if c.output_text.trim().is_empty() {
                                                "(출력 없음)".to_string()
                                            } else {
                                                c.output_text.clone()
                                            }),
                                    ),
                            )
                            .into_any_element()
                    }
                };

                cards_grid = cards_grid.child(
                    v_flex()
                        .w(rems(20.0))
                        .flex_grow(1.0)
                        .gap_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .p_3()
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .size(px(8.0))
                                                .rounded_full()
                                                .bg(dot_color),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(text_badge_size())
                                                .font_semibold()
                                                .text_color(palette.text_main)
                                                .child(cand.display_label()),
                                        ),
                                )
                                .child(pill_badge(label, tone, palette, None)),
                        )
                        .child(card_body),
                );
            }

            body = body.child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .border_t_1()
                    .border_color(palette.border)
                    .bg(palette.grey.s50)
                    .p_4()
                    .when(!entry.description.trim().is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_main)
                                .child(format!("케이스 설명: {}", entry.description)),
                        )
                    })
                    .child(cards_grid),
            );
        }
    }

    v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_hidden()
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .border_b_1()
                .border_color(palette.border)
                .px_4()
                .py_3()
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child("골든셋 케이스별 판정 비교"),
                        )
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child("케이스 행을 클릭하면 모델별 verdict, 출력 요약, 루브릭 채점 사유를 나란히 볼 수 있어요."),
                        ),
                )
                .child(pill_badge(
                    format!("{}개 케이스", cases.len()),
                    PillTone::Neutral,
                    palette,
                    None,
                )),
        )
        .child(
            HorizontalScrollRow::new("eval-case-table-x").child(
                v_flex()
                    .flex_1()
                    .min_w(px(case_matrix_min_width_px(candidates.len())))
                    .w_full()
                    .child(header)
                    .child(body),
            ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{dark_palette, light_palette};
    use crate::ui::card_inner_width_px;
    use tp_core::AgentModel;

    #[test]
    fn chart_cards_min_width_accommodates_fixed_canvas_and_chrome() {
        assert!(
            card_inner_width_px(RADAR_CARD_MIN_W, CHART_CARD_PADDING_PX, CHART_CARD_BORDER_PX)
                >= RADAR_BOX_W,
            "radar card inner width must fit radar canvas ({RADAR_BOX_W}px)"
        );
        assert!(
            card_inner_width_px(SCATTER_CARD_MIN_W, CHART_CARD_PADDING_PX, CHART_CARD_BORDER_PX)
                >= SCATTER_BOX_W,
            "scatter card inner width must fit scatter canvas ({SCATTER_BOX_W}px)"
        );
    }

    #[test]
    fn detail_and_case_tables_min_width_covers_columns_and_padding() {
        // 8 benchmark metric columns + 1 model column + 24px row padding = 970px.
        let bench_w = detail_table_min_width_px(8);
        assert_eq!(bench_w, 210.0 + 8.0 * 92.0 + 24.0);

        // 3 candidates + 3 fixed columns (230 + 100 + 110) + 24px padding = 914px.
        let matrix_w = case_matrix_min_width_px(3);
        assert_eq!(matrix_w, 230.0 + 100.0 + 110.0 + 3.0 * 150.0 + 24.0);
    }

    #[test]
    fn series_color_palette_has_distinct_colors_in_light_and_dark() {
        for palette in [light_palette(), dark_palette()] {
            let colors: Vec<Hsla> = (0..6).map(|i| series_color_at(&palette, i)).collect();
            for i in 0..colors.len() {
                for j in (i + 1)..colors.len() {
                    assert_ne!(colors[i], colors[j], "palette slot {i} and {j} must differ");
                }
            }
        }
    }

    #[test]
    fn build_benchmark_catalog_options_merges_catalog_and_run_candidates() {
        let mut available = HashMap::new();
        available.insert("claude".to_string(), true);
        available.insert("codex".to_string(), false);
        let mut models = HashMap::new();
        models.insert(
            "claude".to_string(),
            vec![AgentModel {
                id: "sonnet-4".to_string(),
                name: "Sonnet 4".to_string(),
                efforts: vec!["medium".to_string(), "high".to_string()],
                default_effort: Some("medium".to_string()),
            }],
        );
        let mut efforts = HashMap::new();
        efforts.insert("codex".to_string(), vec!["high".to_string()]);
        let catalog = ModelEvalCandidateCatalog {
            tools: vec!["claude".to_string(), "codex".to_string()],
            available,
            models,
            efforts,
            agy_neon_reason: None,
        };
        let run_cands = vec![
            ModelEvalCandidate::new("claude", "sonnet-4", "high", false),
            ModelEvalCandidate::new("claude", "opus-4", "high", true),
        ];

        let opts = build_benchmark_catalog_options(Some(&catalog), &run_cands);
        assert_eq!(opts.len(), 4);
        assert_eq!(opts[0].key, "claude:sonnet-4:medium");
        assert!(opts[0].available);
        assert!(!opts[0].in_current_run);
        assert_eq!(opts[1].key, "claude:sonnet-4:high");
        assert!(opts[1].in_current_run);
        assert_eq!(opts[2].key, "codex:default:high");
        assert!(!opts[2].available);
        assert_eq!(opts[3].key, "claude:opus-4:high:ultracode");
        assert!(opts[3].in_current_run);
    }

    #[test]
    fn rank_live_entries_filters_and_puts_none_scores_last() {
        let entries = vec![
            ModelEvalLiveEntry {
                key: "a".to_string(),
                score: None,
                n: 5,
                ..Default::default()
            },
            ModelEvalLiveEntry {
                key: "b".to_string(),
                score: Some(72.5),
                n: 20,
                ..Default::default()
            },
            ModelEvalLiveEntry {
                key: "c".to_string(),
                score: Some(88.0),
                n: 12,
                ..Default::default()
            },
        ];
        let selected: HashSet<String> = ["a", "b", "c"].into_iter().map(String::from).collect();
        let colors: HashMap<String, usize> = [("a", 0), ("b", 1), ("c", 2)]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();

        let ranked = rank_live_entries(&entries, &[], &selected, &colors);
        assert_eq!(ranked.len(), 3);
        assert_eq!(ranked[0].entry.key, "c");
        assert_eq!(ranked[0].rank, Some(1));
        assert_eq!(ranked[0].color_index, 2);
        assert_eq!(ranked[1].entry.key, "b");
        assert_eq!(ranked[1].rank, Some(2));
        assert_eq!(ranked[2].entry.key, "a");
        assert_eq!(ranked[2].rank, None);

        // Tied scores share the same rank (#1, #1, #3).
        let tied_entries = vec![
            ModelEvalLiveEntry {
                key: "a".to_string(),
                score: Some(80.0),
                n: 10,
                ..Default::default()
            },
            ModelEvalLiveEntry {
                key: "b".to_string(),
                score: Some(90.0),
                n: 12,
                ..Default::default()
            },
            ModelEvalLiveEntry {
                key: "c".to_string(),
                score: Some(90.0),
                n: 8,
                ..Default::default()
            },
        ];
        let tied = rank_live_entries(&tied_entries, &[], &selected, &colors);
        assert_eq!(tied[0].entry.key, "b");
        assert_eq!(tied[0].rank, Some(1));
        assert_eq!(tied[1].entry.key, "c");
        assert_eq!(tied[1].rank, Some(1));
        assert_eq!(tied[2].entry.key, "a");
        assert_eq!(tied[2].rank, Some(3));
    }

    #[test]
    fn state_reset_and_leave_invalidates_request_slots() {
        let mut st = ModelEvalViewState::new();
        let t_live = st.live_req.begin();
        let t_poll = st.poll_slot.begin_with(Some(42));
        st.live_loading = true;
        st.hovered_model_key = Some("claude:sonnet:medium".to_string());

        st.leave_view();
        assert!(!st.live_req.is_current(t_live));
        assert!(!st.poll_slot.is_current(t_poll));
        assert!(!st.live_loading);
        assert!(st.hovered_model_key.is_none());

        st.mode = ModelEvalMode::Benchmark;
        st.runs_loaded = true;
        st.reset_for_profile_switch();
        assert_eq!(st.mode, ModelEvalMode::Benchmark);
        assert!(!st.runs_loaded);
    }

    #[test]
    fn format_helpers_and_best_value_tie_highlighting() {
        assert_eq!(format_eval_decimal(Some(1.234), 2), "1.23");
        assert_eq!(format_eval_decimal(None, 2), "—");
        assert_eq!(format_eval_decimal(Some(f64::NAN), 2), "—");

        let vals = vec![Some(80.0), Some(95.0), Some(95.0), None];
        assert!(is_best_value(&vals, Some(95.0), true));
        assert!(!is_best_value(&vals, Some(80.0), true));
        assert!(is_best_value(&vals, Some(80.0), false));
        assert!(!is_best_value(&vals, None, true));

        let run = ModelEvalRunSummary {
            id: 7,
            status: ModelEvalRunStatus::Done,
            suites: vec!["review".to_string(), "work_brief".to_string()],
            total_tasks: 20,
            completed_tasks: 20,
            started_at: "2026-12-22T01:02:03Z".to_string(),
            best_score: Some(84.5),
            ..Default::default()
        };
        let label = format_run_option_label(&run);
        assert!(label.contains("#7"));
        assert!(label.contains("완료"));
        assert!(label.contains("20/20"));
        assert!(label.contains("84.5"));
        assert!(label.contains("review, work_brief"));
    }

    #[test]
    fn live_low_sample_default_selection_and_toggle_behavior() {
        let mixed = vec![
            ModelEvalLiveEntry {
                key: "suf_a".to_string(),
                n: 20,
                low_sample: false,
                score: Some(80.0),
                ..Default::default()
            },
            ModelEvalLiveEntry {
                key: "suf_b".to_string(),
                n: 16,
                low_sample: false,
                score: Some(70.0),
                ..Default::default()
            },
            ModelEvalLiveEntry {
                key: "low_top".to_string(),
                n: 2,
                low_sample: true,
                score: Some(99.0),
                ..Default::default()
            },
        ];

        let (suf, low) = partition_live_models(&mixed);
        assert_eq!(suf.len(), 2);
        assert_eq!(low.len(), 1);

        let default_sel = resolve_live_default_selection(&mixed);
        assert_eq!(
            default_sel,
            ["suf_a", "suf_b"].into_iter().map(String::from).collect()
        );
        assert!(!resolve_live_low_sample_expanded(&mixed, None));
        assert!(resolve_live_low_sample_expanded(&mixed, Some(true)));

        // Re-ranking default selection excludes low_top.
        let colors: HashMap<String, usize> = [("suf_a", 0), ("suf_b", 1), ("low_top", 2)]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        let initial_ranked = rank_live_entries(&mixed, &[], &default_sel, &colors);
        assert_eq!(
            initial_ranked
                .iter()
                .map(|r| (r.entry.key.as_str(), r.rank))
                .collect::<Vec<_>>(),
            vec![("suf_a", Some(1)), ("suf_b", Some(2))]
        );

        // Collapsed select-all targets sufficient models only; expanded targets all models.
        let (collapsed_target, suf_only) = resolve_live_select_all_target(&mixed, false);
        assert!(suf_only);
        assert_eq!(
            collapsed_target,
            ["suf_a", "suf_b"].into_iter().map(String::from).collect()
        );
        let (expanded_target, suf_only_exp) = resolve_live_select_all_target(&mixed, true);
        assert!(!suf_only_exp);
        assert_eq!(
            expanded_target,
            ["suf_a", "suf_b", "low_top"]
                .into_iter()
                .map(String::from)
                .collect()
        );

        // Individual override toggle adds low_top and drops stale keys.
        let ov: HashSet<String> = ["suf_a", "low_top", "stale"]
            .into_iter()
            .map(String::from)
            .collect();
        let effective = resolve_live_effective_selection(&mixed, Some(&ov));
        assert_eq!(
            effective,
            ["suf_a", "low_top"].into_iter().map(String::from).collect()
        );
        let added_ranked = rank_live_entries(&mixed, &[], &effective, &colors);
        assert_eq!(added_ranked[0].entry.key, "low_top");
        assert_eq!(added_ranked[0].rank, Some(1));

        // ModelEvalViewState toggle and reset.
        let mut st = ModelEvalViewState::new();
        st.live_response = Some(ModelEvalLiveResponse {
            models: mixed.clone(),
            ..Default::default()
        });
        assert!(!st.effective_live_low_sample_expanded());
        st.toggle_live_low_sample_expanded();
        assert!(st.effective_live_low_sample_expanded());
        st.live_selected_override = Some(ov);
        st.live_low_sample_expanded = None;
        st.live_selected_override = None;
        assert_eq!(st.effective_live_selected(), default_sel);
        assert!(!st.effective_live_low_sample_expanded());
    }

    #[test]
    fn live_low_sample_fallback_when_all_models_are_low_sample() {
        let only_low = vec![
            ModelEvalLiveEntry {
                key: "low_1".to_string(),
                n: 3,
                low_sample: true,
                score: Some(60.0),
                ..Default::default()
            },
            ModelEvalLiveEntry {
                key: "low_2".to_string(),
                n: 5,
                low_sample: true,
                score: Some(80.0),
                ..Default::default()
            },
        ];

        assert_eq!(
            resolve_live_default_selection(&only_low),
            ["low_1", "low_2"].into_iter().map(String::from).collect()
        );
        assert!(resolve_live_low_sample_expanded(&only_low, None));
        assert!(!resolve_live_low_sample_expanded(&only_low, Some(false)));

        let (target, suf_only) = resolve_live_select_all_target(&only_low, false);
        assert!(!suf_only);
        assert_eq!(
            target,
            ["low_1", "low_2"].into_iter().map(String::from).collect()
        );

        let mut st = ModelEvalViewState::new();
        st.live_response = Some(ModelEvalLiveResponse {
            models: only_low,
            ..Default::default()
        });
        assert!(st.effective_live_low_sample_expanded());
        assert_eq!(st.effective_live_selected().len(), 2);

        // Switching to a dataset with no models keeps it empty & collapsed.
        st.live_response = Some(ModelEvalLiveResponse::default());
        assert!(!st.effective_live_low_sample_expanded());
        assert!(st.effective_live_selected().is_empty());
    }

    #[test]
    fn model_eval_run_detail_needs_refresh_tracks_status_progress_and_completion() {
        let base = ModelEvalRunSummary {
            id: 42,
            status: ModelEvalRunStatus::Running,
            total_tasks: 10,
            completed_tasks: 2,
            started_at: "2026-12-22T01:00:00Z".to_string(),
            finished_at: None,
            error: None,
            ..Default::default()
        };

        // PR #581 (#121): Running run must refresh detail even when id matches.
        assert!(model_eval_run_detail_needs_refresh(&base, &base));

        // Progress increased while away -> refresh.
        let progressed = ModelEvalRunSummary {
            completed_tasks: 7,
            ..base.clone()
        };
        assert!(model_eval_run_detail_needs_refresh(&base, &progressed));

        // Finished while away -> refresh.
        let done = ModelEvalRunSummary {
            status: ModelEvalRunStatus::Done,
            completed_tasks: 10,
            finished_at: Some("2026-12-22T01:05:00Z".to_string()),
            ..base.clone()
        };
        assert!(model_eval_run_detail_needs_refresh(&base, &done));

        // Matching finished run does not trigger redundant refetch, even when list_runs
        // attaches `best_score` / `candidate_summaries` omitted by get_run_detail.
        let done_from_list = ModelEvalRunSummary {
            best_score: Some(88.5),
            ..done.clone()
        };
        assert!(!model_eval_run_detail_needs_refresh(&done, &done_from_list));

        // Error or id change -> refresh.
        let errored = ModelEvalRunSummary {
            status: ModelEvalRunStatus::Failed,
            error: Some("timeout".to_string()),
            ..done.clone()
        };
        assert!(model_eval_run_detail_needs_refresh(&done, &errored));

        let mut st = ModelEvalViewState::new();
        st.runs = vec![done_from_list.clone()];
        assert!(
            st.needs_active_run_detail_refresh(42),
            "missing active_run_detail must refresh"
        );

        st.active_run_detail = Some(ModelEvalRunDetail {
            run: base,
            ..Default::default()
        });
        assert!(
            st.needs_active_run_detail_refresh(42),
            "stale running detail must refresh once runs list shows Done"
        );

        st.active_run_detail = Some(ModelEvalRunDetail {
            run: done,
            ..Default::default()
        });
        assert!(
            !st.needs_active_run_detail_refresh(42),
            "up-to-date Done detail should not trigger redundant refetch"
        );
        assert!(
            st.needs_active_run_detail_refresh(99),
            "mismatched run id must refresh"
        );
    }
}
