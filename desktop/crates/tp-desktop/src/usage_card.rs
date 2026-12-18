use crate::theme::TpPalette;
use chrono::Utc;
use gpui_kit::component::{StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, IntoElement, ParentElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px, relative, rems,
};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use tp_core::{
    AgentUsage, RequestSeq, RequestToken, UsageMeterTone, UsageMeterView, UsageRowView,
    build_usage_card_rows,
};

pub const USAGE_CACHE_TTL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
pub struct CachedUsage {
    pub usage: Option<AgentUsage>,
    pub fetched_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UsageCardDisplay<'a> {
    Ready(&'a AgentUsage),
    Loading,
    Empty,
}

#[derive(Debug, Clone, Default)]
pub struct UsageCardState {
    pub cache: HashMap<String, CachedUsage>,
    pub loading_profiles: HashSet<String>,
    in_flight_req: HashMap<String, RequestToken>,
    req_seq: RequestSeq,
}

impl UsageCardState {
    pub fn should_refresh(&self, active_profile_id: Option<&str>) -> bool {
        self.should_refresh_at(active_profile_id, Instant::now())
    }

    pub fn should_refresh_at(&self, active_profile_id: Option<&str>, now: Instant) -> bool {
        let Some(profile_id) = active_profile_id else {
            return false;
        };
        if self.loading_profiles.contains(profile_id) {
            return false;
        }
        match self.cache.get(profile_id) {
            Some(entry) => now.saturating_duration_since(entry.fetched_at) >= USAGE_CACHE_TTL,
            None => true,
        }
    }

    pub fn begin_load(&mut self, profile_id: &str) -> Option<RequestToken> {
        if !self.loading_profiles.insert(profile_id.to_string()) {
            return None;
        }
        let token = self.req_seq.begin();
        self.in_flight_req.insert(profile_id.to_string(), token);
        Some(token)
    }

    pub fn finish_load(
        &mut self,
        profile_id: String,
        req_token: RequestToken,
        result: Result<AgentUsage, String>,
    ) -> bool {
        self.finish_load_at(profile_id, req_token, result, Instant::now())
    }

    pub fn finish_load_at(
        &mut self,
        profile_id: String,
        req_token: RequestToken,
        result: Result<AgentUsage, String>,
        now: Instant,
    ) -> bool {
        if self.in_flight_req.get(&profile_id).copied() != Some(req_token) {
            return false;
        }
        self.in_flight_req.remove(&profile_id);
        self.loading_profiles.remove(&profile_id);
        match result {
            Ok(usage) => {
                self.cache.insert(
                    profile_id,
                    CachedUsage {
                        usage: Some(usage),
                        fetched_at: now,
                    },
                );
            }
            Err(_) => {
                self.cache
                    .entry(profile_id)
                    .and_modify(|entry| entry.fetched_at = now)
                    .or_insert(CachedUsage {
                        usage: None,
                        fetched_at: now,
                    });
            }
        }
        true
    }

    pub fn remove_profile(&mut self, profile_id: &str) {
        self.cache.remove(profile_id);
        self.loading_profiles.remove(profile_id);
        self.in_flight_req.remove(profile_id);
    }

    pub fn usage_for(&self, profile_id: Option<&str>) -> Option<&AgentUsage> {
        let profile_id = profile_id?;
        self.cache
            .get(profile_id)
            .and_then(|entry| entry.usage.as_ref())
    }

    pub fn is_loading(&self, profile_id: Option<&str>) -> bool {
        profile_id.is_some_and(|id| self.loading_profiles.contains(id))
    }

    pub fn display_state(&self, active_profile_id: Option<&str>) -> UsageCardDisplay<'_> {
        if let Some(usage) = self.usage_for(active_profile_id) {
            UsageCardDisplay::Ready(usage)
        } else if self.is_loading(active_profile_id) {
            UsageCardDisplay::Loading
        } else {
            UsageCardDisplay::Empty
        }
    }
}

pub fn render_usage_card_section(
    state: &UsageCardState,
    active_profile_id: Option<&str>,
    palette: &TpPalette,
) -> Option<AnyElement> {
    match state.display_state(active_profile_id) {
        UsageCardDisplay::Ready(usage) => render_usage_card(usage, palette),
        UsageCardDisplay::Loading => Some(render_usage_card_loading(palette)),
        UsageCardDisplay::Empty => None,
    }
}

pub fn render_usage_card(usage: &AgentUsage, palette: &TpPalette) -> Option<AnyElement> {
    let rows = build_usage_card_rows(usage, Utc::now());
    if rows.is_empty() {
        return None;
    }

    let mut container = v_flex()
        .w_full()
        .flex_shrink_0()
        .gap_2()
        .border_t_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .px_3p5()
        .py_2p5();

    for row in rows {
        container = container.child(render_usage_row(&row, palette));
    }

    Some(container.into_any_element())
}

fn render_usage_card_loading(palette: &TpPalette) -> AnyElement {
    let mut container = v_flex()
        .w_full()
        .flex_shrink_0()
        .gap_2()
        .border_t_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .px_3p5()
        .py_2p5();

    for _ in 0..2 {
        container = container.child(render_loading_row(palette));
    }

    container.into_any_element()
}

fn render_loading_row(palette: &TpPalette) -> AnyElement {
    let mut meters_row = h_flex().flex_1().min_w_0().gap_2();
    for _ in 0..2 {
        meters_row = meters_row.child(render_loading_meter(palette));
    }

    h_flex()
        .w_full()
        .items_start()
        .gap_2()
        .child(
            v_flex().w(rems(3.75)).flex_shrink_0().pt(px(2.0)).child(
                div()
                    .w(rems(2.75))
                    .h(px(10.0))
                    .rounded_sm()
                    .bg(palette.grey.s200),
            ),
        )
        .child(meters_row)
        .into_any_element()
}

fn render_loading_meter(palette: &TpPalette) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .gap_1()
                .child(
                    div()
                        .w(rems(2.0))
                        .h(px(8.0))
                        .rounded_sm()
                        .bg(palette.grey.s200),
                )
                .child(
                    div()
                        .w(rems(1.25))
                        .h(px(8.0))
                        .rounded_sm()
                        .bg(palette.grey.s200),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(4.0))
                .rounded_full()
                .bg(palette.grey.s200),
        )
        .child(
            div()
                .w(rems(2.5))
                .h(px(8.0))
                .rounded_sm()
                .bg(palette.grey.s100),
        )
        .into_any_element()
}

fn render_usage_row(row: &UsageRowView, palette: &TpPalette) -> AnyElement {
    let mut meters_row = h_flex().flex_1().min_w_0().gap_2();
    for meter in &row.meters {
        meters_row = meters_row.child(render_meter(meter, palette));
    }

    h_flex()
        .w_full()
        .items_start()
        .gap_2()
        .child(
            v_flex()
                .w(rems(3.75))
                .flex_shrink_0()
                .child(
                    div()
                        .text_size(rems(0.68))
                        .font_semibold()
                        .text_color(palette.text_main)
                        .truncate()
                        .child(row.name),
                )
                .when(!row.note.is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(rems(0.62))
                            .text_color(palette.text_muted)
                            .truncate()
                            .child(row.note.clone()),
                    )
                }),
        )
        .child(meters_row)
        .into_any_element()
}

fn render_meter(meter: &UsageMeterView, palette: &TpPalette) -> AnyElement {
    let value_color = match meter.tone {
        UsageMeterTone::Danger => palette.danger.s700,
        UsageMeterTone::Warning => palette.warning.s700,
        UsageMeterTone::Normal => palette.text_main,
    };
    let fill_color = match meter.tone {
        UsageMeterTone::Danger => palette.danger.s500,
        UsageMeterTone::Warning => palette.warning.s500,
        UsageMeterTone::Normal => palette.info.s500,
    };
    let pct_text = match meter.used_percent {
        Some(v) => format!("{}%", v.round() as i64),
        None => "-".to_string(),
    };
    let fraction = meter
        .used_percent
        .map(|v| (v as f32 / 100.0).clamp(0.0, 1.0));

    v_flex()
        .flex_1()
        .min_w_0()
        .gap_0p5()
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .gap_1()
                .child(
                    div()
                        .text_size(rems(0.65))
                        .text_color(palette.text_muted)
                        .truncate()
                        .child(meter.label.clone()),
                )
                .child(
                    div()
                        .text_size(rems(0.65))
                        .font_medium()
                        .text_color(value_color)
                        .flex_shrink_0()
                        .child(pct_text),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(4.0))
                .rounded_full()
                .bg(palette.grey.s200)
                .overflow_hidden()
                .when_some(fraction, |bar, frac| {
                    bar.child(
                        div()
                            .h_full()
                            .w(relative(frac))
                            .rounded_full()
                            .bg(fill_color),
                    )
                }),
        )
        .when_some(meter.reset_label.as_ref(), |col, reset| {
            col.child(
                div()
                    .text_size(rems(0.62))
                    .text_color(palette.text_muted)
                    .truncate()
                    .child(format!("{reset} 리셋")),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tp_core::{ClaudeUsage, UsageWindow};

    fn sample_usage(utilization: f64) -> AgentUsage {
        AgentUsage {
            claude: Some(Some(ClaudeUsage {
                five_hour: Some(UsageWindow {
                    utilization,
                    resets_at: None,
                }),
                seven_day: None,
                fetched_at: None,
                checked_at: None,
                error: None,
            })),
            codex: None,
            agy: None,
        }
    }

    #[test]
    fn caches_usage_per_profile_and_skips_refresh_within_ttl() {
        let mut state = UsageCardState::default();
        let t0 = Instant::now();
        let usage_a = sample_usage(25.0);
        let usage_b = sample_usage(80.0);

        assert!(state.should_refresh_at(Some("a"), t0));
        let seq_a = state.begin_load("a").expect("start load a");
        assert!(state.begin_load("a").is_none()); // duplicate load prevented
        assert!(!state.should_refresh_at(Some("a"), t0));
        assert_eq!(state.display_state(Some("a")), UsageCardDisplay::Loading);

        assert!(state.finish_load_at("a".to_string(), seq_a, Ok(usage_a.clone()), t0));
        assert_eq!(
            state.display_state(Some("a")),
            UsageCardDisplay::Ready(&usage_a)
        );
        assert!(!state.should_refresh_at(Some("a"), t0 + Duration::from_secs(59)));
        assert!(state.should_refresh_at(Some("a"), t0 + USAGE_CACHE_TTL));

        // Switch to profile B, load B, then switch back to A within TTL
        assert!(state.should_refresh_at(Some("b"), t0 + Duration::from_secs(10)));
        let seq_b = state.begin_load("b").expect("start load b");
        assert_eq!(state.display_state(Some("b")), UsageCardDisplay::Loading);
        assert!(state.finish_load_at(
            "b".to_string(),
            seq_b,
            Ok(usage_b.clone()),
            t0 + Duration::from_secs(11),
        ));
        assert_eq!(
            state.display_state(Some("b")),
            UsageCardDisplay::Ready(&usage_b)
        );

        // Returning to A within 60s immediately displays cached A without refetch
        assert_eq!(
            state.display_state(Some("a")),
            UsageCardDisplay::Ready(&usage_a)
        );
        assert!(!state.should_refresh_at(Some("a"), t0 + Duration::from_secs(30)));
    }

    #[test]
    fn stale_while_revalidate_keeps_cached_usage_during_background_refresh() {
        let mut state = UsageCardState::default();
        let t0 = Instant::now();
        let old_usage = sample_usage(30.0);
        let new_usage = sample_usage(55.0);

        let seq0 = state.begin_load("a").expect("start load 0");
        assert!(state.finish_load_at("a".to_string(), seq0, Ok(old_usage.clone()), t0));

        // TTL expired -> refresh starts while keeping cached value visible
        let t_stale = t0 + USAGE_CACHE_TTL + Duration::from_secs(1);
        assert!(state.should_refresh_at(Some("a"), t_stale));
        let seq1 = state.begin_load("a").expect("start stale refresh");
        assert!(state.is_loading(Some("a")));
        assert_eq!(
            state.display_state(Some("a")),
            UsageCardDisplay::Ready(&old_usage)
        );

        // Failed background refresh preserves previous cached usage and resets TTL timer
        assert!(state.finish_load_at(
            "a".to_string(),
            seq1,
            Err("timeout".to_string()),
            t_stale,
        ));
        assert!(!state.is_loading(Some("a")));
        assert_eq!(
            state.display_state(Some("a")),
            UsageCardDisplay::Ready(&old_usage)
        );
        assert!(!state.should_refresh_at(Some("a"), t_stale + Duration::from_secs(10)));

        // Next TTL expiration succeeds and updates cached usage
        let t_next = t_stale + USAGE_CACHE_TTL;
        assert!(state.should_refresh_at(Some("a"), t_next));
        let seq2 = state.begin_load("a").expect("start next refresh");
        assert!(state.finish_load_at("a".to_string(), seq2, Ok(new_usage.clone()), t_next));
        assert_eq!(
            state.display_state(Some("a")),
            UsageCardDisplay::Ready(&new_usage)
        );
    }

    #[test]
    fn stores_in_flight_response_after_profile_switch_and_cleans_up_only_on_remove() {
        let mut state = UsageCardState::default();
        let t0 = Instant::now();
        let usage_a = sample_usage(40.0);
        let usage_b = sample_usage(60.0);

        // Start loading A, then switch to B and start loading B concurrently
        let seq_a = state.begin_load("a").expect("start load a");
        let seq_b = state.begin_load("b").expect("start load b");
        assert_eq!(state.display_state(Some("b")), UsageCardDisplay::Loading);

        // A's response arrives while B is active -> still cached for A
        assert!(state.finish_load_at("a".to_string(), seq_a, Ok(usage_a.clone()), t0));
        assert!(!state.is_loading(Some("a")));
        assert!(state.is_loading(Some("b")));
        assert_eq!(
            state.display_state(Some("a")),
            UsageCardDisplay::Ready(&usage_a)
        );
        assert_eq!(state.display_state(Some("b")), UsageCardDisplay::Loading);

        // B finishes loading
        assert!(state.finish_load_at("b".to_string(), seq_b, Ok(usage_b.clone()), t0));
        assert_eq!(
            state.display_state(Some("b")),
            UsageCardDisplay::Ready(&usage_b)
        );

        // Deleting A removes only A's cache entry
        state.remove_profile("a");
        assert_eq!(state.display_state(Some("a")), UsageCardDisplay::Empty);
        assert!(state.should_refresh_at(Some("a"), t0));
        assert_eq!(
            state.display_state(Some("b")),
            UsageCardDisplay::Ready(&usage_b)
        );
    }

    #[test]
    fn ignores_stale_in_flight_response_after_invalidation_and_reload() {
        let mut state = UsageCardState::default();
        let t0 = Instant::now();
        let old_server_usage = sample_usage(95.0);
        let new_server_usage = sample_usage(10.0);

        let seq_old = state.begin_load("a").expect("start old load");
        // Profile URL/token changed -> invalidate and restart load
        state.remove_profile("a");
        let seq_new = state.begin_load("a").expect("start new load");
        assert_ne!(seq_old, seq_new);

        // Old response arrives before new response -> ignored, still loading
        assert!(!state.finish_load_at("a".to_string(), seq_old, Ok(old_server_usage.clone()), t0));
        assert!(state.is_loading(Some("a")));
        assert_eq!(state.display_state(Some("a")), UsageCardDisplay::Loading);

        // New response arrives -> stored
        assert!(state.finish_load_at("a".to_string(), seq_new, Ok(new_server_usage.clone()), t0));
        assert_eq!(
            state.display_state(Some("a")),
            UsageCardDisplay::Ready(&new_server_usage)
        );

        // Late old response after new response -> also ignored
        assert!(!state.finish_load_at("a".to_string(), seq_old, Ok(old_server_usage), t0));
        assert_eq!(
            state.display_state(Some("a")),
            UsageCardDisplay::Ready(&new_server_usage)
        );
    }

    #[test]
    fn initial_load_error_clears_loading_placeholder_and_respects_ttl() {
        let mut state = UsageCardState::default();
        let t0 = Instant::now();

        let seq = state.begin_load("a").expect("start load");
        assert_eq!(state.display_state(Some("a")), UsageCardDisplay::Loading);

        assert!(state.finish_load_at("a".to_string(), seq, Err("network".to_string()), t0));
        assert!(!state.is_loading(Some("a")));
        assert_eq!(state.display_state(Some("a")), UsageCardDisplay::Empty);
        assert!(!state.should_refresh_at(Some("a"), t0 + Duration::from_secs(30)));
        assert!(state.should_refresh_at(Some("a"), t0 + USAGE_CACHE_TTL));
        assert!(!state.should_refresh_at(None, t0 + USAGE_CACHE_TTL));
        assert_eq!(state.display_state(None), UsageCardDisplay::Empty);
    }
}
