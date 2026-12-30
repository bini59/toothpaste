use crate::board_view::tone_to_pill;
use crate::shell::{DesktopShell, DirectNavRoute};
use crate::theme::{ColorScale, TpPalette, TpPaletteFingerprint, TpTheme};
use crate::ui::{
    HorizontalScrollRow, PillTone, format_relative_time, pill_badge, text_badge_size,
    text_secondary_size,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Bounds, Context, Corners, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, RenderImage, Rgba, SharedString, StatefulInteractiveElement as _,
    Styled as _, canvas, div, prelude::FluentBuilder as _, px, rems,
};
use std::cell::RefCell;
use std::sync::Arc;
use tp_core::{
    FACTORY_ANIM_FRAMES, FACTORY_BOARD_SPAN, FactoryCrewKey, FactoryCrewStatus, FactoryHitArea,
    FactoryLabel, FactoryLayout, FactoryProjection, FactoryScene, FactoryTarget, OfficeCrewStatus,
    OfficeRepoLine, OfficeScene, OfficeTicketItem, PixelColorToken, PixelFamily, ServerProfile,
    build_factory_scene, build_office_scene, compute_factory_layout, compute_factory_projection,
    rasterize_factory_frame, stage_meta,
};

const FACTORY_PIXEL_SCALE: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
struct OfficeCanvasCacheKey {
    palette: TpPaletteFingerprint,
    repo_filter: String,
    scene: FactoryScene,
}

impl OfficeCanvasCacheKey {
    fn new(palette: &TpPalette, repo_filter: &str, scene: &FactoryScene) -> Self {
        Self {
            palette: palette.fingerprint(),
            repo_filter: repo_filter.to_string(),
            scene: scene.clone(),
        }
    }
}

#[derive(Clone)]
struct OfficeCanvasCache {
    key: OfficeCanvasCacheKey,
    image: Arc<RenderImage>,
    art_width: u32,
    art_height: u32,
    scale: u32,
    projection: FactoryProjection,
    labels: Vec<FactoryLabel>,
    hits: Vec<FactoryHitArea>,
}

#[derive(Default)]
pub struct OfficeViewState {
    pub selected_ticket_gid: Option<String>,
    pub selected_hit: Option<FactoryHitArea>,
    pub hovered_hit_id: Option<String>,
    pub repo_filter: String,
    pub show_list_view: bool,
    pub anim_frame: usize,
    pub anim_abort: Option<tokio::task::AbortHandle>,
    canvas_cache: RefCell<Option<OfficeCanvasCache>>,
}

impl OfficeViewState {
    pub fn advance_anim_frame(&mut self) {
        self.anim_frame = (self.anim_frame + 1) % FACTORY_ANIM_FRAMES;
    }

    pub fn abort_anim(&mut self) {
        if let Some(handle) = self.anim_abort.take() {
            handle.abort();
        }
    }

    pub fn leave_view(&mut self) {
        self.abort_anim();
        self.hovered_hit_id = None;
    }

    pub fn reset_for_profile_switch(&mut self, cx: &mut Context<DesktopShell>) {
        self.abort_anim();
        self.selected_ticket_gid = None;
        self.selected_hit = None;
        self.hovered_hit_id = None;
        self.repo_filter.clear();
        self.anim_frame = 0;
        if let Some(old) = self.canvas_cache.borrow_mut().take() {
            cx.drop_image(old.image, None);
        }
    }

    fn get_or_build_canvas_cache_with_drop(
        &self,
        scene: &FactoryScene,
        palette: &TpPalette,
        mut drop_old: impl FnMut(Arc<RenderImage>),
    ) -> OfficeCanvasCache {
        let key = OfficeCanvasCacheKey::new(palette, &self.repo_filter, scene);
        if let Some(existing) = self.canvas_cache.borrow().as_ref()
            && existing.key == key
        {
            return existing.clone();
        }

        let built = build_office_canvas_cache(key, scene, palette);
        if let Some(old) = self.canvas_cache.borrow_mut().replace(built.clone()) {
            drop_old(old.image);
        }
        built
    }

    fn get_or_build_canvas_cache(
        &self,
        scene: &FactoryScene,
        palette: &TpPalette,
        cx: &mut Context<DesktopShell>,
    ) -> OfficeCanvasCache {
        self.get_or_build_canvas_cache_with_drop(scene, palette, |old_image| {
            cx.drop_image(old_image, None);
        })
    }
}

fn build_office_canvas_cache(
    key: OfficeCanvasCacheKey,
    scene: &FactoryScene,
    palette: &TpPalette,
) -> OfficeCanvasCache {
    let layout: FactoryLayout = compute_factory_layout(scene);
    let proj = compute_factory_projection(&layout);
    let scale = FACTORY_PIXEL_SCALE;

    let mut frames = Vec::with_capacity(FACTORY_ANIM_FRAMES);
    let mut labels = Vec::new();
    let mut hits = Vec::new();

    for frame_idx in 0..FACTORY_ANIM_FRAMES {
        let raster = rasterize_factory_frame(scene, &layout, &proj, frame_idx);
        let (bw, bh, bgra) =
            raster.to_bgra_scaled(scale, |tok| hsla_to_bgra(resolve_pixel_color(tok, palette)));
        if frame_idx == 0 {
            labels = raster.labels;
            hits = raster.hits;
        }
        let img = image::RgbaImage::from_raw(bw, bh, bgra)
            .unwrap_or_else(|| image::RgbaImage::new(bw.max(1), bh.max(1)));
        frames.push(image::Frame::new(img));
    }

    OfficeCanvasCache {
        key,
        image: Arc::new(RenderImage::new(frames)),
        art_width: proj.width,
        art_height: proj.height,
        scale,
        projection: proj,
        labels,
        hits,
    }
}

fn pick_scale_shade(scale: &ColorScale, shade: u16, is_dark: bool) -> Hsla {
    let eff = if is_dark {
        match shade {
            50 => 900,
            100 => 800,
            200 => 700,
            300 => 600,
            400 => 500,
            500 => 400,
            600 => 300,
            700 => 200,
            800 => 100,
            _ => 50,
        }
    } else {
        shade
    };
    match eff {
        50 => scale.s50,
        100 => scale.s100,
        200 => scale.s200,
        300 => scale.s300,
        400 => scale.s400,
        500 => scale.s500,
        600 => scale.s600,
        700 => scale.s700,
        800 => scale.s800,
        _ => scale.s900,
    }
}

pub fn resolve_pixel_color(token: PixelColorToken, palette: &TpPalette) -> Hsla {
    let scale = match token.family {
        PixelFamily::Grey => &palette.grey,
        PixelFamily::Primary => &palette.primary_scale,
        PixelFamily::Secondary => &palette.secondary_scale,
        PixelFamily::Success => &palette.success,
        PixelFamily::Warning => &palette.warning,
        PixelFamily::Danger => &palette.danger,
        PixelFamily::Info => &palette.info,
    };
    pick_scale_shade(scale, token.shade, palette.is_dark)
}

fn hsla_to_bgra(color: Hsla) -> [u8; 4] {
    let rgba: Rgba = color.into();
    let r = (rgba.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (rgba.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (rgba.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    let a = (rgba.a.clamp(0.0, 1.0) * 255.0).round() as u8;
    [b, g, r, a]
}

fn with_alpha(mut color: Hsla, alpha: f32) -> Hsla {
    color.a = alpha.clamp(0.0, 1.0);
    color
}

pub fn render_office_view(
    shell: &DesktopShell,
    _profile: Option<&ServerProfile>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;

    let Some(ds) = shell.dashboard_state.as_ref() else {
        return v_flex()
            .flex_1()
            .p_5()
            .child(
                div()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("작업실 상태를 불러오는 중…"),
            )
            .into_any_element();
    };

    let office_scene: OfficeScene =
        build_office_scene(ds, shell.monitoring_state.tick_automations.as_ref());
    let st = &shell.office_state;

    let repo_filter_opt = (!st.repo_filter.is_empty()).then_some(st.repo_filter.as_str());
    let factory_scene = build_factory_scene(
        ds,
        shell.monitoring_state.tick_automations.as_ref(),
        repo_filter_opt,
    );
    let canvas_cache = st.get_or_build_canvas_cache(&factory_scene, &palette, cx);

    let total_review: usize = office_scene.repo_lines.iter().map(|r| r.review.len()).sum();
    let total_milestone: usize = office_scene
        .repo_lines
        .iter()
        .map(|r| r.milestone.len())
        .sum();
    let total_deploy: usize = office_scene.repo_lines.iter().map(|r| r.deploy.len()).sum();

    let header = h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            v_flex()
                .gap_0p5()
                .child(
                    div()
                        .text_xl()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child("작업실"),
                )
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child("입고장의 대기 티켓이 작업대(에이전트)를 거쳐 레포별 리뷰·마일스톤·배포 파이프라인으로 흘러가는 실시간 팩토리 현황이에요."),
                ),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(
                    Button::new("office-toggle-list")
                        .label(if st.show_list_view {
                            "목록 접기"
                        } else {
                            "파이프라인 목록 보기"
                        })
                        .small()
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.office_state.show_list_view = !this.office_state.show_list_view;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("office-refresh")
                        .icon(IconName::RefreshCw)
                        .label("새로고침")
                        .ghost()
                        .disabled(shell.monitoring_state.tick_automations_loading)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fetch_office_automations(cx);
                        })),
                )
                .child(
                    Button::new("office-open-release")
                        .label("배포 페이지")
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.set_route(DirectNavRoute::Release, cx);
                        })),
                ),
        );

    // Stage summary strip
    let summary_strip = h_flex()
        .w_full()
        .flex_wrap()
        .gap_2p5()
        .child(stage_summary_card(
            "대기 (입고장)",
            office_scene.pending.len().to_string(),
            PillTone::Neutral,
            &palette,
        ))
        .child(stage_summary_card(
            "작업 중 (에이전트)",
            if office_scene.max_runs > 0 {
                format!(
                    "{} / {}",
                    office_scene.active_benches.len(),
                    office_scene.max_runs
                )
            } else {
                office_scene.active_benches.len().to_string()
            },
            PillTone::Primary,
            &palette,
        ))
        .child(stage_summary_card(
            "리뷰·검수",
            total_review.to_string(),
            PillTone::Info,
            &palette,
        ))
        .child(stage_summary_card(
            "마일스톤",
            total_milestone.to_string(),
            PillTone::Warning,
            &palette,
        ))
        .child(stage_summary_card(
            if office_scene.release_hold {
                "배포 (보류 중)"
            } else {
                "배포"
            },
            total_deploy.to_string(),
            if office_scene.release_hold {
                PillTone::Warning
            } else {
                PillTone::Success
            },
            &palette,
        ));

    // Attention banner
    let attention_banner = if office_scene.attention.is_empty() {
        None
    } else {
        let mut bar = h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap_2()
            .rounded_xl()
            .border_1()
            .border_color(palette.danger.s300)
            .bg(palette.danger.s50)
            .px_3p5()
            .py_2p5()
            .child(
                div()
                    .text_sm()
                    .font_bold()
                    .text_color(palette.danger.s700)
                    .child(format!("확인 필요 {}", office_scene.attention.len())),
            );
        for (idx, flag) in office_scene.attention.iter().enumerate() {
            let gid = flag.gid.clone();
            bar = bar.child(
                Button::new(("office-flag", idx))
                    .label(format!("{} · {}", flag.key, flag.reason))
                    .small()
                    .outline()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.office_state.selected_ticket_gid = Some(gid.clone());
                        this.office_state.selected_hit = None;
                        cx.notify();
                    })),
            );
        }
        Some(bar)
    };

    // Repo filter chips
    let mut repo_filter_bar = h_flex().w_full().flex_wrap().items_center().gap_2().child(
        Button::new("office-repo-all")
            .label("전체 레포")
            .small()
            .map(|b| {
                if st.repo_filter.is_empty() {
                    b.primary()
                } else {
                    b.outline()
                }
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.office_state.repo_filter.clear();
                this.office_state.hovered_hit_id = None;
                this.office_state.selected_hit = None;
                this.office_state.selected_ticket_gid = None;
                cx.notify();
            })),
    );
    for rl in &office_scene.repo_lines {
        let active = st.repo_filter == rl.name;
        let rname = rl.name.clone();
        repo_filter_bar = repo_filter_bar.child(
            Button::new(SharedString::from(format!("office-repo-{}", rl.name)))
                .label(format!("{} ({})", rl.name, rl.total_active()))
                .small()
                .map(|b| if active { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.office_state.repo_filter = rname.clone();
                    this.office_state.hovered_hit_id = None;
                    this.office_state.selected_hit = None;
                    this.office_state.selected_ticket_gid = None;
                    cx.notify();
                })),
        );
    }

    let resolved_selected_hit = st
        .selected_hit
        .as_ref()
        .and_then(|sel| resolve_live_hit(sel, &canvas_cache.hits));

    // Pixel-art factory canvas card
    let factory_canvas_card = render_factory_canvas_card(
        &factory_scene,
        &canvas_cache,
        st,
        resolved_selected_hit.map(|h| h.id.as_str()),
        &palette,
        cx,
    );

    // Selected hit / ticket detail panel
    let selected_item = st
        .selected_ticket_gid
        .as_deref()
        .and_then(|gid| find_office_ticket(&office_scene, gid));

    let selected_hit_panel = resolved_selected_hit.and_then(|hit| {
        // If this hit points to a single ticket that is already shown in selected_item, skip duplicate card.
        if let FactoryTarget::Tickets { gids, .. } = &hit.target
            && gids.len() == 1
            && selected_item.is_some_and(|it| it.gid == gids[0])
        {
            return None;
        }
        Some(render_selected_hit_panel(hit, &office_scene, &palette, cx))
    });

    let mut content = v_flex()
        .id("office-view-scroll")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scrollbar()
        .p_5()
        .gap_4()
        .child(header)
        .child(summary_strip)
        .when_some(attention_banner, |col, b| col.child(b))
        .child(repo_filter_bar)
        .child(factory_canvas_card)
        .when_some(selected_item, |col, item| {
            col.child(render_selected_ticket_detail(item, &palette, cx))
        })
        .when_some(selected_hit_panel, |col, panel| col.child(panel));

    // Optional detailed pipeline card list
    if st.show_list_view {
        let mut crew_bar = h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap_2()
            .rounded_xl()
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .px_3p5()
            .py_2p5()
            .child(
                div()
                    .text_size(text_badge_size())
                    .font_semibold()
                    .text_color(palette.text_muted)
                    .child("자동화 로봇:"),
            );
        for c in &office_scene.crew {
            crew_bar = crew_bar.child(render_crew_badge(c, &palette));
        }

        let benches_section = render_active_benches_section(
            &office_scene,
            st.selected_ticket_gid.as_deref(),
            &palette,
            cx,
        );

        let mut lines_col = v_flex().w_full().gap_3();
        for line in &office_scene.repo_lines {
            if !st.repo_filter.is_empty() && line.name != st.repo_filter {
                continue;
            }
            lines_col = lines_col.child(render_repo_pipeline_card(
                line,
                st.selected_ticket_gid.as_deref(),
                &palette,
                cx,
            ));
        }

        let pending_section = render_ticket_strip_section(
            "입고장 (대기)",
            &office_scene.pending,
            st.selected_ticket_gid.as_deref(),
            &palette,
            cx,
        );

        content = content
            .child(crew_bar)
            .child(benches_section)
            .child(lines_col)
            .child(pending_section);

        if !office_scene.stray.is_empty() {
            content = content.child(render_ticket_strip_section(
                "미등록 레포",
                &office_scene.stray,
                st.selected_ticket_gid.as_deref(),
                &palette,
                cx,
            ));
        }
    }

    content.into_any_element()
}

fn resolve_live_hit<'a>(
    selected: &FactoryHitArea,
    live_hits: &'a [FactoryHitArea],
) -> Option<&'a FactoryHitArea> {
    if let Some(exact) = live_hits.iter().find(|h| h.id == selected.id) {
        return Some(exact);
    }
    match &selected.target {
        FactoryTarget::Robot { key, .. } => live_hits.iter().find(|h| {
            matches!(&h.target, FactoryTarget::Robot { key: k, .. } if k == key)
        }),
        FactoryTarget::Gate { repo, .. } => live_hits.iter().find(|h| {
            matches!(&h.target, FactoryTarget::Gate { repo: r, .. } if r == repo)
        }),
        FactoryTarget::Truck { repo, .. } => live_hits.iter().find(|h| {
            matches!(&h.target, FactoryTarget::Truck { repo: r, .. } if r == repo)
        }),
        FactoryTarget::Tickets { gids, .. } => live_hits.iter().find(|h| {
            matches!(&h.target, FactoryTarget::Tickets { gids: live_gids, .. }
                if !gids.is_empty() && gids.iter().any(|g| live_gids.contains(g)))
        }),
    }
}

fn render_factory_canvas_card(
    factory_scene: &FactoryScene,
    cache: &OfficeCanvasCache,
    st: &OfficeViewState,
    selected_id: Option<&str>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let scale = cache.scale as f32;
    let display_w = (cache.art_width as f32) * scale;
    let display_h = (cache.art_height as f32) * scale;
    let frame_idx = st.anim_frame % FACTORY_ANIM_FRAMES;
    let render_image = cache.image.clone();

    let pixel_canvas = canvas(
        |bounds, _, _| bounds,
        move |bounds: Bounds<Pixels>, _, window, _| {
            let _ = window.paint_image(
                bounds,
                bounds,
                Corners::default(),
                render_image.clone(),
                frame_idx,
                false,
            );
        },
    )
    .absolute()
    .inset_0()
    .size_full();

    let hovered_id = st.hovered_hit_id.as_deref();

    let label_bg = with_alpha(resolve_pixel_color(PixelColorToken::grey(900), palette), 0.84);

    // Back-wall release schedule board overlay text
    let board_pt = cache
        .projection
        .project(FACTORY_BOARD_SPAN.0 + 0.35, 0.0, 50.0);
    let board_overlay = v_flex()
        .absolute()
        .left(px(board_pt.x * scale))
        .top(px(board_pt.y * scale))
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .bg(label_bg)
        .child(
            div()
                .text_size(px(10.0))
                .font_bold()
                .text_color(resolve_pixel_color(
                    if factory_scene.release.hold {
                        PixelColorToken::danger(300)
                    } else {
                        PixelColorToken::success(300)
                    },
                    palette,
                ))
                .child(format!(
                    "출하 · {} {}",
                    factory_scene.release.days, factory_scene.release.at
                )),
        )
        .child(
            div()
                .text_size(px(9.5))
                .font_semibold()
                .text_color(resolve_pixel_color(PixelColorToken::warning(300), palette))
                .child(if factory_scene.release.hold {
                    "보류 중".to_string()
                } else if factory_scene.release.next.is_empty() {
                    "예정 없음".to_string()
                } else {
                    format!("다음 {}", factory_scene.release.next)
                }),
        );

    let mut stage = div()
        .relative()
        .flex_none()
        .w(px(display_w))
        .h(px(display_h))
        .rounded_lg()
        .overflow_hidden()
        .bg(resolve_pixel_color(PixelColorToken::grey(900), palette))
        .child(pixel_canvas)
        .child(board_overlay);

    // Render always-visible labels + hovered/selected label
    for label in &cache.labels {
        let visible = match label.hit_id.as_deref() {
            None => true,
            Some(id) => hovered_id == Some(id) || selected_id == Some(id),
        };
        if !visible || label.text.is_empty() {
            continue;
        }
        let lx = (label.x * scale).clamp(4.0, (display_w - 40.0).max(4.0));
        let ly = (label.y * scale).clamp(4.0, (display_h - 18.0).max(4.0));
        let x_pos = if label.align_start {
            lx
        } else {
            (lx - (label.text.chars().count() as f32) * 3.2).max(4.0)
        };
        stage = stage.child(
            div()
                .absolute()
                .left(px(x_pos))
                .top(px(ly))
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .bg(label_bg)
                .text_size(px(10.5))
                .font_bold()
                .text_color(resolve_pixel_color(label.color, palette))
                .child(label.text.clone()),
        );
    }

    // Interactive hit boxes sorted by descending area so smaller/more-specific foreground objects sit on top
    let mut hit_indices: Vec<usize> = (0..cache.hits.len()).collect();
    hit_indices.sort_by(|&a, &b| {
        cache.hits[b]
            .bounds
            .area()
            .total_cmp(&cache.hits[a].bounds.area())
            .then_with(|| a.cmp(&b))
    });
    for idx in hit_indices {
        let hit = &cache.hits[idx];
        let is_hovered = hovered_id == Some(hit.id.as_str());
        let is_selected = selected_id == Some(hit.id.as_str());
        let hit_id_hover = hit.id.clone();
        let hit_for_click = hit.clone();

        let mut hit_el = div()
            .id(("office-factory-hit", idx))
            .absolute()
            .left(px(hit.bounds.x * scale))
            .top(px(hit.bounds.y * scale))
            .w(px((hit.bounds.w * scale).max(12.0)))
            .h(px((hit.bounds.h * scale).max(12.0)))
            .cursor_pointer()
            .rounded_sm()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.office_state.hovered_hit_id = Some(hit_id_hover.clone());
                } else if this.office_state.hovered_hit_id.as_deref() == Some(hit_id_hover.as_str())
                {
                    this.office_state.hovered_hit_id = None;
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                let already_selected = this
                    .office_state
                    .selected_hit
                    .as_ref()
                    .is_some_and(|prev| prev.id == hit_for_click.id);
                if already_selected {
                    this.office_state.selected_hit = None;
                    this.office_state.selected_ticket_gid = None;
                } else {
                    let first_ticket_gid = match &hit_for_click.target {
                        FactoryTarget::Tickets { gids, .. } if gids.len() == 1 => {
                            gids.first().cloned()
                        }
                        FactoryTarget::Gate { gids, .. } if gids.len() == 1 => {
                            gids.first().cloned()
                        }
                        FactoryTarget::Truck {
                            deploying_gids, ..
                        } if deploying_gids.len() == 1 => deploying_gids.first().cloned(),
                        _ => None,
                    };
                    this.office_state.selected_ticket_gid = first_ticket_gid;
                    this.office_state.selected_hit = Some(hit_for_click.clone());
                }
                cx.notify();
            }));

        if is_selected {
            hit_el = hit_el
                .border_2()
                .border_color(palette.primary)
                .bg(with_alpha(palette.primary, 0.14));
        } else if is_hovered {
            hit_el = hit_el
                .border_2()
                .border_color(palette.warning.s400)
                .bg(with_alpha(palette.warning.s400, 0.12));
        } else if hit.is_blocked {
            hit_el = hit_el
                .border_1()
                .border_color(with_alpha(palette.danger.s400, 0.7));
        }

        stage = stage.child(hit_el);
    }

    let hovered_hit = hovered_id.and_then(|id| cache.hits.iter().find(|h| h.id == id));

    let tooltip_bar = h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_2()
        .rounded_lg()
        .bg(palette.grey.s50)
        .px_3()
        .py_2()
        .child(if let Some(hit) = hovered_hit {
            h_flex()
                .items_center()
                .gap_2()
                .when(hit.is_blocked, |r| {
                    r.child(pill_badge("막힘", PillTone::Danger, palette, None))
                })
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child(hit.detail.clone()),
                )
                .into_any_element()
        } else {
            div()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child("작업대·카톤·검수 게이트·로봇·출하 트럭에 마우스를 올리면 툴팁이 보이고, 클릭하면 상세 요약 및 보드/막힘 화면으로 이동할 수 있어요.")
                .into_any_element()
        })
        .when(hovered_hit.is_some(), |r| {
            r.child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child("클릭하여 상세 보기"),
            )
        });

    v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .gap_3()
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child("픽셀 아트 팩토리"),
                        )
                        .child(pill_badge("LIVE", PillTone::Success, palette, None)),
                )
                .child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(format!(
                            "작업대 {}/{} · 라인 {}개 · 로봇 {}대",
                            factory_scene.benches.len(),
                            factory_scene.max_runs,
                            factory_scene.repos.len(),
                            factory_scene.crew.len()
                        )),
                ),
        )
        .child(HorizontalScrollRow::new("office-factory-canvas-scroll").child(stage))
        .child(tooltip_bar)
        .into_any_element()
}

fn render_selected_hit_panel(
    hit: &FactoryHitArea,
    office_scene: &OfficeScene,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mut header_actions = h_flex().items_center().gap_2();

    let body: AnyElement = match &hit.target {
        FactoryTarget::Tickets { gids, .. } => {
            render_hit_ticket_list(gids, office_scene, palette, cx)
        }
        FactoryTarget::Gate { repo, gates, gids } => {
            let gate_summary = if gates.is_empty() {
                "설정된 검수 게이트가 없어요.".to_string()
            } else {
                format!("검수 항목: {}", gates.join(" · "))
            };
            v_flex()
                .w_full()
                .gap_2()
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child(format!("{repo} · {gate_summary}")),
                )
                .child(render_hit_ticket_list(gids, office_scene, palette, cx))
                .into_any_element()
        }
        FactoryTarget::Robot {
            key,
            name,
            note,
            status,
        } => {
            let tone = match status {
                FactoryCrewStatus::Run => PillTone::Success,
                FactoryCrewStatus::Fail => PillTone::Danger,
                FactoryCrewStatus::Skip => PillTone::Info,
                FactoryCrewStatus::Off => PillTone::Neutral,
            };
            let is_release = *key == FactoryCrewKey::Release;
            header_actions = header_actions.child(
                Button::new("office-hit-robot-nav")
                    .label(if is_release {
                        "배포 페이지 열기"
                    } else {
                        "자동화 화면 열기"
                    })
                    .small()
                    .primary()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if is_release {
                            this.set_route(DirectNavRoute::Release, cx);
                        } else {
                            this.open_automations_list(cx);
                        }
                    })),
            );
            h_flex()
                .items_center()
                .gap_2()
                .child(pill_badge(format!("{name} · {note}"), tone, palette, None))
                .into_any_element()
        }
        FactoryTarget::Truck {
            repo,
            train,
            deploying_gids,
        } => {
            header_actions = header_actions.child(
                Button::new("office-hit-truck-release")
                    .label("배포 페이지 열기")
                    .small()
                    .primary()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_route(DirectNavRoute::Release, cx);
                    })),
            );
            v_flex()
                .w_full()
                .gap_2()
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child(format!(
                            "{repo} · {} · 출하 중 {}건",
                            if *train { "릴리즈 트레인" } else { "퀵 배송" },
                            deploying_gids.len()
                        )),
                )
                .when(!deploying_gids.is_empty(), |col| {
                    col.child(render_hit_ticket_list(
                        deploying_gids,
                        office_scene,
                        palette,
                        cx,
                    ))
                })
                .into_any_element()
        }
    };

    header_actions = header_actions.child(
        Button::new("office-hit-close")
            .icon(IconName::Close)
            .small()
            .ghost()
            .on_click(cx.listener(|this, _, _, cx| {
                this.office_state.selected_hit = None;
                cx.notify();
            })),
    );

    v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.primary)
        .bg(palette.surface)
        .p_4()
        .gap_2p5()
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .child(
                    div()
                        .text_base()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child(hit.name.clone()),
                )
                .child(header_actions),
        )
        .child(body)
        .into_any_element()
}

fn render_hit_ticket_list(
    gids: &[String],
    office_scene: &OfficeScene,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    if gids.is_empty() {
        return div()
            .text_size(text_secondary_size())
            .text_color(palette.text_muted)
            .child("현재 연결된 티켓이 없어요.")
            .into_any_element();
    }
    let mut list = v_flex().w_full().gap_1p5();
    for (idx, gid) in gids.iter().enumerate() {
        let Some(item) = find_office_ticket(office_scene, gid) else {
            continue;
        };
        let (st_label, st_tone) = stage_meta(&item.stage);
        let gid_sel = item.gid.clone();
        let key_board = item.key.clone();
        let gid_board = item.gid.clone();
        let gid_blocked = item.gid.clone();
        let is_blocked_like = matches!(item.stage.as_str(), "blocked" | "conflict");

        list = list.child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .rounded_lg()
                .bg(palette.grey.s50)
                .px_3()
                .py_2()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .font_bold()
                                .text_color(palette.primary)
                                .child(item.key.clone()),
                        )
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_main)
                                .truncate()
                                .child(item.name.clone()),
                        )
                        .child(pill_badge(st_label, tone_to_pill(st_tone), palette, None)),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            Button::new(("office-hit-ticket-detail", idx))
                                .label("상세")
                                .small()
                                .ghost()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.office_state.selected_ticket_gid = Some(gid_sel.clone());
                                    cx.notify();
                                })),
                        )
                        .when(is_blocked_like, |r| {
                            r.child(
                                Button::new(("office-hit-ticket-blocked", idx))
                                    .label("막힘 화면")
                                    .small()
                                    .outline()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_blocked_ticket(None, Some(gid_blocked.clone()), cx);
                                    })),
                            )
                        })
                        .child(
                            Button::new(("office-hit-ticket-board", idx))
                                .label("보드")
                                .small()
                                .outline()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_route(
                                        DirectNavRoute::Board {
                                            ticket_key: Some(key_board.clone()),
                                            ticket_gid: Some(gid_board.clone()),
                                            project_id: None,
                                        },
                                        cx,
                                    );
                                })),
                        ),
                ),
        );
    }
    list.into_any_element()
}

fn find_office_ticket<'a>(scene: &'a OfficeScene, gid: &str) -> Option<&'a OfficeTicketItem> {
    scene
        .active_benches
        .iter()
        .chain(scene.pending.iter())
        .chain(scene.stray.iter())
        .chain(scene.repo_lines.iter().flat_map(|r| {
            r.working
                .iter()
                .chain(r.review.iter())
                .chain(r.milestone.iter())
                .chain(r.deploy.iter())
        }))
        .find(|it| it.gid == gid)
}

fn stage_summary_card(
    label: &str,
    value: String,
    tone: PillTone,
    palette: &TpPalette,
) -> AnyElement {
    v_flex()
        .w(rems(10.5))
        .flex_grow(1.0)
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_3()
        .gap_1()
        .child(pill_badge(label, tone, palette, None))
        .child(
            div()
                .text_2xl()
                .font_bold()
                .text_color(palette.text_main)
                .child(value),
        )
        .into_any_element()
}

fn render_crew_badge(crew: &OfficeCrewStatus, palette: &TpPalette) -> AnyElement {
    let tone = match crew.status {
        "run" => PillTone::Info,
        "fail" => PillTone::Danger,
        "skip" => PillTone::Success,
        _ => PillTone::Neutral,
    };
    pill_badge(format!("{} · {}", crew.name, crew.note), tone, palette, None)
}

fn render_active_benches_section(
    scene: &OfficeScene,
    selected_gid: Option<&str>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mut body = h_flex().w_full().flex_wrap().gap_2p5();
    if scene.active_benches.is_empty() {
        body = body.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("현재 실행 중인 에이전트 작업대가 없어요."),
        );
    } else {
        for item in &scene.active_benches {
            body = body.child(render_office_ticket_card(
                item,
                selected_gid == Some(item.gid.as_str()),
                true,
                palette,
                cx,
            ));
        }
    }

    v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .gap_3()
        .child(
            h_flex().items_center().justify_between().child(
                div()
                    .text_sm()
                    .font_bold()
                    .text_color(palette.text_main)
                    .child(if scene.max_runs > 0 {
                        format!(
                            "활성 작업대 ({} / {})",
                            scene.active_benches.len(),
                            scene.max_runs
                        )
                    } else {
                        format!("활성 작업대 ({})", scene.active_benches.len())
                    }),
            ),
        )
        .child(body)
        .into_any_element()
}

fn render_repo_pipeline_card(
    line: &OfficeRepoLine,
    selected_gid: Option<&str>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mut header = h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_base()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child(line.name.clone()),
                )
                .when(!line.agent.is_empty(), |r| {
                    r.child(pill_badge(line.agent.clone(), PillTone::Neutral, palette, None))
                })
                .child(pill_badge(
                    if line.train { "트레인" } else { "퀵 배송" },
                    if line.train {
                        PillTone::Info
                    } else {
                        PillTone::Neutral
                    },
                    palette,
                    None,
                )),
        );

    if !line.gates.is_empty() {
        header = header.child(
            div()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child(format!("검수: {}", line.gates.join(", "))),
        );
    }

    let columns = h_flex()
        .w_full()
        .items_start()
        .gap_2p5()
        .child(render_pipeline_lane(
            "작업 중",
            &line.working,
            selected_gid,
            palette,
            cx,
        ))
        .child(render_pipeline_lane(
            "리뷰·검수",
            &line.review,
            selected_gid,
            palette,
            cx,
        ))
        .child(render_pipeline_lane(
            "마일스톤",
            &line.milestone,
            selected_gid,
            palette,
            cx,
        ))
        .child(render_pipeline_lane(
            "배포",
            &line.deploy,
            selected_gid,
            palette,
            cx,
        ));

    v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .gap_3()
        .child(header)
        .child(columns)
        .into_any_element()
}

fn render_pipeline_lane(
    title: &str,
    items: &[OfficeTicketItem],
    selected_gid: Option<&str>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mut lane = v_flex()
        .flex_1()
        .min_w_0()
        .rounded_lg()
        .bg(palette.grey.s50)
        .p_2p5()
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(text_badge_size())
                        .font_semibold()
                        .text_color(palette.text_muted)
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(items.len().to_string()),
                ),
        );

    if items.is_empty() {
        lane = lane.child(
            div()
                .py_2()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child("비어 있음"),
        );
    } else {
        for it in items {
            lane = lane.child(render_office_ticket_card(
                it,
                selected_gid == Some(it.gid.as_str()),
                false,
                palette,
                cx,
            ));
        }
    }
    lane.into_any_element()
}

fn render_office_ticket_card(
    item: &OfficeTicketItem,
    selected: bool,
    wide: bool,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let (st_label, st_tone) = stage_meta(&item.stage);
    let gid = item.gid.clone();

    let mut card = v_flex()
        .id(SharedString::from(format!(
            "office-ticket-{}-{}",
            if wide { "w" } else { "n" },
            item.gid
        )))
        .when(wide, |c| c.w(rems(18.0)))
        .when(!wide, |c| c.w_full())
        .cursor_pointer()
        .rounded_lg()
        .border_1()
        .border_color(if selected {
            palette.primary
        } else {
            palette.border
        })
        .bg(palette.surface)
        .hover(|s| s.bg(palette.grey.s50))
        .p_2p5()
        .gap_1()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.office_state.selected_ticket_gid =
                if this.office_state.selected_ticket_gid.as_deref() == Some(gid.as_str()) {
                    None
                } else {
                    Some(gid.clone())
                };
            cx.notify();
        }))
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_1()
                .child(
                    div()
                        .text_size(text_badge_size())
                        .font_bold()
                        .text_color(palette.primary)
                        .child(item.key.clone()),
                )
                .child(pill_badge(st_label, tone_to_pill(st_tone), palette, None)),
        )
        .child(
            div()
                .text_size(text_secondary_size())
                .font_medium()
                .text_color(palette.text_main)
                .truncate()
                .child(item.name.clone()),
        );

    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(repo) = &item.repo
        && wide
    {
        meta_parts.push(repo.clone());
    }
    if let Some(num) = item.pr_number {
        meta_parts.push(format!("PR #{num}"));
    }
    if item.rework_count > 0 {
        meta_parts.push(format!("재작업 {}회", item.rework_count));
    }
    if item.checks_status != "none" {
        let lbl = match item.checks_status {
            "pass" => "체크 통과",
            "fail" => "체크 실패",
            "run" => "체크 중",
            _ => "",
        };
        if !lbl.is_empty() {
            meta_parts.push(lbl.to_string());
        }
    }
    if !meta_parts.is_empty() {
        card = card.child(
            div()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child(meta_parts.join(" · ")),
        );
    }
    card.into_any_element()
}

fn render_ticket_strip_section(
    title: &str,
    items: &[OfficeTicketItem],
    selected_gid: Option<&str>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mut strip = h_flex().w_full().flex_wrap().gap_2();
    if items.is_empty() {
        strip = strip.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("없음"),
        );
    } else {
        for it in items {
            strip = strip.child(render_office_ticket_card(
                it,
                selected_gid == Some(it.gid.as_str()),
                true,
                palette,
                cx,
            ));
        }
    }

    v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .gap_2p5()
        .child(
            div()
                .text_sm()
                .font_bold()
                .text_color(palette.text_main)
                .child(format!("{title} ({})", items.len())),
        )
        .child(strip)
        .into_any_element()
}

fn render_selected_ticket_detail(
    item: &OfficeTicketItem,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let (st_label, st_tone) = stage_meta(&item.stage);
    let key_for_board = item.key.clone();
    let gid_for_board = item.gid.clone();
    let gid_for_blocked = item.gid.clone();
    let is_blocked_like = matches!(item.stage.as_str(), "blocked" | "conflict");
    let pr_url = item.pr_url.clone();
    let ticket_url = item.url.clone();

    v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.primary)
        .bg(palette.surface)
        .p_4()
        .gap_2()
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .child(
                    h_flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .text_base()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child(format!("{} · {}", item.key, item.name)),
                        )
                        .child(pill_badge(st_label, tone_to_pill(st_tone), palette, None)),
                )
                .child(
                    h_flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("office-detail-board")
                                .label("보드에서 열기")
                                .primary()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_route(
                                        DirectNavRoute::Board {
                                            ticket_key: Some(key_for_board.clone()),
                                            ticket_gid: Some(gid_for_board.clone()),
                                            project_id: None,
                                        },
                                        cx,
                                    );
                                })),
                        )
                        .when(is_blocked_like, |r| {
                            r.child(
                                Button::new("office-detail-blocked")
                                    .label("막힘 화면으로 이동")
                                    .outline()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_blocked_ticket(
                                            None,
                                            Some(gid_for_blocked.clone()),
                                            cx,
                                        );
                                    })),
                            )
                        })
                        .when_some(pr_url, |r, url| {
                            r.child(
                                Button::new("office-detail-pr")
                                    .icon(IconName::ExternalLink)
                                    .label(format!("PR #{}", item.pr_number.unwrap_or(0)))
                                    .outline()
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.open_url(&url);
                                    })),
                            )
                        })
                        .when_some(ticket_url, |r, url| {
                            r.child(
                                Button::new("office-detail-url")
                                    .icon(IconName::ExternalLink)
                                    .label("티켓 열기")
                                    .small()
                                    .ghost()
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.open_url(&url);
                                    })),
                            )
                        })
                        .child(
                            Button::new("office-detail-close")
                                .icon(IconName::Close)
                                .small()
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.office_state.selected_ticket_gid = None;
                                    this.office_state.selected_hit = None;
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .when_some(item.ws_comment.as_ref(), |c, comment| {
            c.child(
                div()
                    .text_size(text_secondary_size())
                    .text_color(if item.stage == "blocked" {
                        palette.danger.s700
                    } else {
                        palette.text_muted
                    })
                    .child(comment.clone()),
            )
        })
        .when_some(item.review_summary.as_ref(), |c, rev| {
            c.child(
                div()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_muted)
                    .child(format!("최근 리뷰: {rev}")),
            )
        })
        .child(
            h_flex()
                .flex_wrap()
                .gap_3()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .when_some(item.repo.as_ref(), |r, repo| {
                    let wt = item
                        .worktree_name
                        .as_deref()
                        .map(|w| format!("{repo}/{w}"))
                        .unwrap_or_else(|| repo.clone());
                    r.child(format!("워크트리: {wt}"))
                })
                .when(!item.agent.is_empty(), |r| {
                    r.child(format!("에이전트: {}", item.agent))
                })
                .when_some(item.started_at.as_ref(), |r, ts| {
                    r.child(format!("시작: {}", format_relative_time(ts)))
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{dark_palette, light_palette};

    #[test]
    fn pixel_color_resolver_keeps_dark_outlines_in_both_themes() {
        let light = light_palette();
        let dark = dark_palette();

        let light_outline = hsla_to_bgra(resolve_pixel_color(PixelColorToken::grey(900), &light));
        let dark_outline = hsla_to_bgra(resolve_pixel_color(PixelColorToken::grey(900), &dark));
        // Both outlines should remain dark (low RGB luminance) even though dark_palette inverts scales.
        assert!(light_outline[0] < 60 && light_outline[1] < 60 && light_outline[2] < 60);
        assert!(dark_outline[0] < 60 && dark_outline[1] < 60 && dark_outline[2] < 60);

        let light_label = hsla_to_bgra(resolve_pixel_color(PixelColorToken::grey(50), &light));
        let dark_label = hsla_to_bgra(resolve_pixel_color(PixelColorToken::grey(50), &dark));
        assert!(light_label[0] > 220 && light_label[1] > 220 && light_label[2] > 220);
        assert!(dark_label[0] > 220 && dark_label[1] > 220 && dark_label[2] > 220);
    }

    #[test]
    fn office_view_state_animation_frame_wraps_and_leave_clears_hover() {
        let mut st = OfficeViewState {
            hovered_hit_id: Some("bench-1".to_string()),
            ..Default::default()
        };
        for _ in 0..FACTORY_ANIM_FRAMES {
            st.advance_anim_frame();
        }
        assert_eq!(st.anim_frame, 0);
        st.leave_view();
        assert!(st.hovered_hit_id.is_none());
        assert!(st.anim_abort.is_none());
    }

    #[test]
    fn canvas_cache_invalidates_when_palette_scales_differ_under_same_is_dark() {
        use crate::theme::palette_from_theme;
        use std::collections::HashMap;
        use tp_core::ThemeEntry;

        let make_theme = |id: &str, base: &str, primary_500: &str, grey_500: &str| {
            let mut tokens = HashMap::new();
            tokens.insert("color-primary-500".to_string(), primary_500.to_string());
            tokens.insert("color-grey-500".to_string(), grey_500.to_string());
            palette_from_theme(&ThemeEntry {
                id: id.to_string(),
                base: base.to_string(),
                tokens,
                ok: true,
                ..ThemeEntry::default()
            })
        };

        let scene = FactoryScene::default();
        for base in ["dark", "light"] {
            let theme_a = make_theme("custom-a", base, "#11aa22", "#334455");
            let theme_b = make_theme("custom-b", base, "#dd3355", "#778899");
            assert_eq!(theme_a.is_dark, theme_b.is_dark);

            let key_a = OfficeCanvasCacheKey::new(&theme_a, "", &scene);
            let key_b = OfficeCanvasCacheKey::new(&theme_b, "", &scene);
            assert_ne!(
                key_a, key_b,
                "cache key must differ for {base} themes with different color scales"
            );

            let st = OfficeViewState::default();
            let mut dropped: Vec<Arc<RenderImage>> = Vec::new();

            let first = st.get_or_build_canvas_cache_with_drop(&scene, &theme_a, |img| {
                dropped.push(img);
            });
            let second = st.get_or_build_canvas_cache_with_drop(&scene, &theme_a, |img| {
                dropped.push(img);
            });
            assert!(
                Arc::ptr_eq(&first.image, &second.image),
                "identical palette fingerprint must reuse cached RenderImage"
            );
            assert!(dropped.is_empty());

            let third = st.get_or_build_canvas_cache_with_drop(&scene, &theme_b, |img| {
                dropped.push(img);
            });
            assert!(
                !Arc::ptr_eq(&first.image, &third.image),
                "different color scales under same is_dark must rebuild RenderImage cache"
            );
            assert_eq!(dropped.len(), 1);
            assert!(Arc::ptr_eq(&dropped[0], &first.image));
            assert_ne!(first.key, third.key);
        }
    }
}
