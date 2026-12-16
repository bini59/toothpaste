use crate::theme::TpPalette;
use chrono::Utc;
use gpui_kit::component::{StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, IntoElement, ParentElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px, relative, rems,
};
use tp_core::{AgentUsage, UsageMeterTone, UsageMeterView, UsageRowView, build_usage_card_rows};

#[derive(Debug, Clone, Default)]
pub struct UsageCardState {
    pub loaded_profile_id: Option<String>,
    pub usage: Option<AgentUsage>,
    pub loading: bool,
    pub last_fetched_at: Option<std::time::Instant>,
}

impl UsageCardState {
    pub fn reset_for_profile_switch(&mut self) {
        self.loaded_profile_id = None;
        self.usage = None;
        self.loading = false;
        self.last_fetched_at = None;
    }

    pub fn should_refresh(&self, active_profile_id: Option<&str>) -> bool {
        if self.loading || active_profile_id.is_none() {
            return false;
        }
        if self.loaded_profile_id.as_deref() != active_profile_id {
            return true;
        }
        self.last_fetched_at
            .is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(60))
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
