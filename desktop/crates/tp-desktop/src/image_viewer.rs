use crate::context_menu::build_image_attachment_menu_items;
use crate::shell::DesktopShell;
use crate::svg_preview::{rasterize_svg_preview, safe_svg_dimensions, system_font_db};
use crate::theme::TpPalette;
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, BorderStyle, Bounds, Context, Corners, CursorStyle, Edges, Entity, Hsla, Image,
    ImageFormat, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, ParentElement as _, PathBuilder, PinchEvent, Pixels, Point,
    Rgba as GpuiRgba, ScrollDelta, ScrollEvent, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, canvas, div, hsla, img, point, prelude::FluentBuilder as _, px, quad,
    rems, size, transparent_black,
};
use image::{DynamicImage, ImageDecoder as _, ImageReader, metadata::Orientation};
use std::cell::Cell;
use std::f32::consts::FRAC_PI_6;
use std::fmt::Write as _;
use std::io::Cursor;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub const VIEWER_MIN_SCALE: f32 = 0.1;
pub const VIEWER_MAX_SCALE: f32 = 8.0;
pub const VIEWER_ZOOM_STEP: f32 = 1.25;
pub const VIEWER_FIT_PADDING: f32 = 24.0;
pub const IMAGE_VIEWER_COPY_FEEDBACK_SECS: u64 = 2;
/// Pixel equivalent per discrete mouse-wheel line notch for smooth zoom steps.
const WHEEL_LINE_PX: f32 = 36.0;
const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const MODAL_MAX_WIDTH_PX: f32 = 1600.0;
const MODAL_MAX_HEIGHT_PX: f32 = 1200.0;
const PEN_MIN_POINT_DISTANCE_PX: f32 = 1.5;
const TEXT_EDITOR_MIN_WIDTH_PX: f32 = 240.0;
const TEXT_EDITOR_ESTIMATED_HEIGHT_PX: f32 = 108.0;
const ANNOTATION_FONT_STACK: &str = "Apple SD Gothic Neo, Malgun Gothic, Noto Sans CJK KR, Noto Sans KR, Plus Jakarta Sans, DejaVu Sans, sans-serif";
static NEXT_COPY_GENERATION: AtomicU64 = AtomicU64::new(1);

fn next_copy_generation() -> u64 {
    NEXT_COPY_GENERATION.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewerSize {
    pub width: f32,
    pub height: f32,
}

impl ViewerSize {
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }

    pub fn is_valid(self) -> bool {
        self.width.is_finite() && self.height.is_finite() && self.width > 0.0 && self.height > 0.0
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ViewerPoint {
    pub x: f32,
    pub y: f32,
}

impl ViewerPoint {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ViewerRect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl ViewerRect {
    pub const fn new(left: f32, top: f32, width: f32, height: f32) -> Self {
        Self {
            left,
            top,
            width,
            height,
        }
    }

    pub fn is_valid(self) -> bool {
        self.left.is_finite()
            && self.top.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
    }

    pub fn contains(self, pt: ViewerPoint) -> bool {
        self.is_valid()
            && pt.x >= self.left
            && pt.x <= self.left + self.width
            && pt.y >= self.top
            && pt.y <= self.top + self.height
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ViewerZoomMode {
    #[default]
    Fit,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageCopyFeedback {
    Copied { generation: u64 },
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageViewerTarget {
    ProjectChat,
    GlobalChat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageViewerKeyAction {
    Close,
    CancelTextDraft,
    PrevImage,
    NextImage,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    CopyImage,
    Undo,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageViewerDragState {
    pub start_pointer: ViewerPoint,
    pub start_offset: ViewerPoint,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AnnotationTool {
    #[default]
    None,
    Pen,
    Arrow,
    Text,
}

impl AnnotationTool {
    pub const ALL: [Self; 4] = [Self::None, Self::Pen, Self::Arrow, Self::Text];

    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "이동",
            Self::Pen => "펜",
            Self::Arrow => "화살표",
            Self::Text => "텍스트",
        }
    }

    pub const fn icon(self) -> AssetIconName {
        match self {
            Self::None => AssetIconName::Hand,
            Self::Pen => AssetIconName::Pen,
            Self::Arrow => AssetIconName::ArrowUpRight,
            Self::Text => AssetIconName::Type,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AnnotationColorId {
    #[default]
    Red,
    Blue,
    Yellow,
    Green,
    Black,
    White,
}

impl AnnotationColorId {
    pub const ALL: [Self; 6] = [
        Self::Red,
        Self::Blue,
        Self::Yellow,
        Self::Green,
        Self::Black,
        Self::White,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Red => "빨강",
            Self::Blue => "파랑",
            Self::Yellow => "노랑",
            Self::Green => "초록",
            Self::Black => "검정",
            Self::White => "흰색",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AnnotationSize {
    Thin,
    #[default]
    Medium,
    Thick,
}

impl AnnotationSize {
    pub const ALL: [Self; 3] = [Self::Thin, Self::Medium, Self::Thick];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Thin => "얇게",
            Self::Medium => "보통",
            Self::Thick => "굵게",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PenAnnotation {
    pub color_id: AnnotationColorId,
    pub size: AnnotationSize,
    pub points: Vec<ViewerPoint>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArrowAnnotation {
    pub color_id: AnnotationColorId,
    pub size: AnnotationSize,
    pub from: ViewerPoint,
    pub to: ViewerPoint,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextAnnotation {
    pub color_id: AnnotationColorId,
    pub size: AnnotationSize,
    pub x: f32,
    pub y: f32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Annotation {
    Pen(PenAnnotation),
    Arrow(ArrowAnnotation),
    Text(TextAnnotation),
}

#[derive(Debug, Clone, PartialEq)]
pub enum LiveAnnotationDraft {
    Pen(PenAnnotation),
    Arrow(ArrowAnnotation),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextDraft {
    pub id: u64,
    pub x: f32,
    pub y: f32,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingViewerAction {
    Close,
    SwitchIndex(usize),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ImageViewerApplyMode {
    #[default]
    AttachToChat,
    ReplaceDraft {
        draft_indices: Vec<usize>,
    },
}

impl ImageViewerApplyMode {
    pub fn apply_label(&self) -> &'static str {
        match self {
            Self::AttachToChat => "채팅에 첨부",
            Self::ReplaceDraft { .. } => "적용",
        }
    }

    pub fn draft_index_for(&self, viewer_index: usize) -> Option<usize> {
        match self {
            Self::AttachToChat => None,
            Self::ReplaceDraft { draft_indices } => draft_indices.get(viewer_index).copied(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnnotationMetrics {
    pub stroke_width: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub arrow_head_length: f32,
    pub min_arrow_length: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArrowGeometry {
    pub length: f32,
    pub shaft_end: ViewerPoint,
    pub left_wing: ViewerPoint,
    pub right_wing: ViewerPoint,
}

#[derive(Debug, Clone)]
pub struct ImageViewerEntry {
    pub url: String,
    pub name: String,
    pub image: Arc<Image>,
    pub bytes: Vec<u8>,
    pub natural_size: Option<ViewerSize>,
}

impl ImageViewerEntry {
    pub fn new(url: String, name: String, image: Arc<Image>, bytes: Vec<u8>) -> Self {
        let natural_size = image_dimensions_from_bytes(image.format, &bytes);
        Self {
            url,
            name,
            image,
            bytes,
            natural_size,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImageViewerModal {
    pub items: Vec<ImageViewerEntry>,
    pub index: usize,
    pub mode: ViewerZoomMode,
    pub scale: f32,
    pub offset: ViewerPoint,
    pub drag: Option<ImageViewerDragState>,
    pub copy_feedback: Option<ImageCopyFeedback>,
    copy_generation: u64,
    pub apply_mode: ImageViewerApplyMode,
    pub tool: AnnotationTool,
    pub color_id: AnnotationColorId,
    pub stroke_size: AnnotationSize,
    pub annotations: Vec<Annotation>,
    pub live_draft: Option<LiveAnnotationDraft>,
    pub text_draft: Option<TextDraft>,
    pub pending_action: Option<PendingViewerAction>,
    pub action_error: Option<String>,
    next_text_draft_id: u64,
    /// Last prepainted stage bounds in window coordinates (updated without triggering re-render).
    stage_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Last prepainted image bounds in window coordinates (updated without triggering re-render).
    image_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Default for ImageViewerModal {
    fn default() -> Self {
        Self::new(Vec::new(), 0)
    }
}

impl ImageViewerModal {
    pub fn new(items: Vec<ImageViewerEntry>, index: usize) -> Self {
        Self::with_apply_mode(items, index, ImageViewerApplyMode::AttachToChat)
    }

    pub fn new_draft_editor(
        items: Vec<ImageViewerEntry>,
        index: usize,
        draft_indices: Vec<usize>,
    ) -> Self {
        Self::with_apply_mode(
            items,
            index,
            ImageViewerApplyMode::ReplaceDraft { draft_indices },
        )
    }

    fn with_apply_mode(
        items: Vec<ImageViewerEntry>,
        index: usize,
        apply_mode: ImageViewerApplyMode,
    ) -> Self {
        let safe_index = clamp_image_index(index, items.len());
        Self {
            items,
            index: safe_index,
            mode: ViewerZoomMode::Fit,
            scale: 1.0,
            offset: ViewerPoint::default(),
            drag: None,
            copy_feedback: None,
            copy_generation: 0,
            apply_mode,
            tool: AnnotationTool::None,
            color_id: AnnotationColorId::Red,
            stroke_size: AnnotationSize::Medium,
            annotations: Vec::new(),
            live_draft: None,
            text_draft: None,
            pending_action: None,
            action_error: None,
            next_text_draft_id: 1,
            stage_bounds: Rc::new(Cell::new(None)),
            image_bounds: Rc::new(Cell::new(None)),
        }
    }

    pub fn current_entry(&self) -> Option<&ImageViewerEntry> {
        let idx = clamp_image_index(self.index, self.items.len());
        self.items.get(idx)
    }

    pub fn current_natural_size(&self) -> Option<ViewerSize> {
        self.current_entry().and_then(|e| e.natural_size)
    }

    pub fn has_text_draft_content(&self) -> bool {
        self.text_draft
            .as_ref()
            .is_some_and(|d| !d.text.trim().is_empty())
    }

    pub fn has_unsaved_edits(&self) -> bool {
        !self.annotations.is_empty() || self.has_text_draft_content()
    }

    pub fn clear_editing_state(&mut self) {
        self.annotations.clear();
        self.live_draft = None;
        self.text_draft = None;
        self.pending_action = None;
        self.action_error = None;
    }

    pub fn select_tool(&mut self, next_tool: AnnotationTool) {
        if self.text_draft.is_some() {
            self.commit_text_draft();
        }
        self.live_draft = None;
        self.drag = None;
        self.tool = next_tool;
        self.pending_action = None;
        self.action_error = None;
    }

    pub fn set_color(&mut self, color_id: AnnotationColorId) {
        self.color_id = color_id;
        self.action_error = None;
    }

    pub fn set_stroke_size(&mut self, stroke_size: AnnotationSize) {
        self.stroke_size = stroke_size;
        self.action_error = None;
    }

    pub fn undo_last(&mut self) -> bool {
        let popped = self.annotations.pop().is_some();
        self.pending_action = None;
        self.action_error = None;
        popped
    }

    pub fn commit_text_draft(&mut self) -> bool {
        let Some(draft) = self.text_draft.take() else {
            return false;
        };
        if draft.text.trim().is_empty() {
            return false;
        }
        self.annotations.push(Annotation::Text(TextAnnotation {
            color_id: self.color_id,
            size: self.stroke_size,
            x: draft.x,
            y: draft.y,
            text: draft.text.trim_end().to_string(),
        }));
        self.pending_action = None;
        self.action_error = None;
        true
    }

    pub fn cancel_text_draft(&mut self) -> bool {
        let had = self.text_draft.take().is_some();
        if had && !self.has_unsaved_edits() {
            self.pending_action = None;
        }
        had
    }

    pub fn begin_text_draft(&mut self, natural_pt: ViewerPoint) -> Option<u64> {
        let nat = self.current_natural_size()?;
        if self.text_draft.is_some() {
            self.commit_text_draft();
        }
        let metrics = compute_annotation_metrics(self.stroke_size, nat);
        let clamped_x = natural_pt
            .x
            .clamp(0.0, (nat.width - metrics.font_size).max(0.0));
        let clamped_y = natural_pt
            .y
            .clamp(0.0, (nat.height - metrics.line_height).max(0.0));
        let id = self.next_text_draft_id;
        self.next_text_draft_id = self.next_text_draft_id.saturating_add(1);
        self.text_draft = Some(TextDraft {
            id,
            x: clamped_x,
            y: clamped_y,
            text: String::new(),
        });
        self.pending_action = None;
        self.action_error = None;
        Some(id)
    }

    pub fn update_text_draft(&mut self, text: String) -> bool {
        let Some(draft) = self.text_draft.as_mut() else {
            return false;
        };
        if draft.text == text {
            return false;
        }
        draft.text = text;
        self.action_error = None;
        if !self.has_unsaved_edits() {
            self.pending_action = None;
        }
        true
    }

    pub fn begin_stroke(&mut self, natural_pt: ViewerPoint) -> bool {
        if self.current_natural_size().is_none() {
            return false;
        }
        let draft = match self.tool {
            AnnotationTool::Pen => LiveAnnotationDraft::Pen(PenAnnotation {
                color_id: self.color_id,
                size: self.stroke_size,
                points: vec![natural_pt],
            }),
            AnnotationTool::Arrow => LiveAnnotationDraft::Arrow(ArrowAnnotation {
                color_id: self.color_id,
                size: self.stroke_size,
                from: natural_pt,
                to: natural_pt,
            }),
            AnnotationTool::None | AnnotationTool::Text => return false,
        };
        self.live_draft = Some(draft);
        self.pending_action = None;
        self.action_error = None;
        true
    }

    pub fn move_stroke(&mut self, natural_pt: ViewerPoint) -> bool {
        let Some(draft) = self.live_draft.as_mut() else {
            return false;
        };
        match draft {
            LiveAnnotationDraft::Pen(pen) => {
                if let Some(last) = pen.points.last()
                    && (natural_pt.x - last.x).hypot(natural_pt.y - last.y)
                        < PEN_MIN_POINT_DISTANCE_PX
                {
                    return false;
                }
                pen.points.push(natural_pt);
                true
            }
            LiveAnnotationDraft::Arrow(arrow) => {
                if (arrow.to.x - natural_pt.x).abs() < 0.01
                    && (arrow.to.y - natural_pt.y).abs() < 0.01
                {
                    return false;
                }
                arrow.to = natural_pt;
                true
            }
        }
    }

    pub fn finish_stroke(&mut self, natural_pt: Option<ViewerPoint>, commit: bool) -> bool {
        let Some(draft) = self.live_draft.take() else {
            return false;
        };
        if !commit {
            return true;
        }
        let Some(nat) = self.current_natural_size() else {
            return true;
        };
        match draft {
            LiveAnnotationDraft::Pen(mut pen) => {
                if let Some(pt) = natural_pt
                    && pen
                        .points
                        .last()
                        .is_none_or(|last| last.x != pt.x || last.y != pt.y)
                {
                    pen.points.push(pt);
                }
                if !pen.points.is_empty() {
                    self.annotations.push(Annotation::Pen(pen));
                }
            }
            LiveAnnotationDraft::Arrow(mut arrow) => {
                if let Some(pt) = natural_pt {
                    arrow.to = pt;
                }
                let metrics = compute_annotation_metrics(arrow.size, nat);
                if (arrow.to.x - arrow.from.x).hypot(arrow.to.y - arrow.from.y)
                    >= metrics.min_arrow_length
                {
                    self.annotations.push(Annotation::Arrow(arrow));
                }
            }
        }
        true
    }

    pub fn reset_view(&mut self) {
        self.mode = ViewerZoomMode::Fit;
        self.scale = 1.0;
        self.offset = ViewerPoint::default();
        self.drag = None;
    }

    pub fn clear_copy_feedback(&mut self) {
        self.copy_feedback = None;
        self.copy_generation = next_copy_generation();
    }

    pub fn mark_copied(&mut self) -> u64 {
        let generation = next_copy_generation();
        self.copy_generation = generation;
        self.copy_feedback = Some(ImageCopyFeedback::Copied { generation });
        generation
    }

    pub fn set_copy_error(&mut self, error: String) {
        self.copy_generation = next_copy_generation();
        self.copy_feedback = Some(ImageCopyFeedback::Error(error));
    }

    pub fn clear_copy_if_generation(&mut self, generation: u64) -> bool {
        if matches!(
            self.copy_feedback,
            Some(ImageCopyFeedback::Copied { generation: g }) if g == generation
        ) {
            self.copy_feedback = None;
            true
        } else {
            false
        }
    }

    pub fn set_index(&mut self, next_index: usize) -> bool {
        let clamped = clamp_image_index(next_index, self.items.len());
        if clamped == self.index {
            return false;
        }
        self.index = clamped;
        self.reset_view();
        self.clear_copy_feedback();
        self.clear_editing_state();
        true
    }

    #[cfg(test)]
    pub fn step_index(&mut self, delta: isize) -> bool {
        let next = step_image_index(self.index, delta, self.items.len());
        self.set_index(next)
    }

    /// Guarded close: returns `true` if safe to close immediately, or `false` after
    /// arming `pending_action = Some(PendingViewerAction::Close)` when unsaved edits exist.
    pub fn request_close(&mut self) -> bool {
        if self.text_draft.as_ref().is_some_and(|d| d.text.trim().is_empty()) {
            self.text_draft = None;
        }
        if self.has_unsaved_edits() {
            self.pending_action = Some(PendingViewerAction::Close);
            return false;
        }
        self.clear_editing_state();
        true
    }

    /// Guarded image switch: switches immediately when clean, or sets `pending_action`
    /// when unsaved annotations exist. Returns `true` if state changed.
    pub fn request_set_index(&mut self, next_index: usize) -> bool {
        let clamped = clamp_image_index(next_index, self.items.len());
        if clamped == self.index {
            return false;
        }
        if self.text_draft.as_ref().is_some_and(|d| d.text.trim().is_empty()) {
            self.text_draft = None;
        }
        if self.has_unsaved_edits() {
            self.pending_action = Some(PendingViewerAction::SwitchIndex(clamped));
            return true;
        }
        self.set_index(clamped)
    }

    pub fn request_step_index(&mut self, delta: isize) -> bool {
        let next = step_image_index(self.index, delta, self.items.len());
        self.request_set_index(next)
    }

    pub fn confirm_discard_pending(&mut self) -> Option<PendingViewerAction> {
        let action = self.pending_action.take()?;
        self.clear_editing_state();
        match action {
            PendingViewerAction::Close => Some(PendingViewerAction::Close),
            PendingViewerAction::SwitchIndex(idx) => {
                let _ = self.set_index(idx);
                Some(PendingViewerAction::SwitchIndex(self.index))
            }
        }
    }

    pub fn cancel_pending_action(&mut self) -> bool {
        self.pending_action.take().is_some()
    }

    pub fn effective_stage_size(&self, fallback_viewport: ViewerSize) -> ViewerSize {
        if let Some(bounds) = self.stage_bounds.get() {
            let size = ViewerSize::new(f32::from(bounds.size.width), f32::from(bounds.size.height));
            if size.is_valid() {
                return size;
            }
        }
        estimate_stage_size(fallback_viewport.width, fallback_viewport.height)
    }

    pub fn effective_image_rect(&self, fallback_viewport: ViewerSize) -> Option<ViewerRect> {
        if let Some(bounds) = self.image_bounds.get() {
            let rect = ViewerRect::new(
                f32::from(bounds.origin.x),
                f32::from(bounds.origin.y),
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
            );
            if rect.is_valid() {
                return Some(rect);
            }
        }
        let nat = self.current_natural_size()?;
        let stage_size = self.effective_stage_size(fallback_viewport);
        let stage_origin = self
            .stage_bounds
            .get()
            .map(|b| ViewerPoint::new(f32::from(b.origin.x), f32::from(b.origin.y)))
            .unwrap_or_default();
        let fit = self.fit_scale_for_stage(stage_size);
        let scale = self.effective_scale(fit);
        Some(compute_displayed_image_rect(
            stage_origin,
            stage_size,
            nat,
            scale,
            self.offset,
        ))
    }

    pub fn window_point_in_image(
        &self,
        window_pos: ViewerPoint,
        fallback_viewport: ViewerSize,
    ) -> bool {
        self.effective_image_rect(fallback_viewport)
            .is_some_and(|rect| rect.contains(window_pos))
    }

    pub fn window_point_to_natural(
        &self,
        window_pos: ViewerPoint,
        fallback_viewport: ViewerSize,
    ) -> Option<ViewerPoint> {
        let nat = self.current_natural_size()?;
        let rect = self.effective_image_rect(fallback_viewport)?;
        Some(window_to_natural_point(window_pos, rect, nat))
    }

    pub fn pointer_from_stage_center(&self, window_pos: ViewerPoint) -> ViewerPoint {
        let Some(bounds) = self.stage_bounds.get() else {
            return ViewerPoint::default();
        };
        let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) / 2.0;
        let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.0;
        ViewerPoint::new(window_pos.x - cx, window_pos.y - cy)
    }

    pub fn fit_scale_for_stage(&self, stage: ViewerSize) -> f32 {
        self.current_natural_size()
            .map(|nat| compute_fit_scale(stage, nat, VIEWER_FIT_PADDING))
            .unwrap_or(1.0)
    }

    pub fn effective_scale(&self, fit_scale: f32) -> f32 {
        match self.mode {
            ViewerZoomMode::Fit => fit_scale,
            ViewerZoomMode::Manual => clamp_scale(self.scale, fit_scale),
        }
    }

    pub fn zoom_step(&mut self, direction: i32, stage: ViewerSize) -> bool {
        let Some(nat) = self.current_natural_size() else {
            return false;
        };
        let fit = compute_fit_scale(stage, nat, VIEWER_FIT_PADDING);
        let cur = self.effective_scale(fit);
        let next = step_zoom(cur, direction, fit);
        if (next - cur).abs() < 1e-4 && self.mode == ViewerZoomMode::Manual {
            return false;
        }
        self.mode = ViewerZoomMode::Manual;
        self.scale = next;
        self.offset = zoom_around_point(self.offset, cur, next, ViewerPoint::default(), stage, nat);
        true
    }

    pub fn zoom_to_scale_around(
        &mut self,
        next_scale: f32,
        window_pos: ViewerPoint,
        pointer_from_center: ViewerPoint,
        stage: ViewerSize,
    ) -> bool {
        let Some(nat) = self.current_natural_size() else {
            return false;
        };
        let fit = compute_fit_scale(stage, nat, VIEWER_FIT_PADDING);
        let cur = self.effective_scale(fit);
        let clamped = clamp_scale(next_scale, fit);
        if (clamped - cur).abs() < 1e-4 {
            return false;
        }
        let next_offset =
            zoom_around_point(self.offset, cur, clamped, pointer_from_center, stage, nat);
        self.mode = ViewerZoomMode::Manual;
        self.scale = clamped;
        self.offset = next_offset;
        if let Some(drag) = self.drag.as_mut() {
            drag.start_pointer = window_pos;
            drag.start_offset = next_offset;
        }
        true
    }

    pub fn toggle_double_click_zoom(
        &mut self,
        window_pos: ViewerPoint,
        pointer_from_center: ViewerPoint,
        stage: ViewerSize,
    ) {
        if self.tool != AnnotationTool::None || self.current_natural_size().is_none() {
            return;
        }
        if self.mode != ViewerZoomMode::Fit {
            self.reset_view();
            return;
        }
        let fit = self.fit_scale_for_stage(stage);
        let target = clamp_scale(if fit < 0.99 { 1.0 } else { 2.0 }, fit);
        let _ = self.zoom_to_scale_around(target, window_pos, pointer_from_center, stage);
    }

    pub fn can_pan(&self, stage: ViewerSize) -> bool {
        if self.tool != AnnotationTool::None {
            return false;
        }
        let fit = self.fit_scale_for_stage(stage);
        let scale = self.effective_scale(fit);
        can_pan_image(stage, self.current_natural_size(), scale)
    }

    pub fn begin_drag(&mut self, pointer: ViewerPoint, stage: ViewerSize) -> bool {
        if !self.can_pan(stage) {
            return false;
        }
        let fit = self.fit_scale_for_stage(stage);
        let scale = self.effective_scale(fit);
        let clamped_offset = self
            .current_natural_size()
            .map(|nat| clamp_pan_offset(self.offset, stage, nat, scale))
            .unwrap_or_default();
        self.offset = clamped_offset;
        self.drag = Some(ImageViewerDragState {
            start_pointer: pointer,
            start_offset: clamped_offset,
        });
        true
    }

    pub fn move_drag(&mut self, pointer: ViewerPoint, stage: ViewerSize) -> bool {
        let Some(drag) = self.drag else {
            return false;
        };
        let Some(nat) = self.current_natural_size() else {
            self.drag = None;
            return false;
        };
        let dx = pointer.x - drag.start_pointer.x;
        let dy = pointer.y - drag.start_pointer.y;
        let fit = compute_fit_scale(stage, nat, VIEWER_FIT_PADDING);
        let scale = self.effective_scale(fit);
        let next = clamp_pan_offset(
            ViewerPoint::new(drag.start_offset.x + dx, drag.start_offset.y + dy),
            stage,
            nat,
            scale,
        );
        if (next.x - self.offset.x).abs() < 0.01 && (next.y - self.offset.y).abs() < 0.01 {
            return false;
        }
        self.offset = next;
        true
    }

    pub fn end_drag(&mut self) -> bool {
        self.drag.take().is_some()
    }
}

/// Estimate the stage area before the first prepaint completes.
pub fn estimate_stage_size(viewport_w: f32, viewport_h: f32) -> ViewerSize {
    // Backdrop p_5 (20px each side) + borders, header (~44px), annotation footer (~64px),
    // and card max dimensions.
    let w = (viewport_w - 42.0).clamp(200.0, MODAL_MAX_WIDTH_PX - 2.0);
    let h = (viewport_h - 150.0).clamp(160.0, MODAL_MAX_HEIGHT_PX - 110.0);
    ViewerSize::new(w, h)
}

/// Compute displayed image bounds inside a stage given zoom scale and pan offset.
pub fn compute_displayed_image_rect(
    stage_origin: ViewerPoint,
    stage_size: ViewerSize,
    natural: ViewerSize,
    scale: f32,
    offset: ViewerPoint,
) -> ViewerRect {
    let clamped = clamp_pan_offset(offset, stage_size, natural, scale);
    let disp_w = (natural.width * scale).max(1.0);
    let disp_h = (natural.height * scale).max(1.0);
    let left = stage_origin.x + (stage_size.width - disp_w) / 2.0 + clamped.x;
    let top = stage_origin.y + (stage_size.height - disp_h) / 2.0 + clamped.y;
    ViewerRect::new(left, top, disp_w, disp_h)
}

/// Convert window coordinates inside a displayed image box into clamped natural image coordinates.
/// Mirrors `web/src/views/chat/imageAnnotation.ts:clientToNaturalPoint`.
pub fn window_to_natural_point(
    window_pos: ViewerPoint,
    image_rect: ViewerRect,
    natural: ViewerSize,
) -> ViewerPoint {
    if !image_rect.is_valid() || !natural.is_valid() {
        return ViewerPoint::default();
    }
    let raw_x = ((window_pos.x - image_rect.left) / image_rect.width) * natural.width;
    let raw_y = ((window_pos.y - image_rect.top) / image_rect.height) * natural.height;
    ViewerPoint::new(
        raw_x.clamp(0.0, natural.width),
        raw_y.clamp(0.0, natural.height),
    )
}

/// Convert natural image coordinates into display coordinates relative to the image container origin.
pub fn natural_to_display_point(natural_pt: ViewerPoint, scale: f32) -> ViewerPoint {
    if !scale.is_finite() || scale <= 0.0 {
        return ViewerPoint::default();
    }
    ViewerPoint::new(natural_pt.x * scale, natural_pt.y * scale)
}

/// Clamp the inline text editor position (in image-local display pixels) to the
/// portion of the image currently visible inside the stage viewport so the editor
/// and its confirm/cancel buttons are never clipped when zoomed in.
pub fn compute_text_editor_position(
    natural_pt: ViewerPoint,
    scale: f32,
    disp_size: ViewerSize,
    stage_size: ViewerSize,
    clamped_offset: ViewerPoint,
    editor_size: ViewerSize,
) -> ViewerPoint {
    let disp_pos = natural_to_display_point(natural_pt, scale);
    let img_origin_x = (stage_size.width - disp_size.width) / 2.0 + clamped_offset.x;
    let img_origin_y = (stage_size.height - disp_size.height) / 2.0 + clamped_offset.y;

    let vis_left = (-img_origin_x).clamp(0.0, disp_size.width);
    let vis_right = (stage_size.width - img_origin_x).clamp(vis_left, disp_size.width);
    let vis_top = (-img_origin_y).clamp(0.0, disp_size.height);
    let vis_bottom = (stage_size.height - img_origin_y).clamp(vis_top, disp_size.height);

    let max_left = (vis_right - editor_size.width - 8.0).max(vis_left);
    let max_top = (vis_bottom - editor_size.height - 8.0).max(vis_top);
    ViewerPoint::new(
        disp_pos.x.clamp(vis_left, max_left),
        disp_pos.y.clamp(vis_top, max_top),
    )
}

/// Compute scale-proportional stroke, font, and arrow metrics for the natural image resolution.
/// Mirrors `web/src/views/chat/imageAnnotation.ts:computeAnnotationMetrics`.
pub fn compute_annotation_metrics(size: AnnotationSize, natural: ViewerSize) -> AnnotationMetrics {
    let max_dim = natural.width.max(natural.height).max(1.0);
    let unit = (max_dim / 1000.0).clamp(0.75, 4.0);
    let (stroke, font, head) = match size {
        AnnotationSize::Thin => (3.0, 18.0, 14.0),
        AnnotationSize::Medium => (6.0, 28.0, 22.0),
        AnnotationSize::Thick => (10.0, 40.0, 32.0),
    };
    let stroke_width = stroke * unit;
    let font_size = (font * unit).round();
    let line_height = (font_size * 1.25).round();
    let arrow_head_length = head * unit;
    AnnotationMetrics {
        stroke_width,
        font_size,
        line_height,
        arrow_head_length,
        min_arrow_length: 4.0_f32.max(stroke_width),
    }
}

/// Compute shaft endpoint and arrowhead triangle vertices for an arrow annotation.
/// Mirrors `web/src/views/chat/imageAnnotation.ts:computeArrowGeometry`.
pub fn compute_arrow_geometry(
    from: ViewerPoint,
    to: ViewerPoint,
    head_length: f32,
) -> ArrowGeometry {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let length = dx.hypot(dy);
    if length == 0.0 {
        return ArrowGeometry {
            length: 0.0,
            shaft_end: to,
            left_wing: to,
            right_wing: to,
        };
    }
    let angle = dy.atan2(dx);
    let effective_head = head_length.min(length * 0.45);
    let head_angle = FRAC_PI_6;
    ArrowGeometry {
        length,
        shaft_end: ViewerPoint::new(
            to.x - angle.cos() * effective_head * 0.75,
            to.y - angle.sin() * effective_head * 0.75,
        ),
        left_wing: ViewerPoint::new(
            to.x - (angle - head_angle).cos() * effective_head,
            to.y - (angle - head_angle).sin() * effective_head,
        ),
        right_wing: ViewerPoint::new(
            to.x - (angle + head_angle).cos() * effective_head,
            to.y - (angle + head_angle).sin() * effective_head,
        ),
    }
}

/// Derive `<stem>-annotated.png` from an original file name or path.
/// Mirrors `web/src/views/chat/imageAnnotation.ts:annotatedFileName`.
pub fn annotated_file_name(original_name: &str) -> String {
    let leaf = original_name
        .rsplit(['/', '\\'])
        .next()
        .map(str::trim)
        .unwrap_or("");
    let stem = match leaf.rfind('.') {
        Some(dot) if dot > 0 => &leaf[..dot],
        Some(_) => "",
        None => leaf,
    };
    let stem = stem.strip_suffix("-annotated").unwrap_or(stem);
    let base = if stem.is_empty() { "image" } else { stem };
    format!("{base}-annotated.png")
}

/// Resolve theme palette color for an annotation swatch.
/// Mirrors `web/src/views/chat/imageAnnotation.ts:ANNOTATION_PALETTE`.
pub fn resolve_annotation_color(color_id: AnnotationColorId, palette: &TpPalette) -> Hsla {
    match color_id {
        AnnotationColorId::Red => palette.danger.s500,
        AnnotationColorId::Blue => palette.info.s500,
        AnnotationColorId::Yellow => {
            if palette.is_dark {
                palette.warning.s500
            } else {
                palette.warning.s400
            }
        }
        AnnotationColorId::Green => palette.success.s500,
        AnnotationColorId::Black => {
            if palette.is_dark {
                palette.background
            } else {
                palette.grey.s900
            }
        }
        AnnotationColorId::White => {
            if palette.is_dark {
                palette.grey.s900
            } else {
                palette.surface
            }
        }
    }
}

pub fn resolve_annotation_text_halo(color_id: AnnotationColorId, palette: &TpPalette) -> Hsla {
    match color_id {
        AnnotationColorId::White | AnnotationColorId::Yellow => {
            resolve_annotation_color(AnnotationColorId::Black, palette)
        }
        _ => resolve_annotation_color(AnnotationColorId::White, palette),
    }
}

fn hsla_to_hex(color: Hsla) -> String {
    let rgba = GpuiRgba::from(color);
    let r = (rgba.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (rgba.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (rgba.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn escape_xml_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            // Strip CR and XML 1.0 illegal control characters so resvg/usvg never fails on pasted input.
            '\r' | '\u{0000}'..='\u{0008}' | '\u{000B}' | '\u{000C}' | '\u{000E}'..='\u{001F}'
            | '\u{FFFE}' | '\u{FFFF}' => {}
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Build an SVG overlay in natural image coordinates for all annotations.
pub fn build_annotations_svg(
    annotations: &[Annotation],
    natural: ViewerSize,
    palette: &TpPalette,
) -> String {
    let w = natural.width.max(1.0);
    let h = natural.height.max(1.0);
    let mut svg = String::with_capacity(256 + annotations.len() * 128);
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.2}" height="{h:.2}" viewBox="0 0 {w:.2} {h:.2}">"#
    );

    for item in annotations {
        match item {
            Annotation::Pen(pen) => {
                let Some(first) = pen.points.first() else {
                    continue;
                };
                let metrics = compute_annotation_metrics(pen.size, natural);
                let color = hsla_to_hex(resolve_annotation_color(pen.color_id, palette));
                if pen.points.len() == 1 {
                    let r = metrics.stroke_width / 2.0;
                    let _ = writeln!(
                        svg,
                        r#"  <circle cx="{:.2}" cy="{:.2}" r="{:.2}" fill="{color}"/>"#,
                        first.x, first.y, r
                    );
                    continue;
                }
                let mut d = String::new();
                let _ = write!(d, "M {:.2} {:.2}", first.x, first.y);
                if pen.points.len() == 2 {
                    let second = pen.points[1];
                    let _ = write!(d, " L {:.2} {:.2}", second.x, second.y);
                } else {
                    for i in 1..pen.points.len() - 1 {
                        let curr = pen.points[i];
                        let next = pen.points[i + 1];
                        let mid_x = (curr.x + next.x) / 2.0;
                        let mid_y = (curr.y + next.y) / 2.0;
                        let _ = write!(d, " Q {:.2} {:.2} {:.2} {:.2}", curr.x, curr.y, mid_x, mid_y);
                    }
                    if let Some(last) = pen.points.last() {
                        let _ = write!(d, " L {:.2} {:.2}", last.x, last.y);
                    }
                }
                let _ = writeln!(
                    svg,
                    r#"  <path d="{d}" fill="none" stroke="{color}" stroke-width="{:.2}" stroke-linecap="round" stroke-linejoin="round"/>"#,
                    metrics.stroke_width
                );
            }
            Annotation::Arrow(arrow) => {
                let metrics = compute_annotation_metrics(arrow.size, natural);
                let geom = compute_arrow_geometry(arrow.from, arrow.to, metrics.arrow_head_length);
                if geom.length < metrics.min_arrow_length {
                    continue;
                }
                let color = hsla_to_hex(resolve_annotation_color(arrow.color_id, palette));
                let _ = writeln!(
                    svg,
                    r#"  <line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}" stroke="{color}" stroke-width="{:.2}" stroke-linecap="round"/>"#,
                    arrow.from.x, arrow.from.y, geom.shaft_end.x, geom.shaft_end.y, metrics.stroke_width
                );
                let _ = writeln!(
                    svg,
                    r#"  <polygon points="{:.2},{:.2} {:.2},{:.2} {:.2},{:.2}" fill="{color}"/>"#,
                    arrow.to.x,
                    arrow.to.y,
                    geom.left_wing.x,
                    geom.left_wing.y,
                    geom.right_wing.x,
                    geom.right_wing.y
                );
            }
            Annotation::Text(text) => {
                if text.text.trim().is_empty() {
                    continue;
                }
                let metrics = compute_annotation_metrics(text.size, natural);
                let color = hsla_to_hex(resolve_annotation_color(text.color_id, palette));
                let halo = hsla_to_hex(resolve_annotation_text_halo(text.color_id, palette));
                let halo_width = (metrics.font_size * 0.14).round().max(2.0);
                for (line_idx, raw_line) in text.text.split('\n').enumerate() {
                    let line = raw_line.trim_end_matches('\r');
                    if line.is_empty() {
                        continue;
                    }
                    let y = text.y + line_idx as f32 * metrics.line_height;
                    let escaped = escape_xml_text(line);
                    if escaped.is_empty() {
                        continue;
                    }
                    let _ = writeln!(
                        svg,
                        r#"  <text x="{:.2}" y="{:.2}" font-family="{ANNOTATION_FONT_STACK}" font-size="{:.2}" font-weight="600" dominant-baseline="text-before-edge" xml:space="preserve" fill="none" stroke="{halo}" stroke-width="{:.2}" stroke-linejoin="round">{escaped}</text>"#,
                        text.x, y, metrics.font_size, halo_width
                    );
                    let _ = writeln!(
                        svg,
                        r#"  <text x="{:.2}" y="{:.2}" font-family="{ANNOTATION_FONT_STACK}" font-size="{:.2}" font-weight="600" dominant-baseline="text-before-edge" xml:space="preserve" fill="{color}">{escaped}</text>"#,
                        text.x, y, metrics.font_size
                    );
                }
            }
        }
    }

    svg.push_str("</svg>\n");
    svg
}

fn annotation_usvg_options() -> resvg::usvg::Options<'static> {
    resvg::usvg::Options {
        resources_dir: None,
        fontdb: system_font_db(),
        font_family: "DejaVu Sans".to_string(),
        ..resvg::usvg::Options::default()
    }
}

/// Composite original image bytes and annotation vector/text layers into a single PNG payload.
pub fn composite_annotated_png(
    format: ImageFormat,
    bytes: &[u8],
    annotations: &[Annotation],
    palette: &TpPalette,
) -> Result<Vec<u8>, String> {
    if bytes.is_empty() {
        return Err("이미지 데이터가 비어 있어요".to_string());
    }

    let (base_rgba, natural_size) = if format == ImageFormat::Svg {
        let nat = safe_svg_dimensions(bytes)
            .map(|(w, h)| ViewerSize::new(w, h))
            .ok_or_else(|| "SVG 크기가 유효하지 않아요".to_string())?;
        let raster = rasterize_svg_preview(bytes)?;
        let decoded = decode_dynamic_image_with_orientation(ImageFormat::Png, &raster.png_bytes)?;
        (decoded.to_rgba8(), nat)
    } else {
        let decoded = decode_dynamic_image_with_orientation(format, bytes)?;
        let rgba = decoded.to_rgba8();
        let nat = ViewerSize::new(rgba.width() as f32, rgba.height() as f32);
        (rgba, nat)
    };

    let out_w = base_rgba.width();
    let out_h = base_rgba.height();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(out_w, out_h)
        .ok_or_else(|| "이미지 렌더 버퍼를 할당하지 못했어요".to_string())?;

    let (rgba_pixels, _) = base_rgba.as_raw().as_chunks::<4>();
    for (dst, src) in pixmap.pixels_mut().iter_mut().zip(rgba_pixels) {
        *dst = resvg::tiny_skia::ColorU8::from_rgba(src[0], src[1], src[2], src[3]).premultiply();
    }

    if !annotations.is_empty() {
        let overlay_svg = build_annotations_svg(annotations, natural_size, palette);
        let options = annotation_usvg_options();
        let tree = resvg::usvg::Tree::from_str(&overlay_svg, &options)
            .map_err(|err| format!("주석 레이어 생성 실패: {err}"))?;
        let sx = out_w as f32 / natural_size.width.max(1.0);
        let sy = out_h as f32 / natural_size.height.max(1.0);
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(sx, sy),
            &mut pixmap.as_mut(),
        );
    }

    pixmap
        .encode_png()
        .map_err(|err| format!("PNG 저장 실패: {err}"))
}

/// Compute initial fit scale inside the stage without upscaling small images past 1:1.
/// Mirrors `web/src/views/chat/imageViewerHelpers.ts:computeFitScale`.
pub fn compute_fit_scale(stage: ViewerSize, natural: ViewerSize, padding: f32) -> f32 {
    if !stage.is_valid() || !natural.is_valid() {
        return 1.0;
    }
    let avail_w = if stage.width > padding * 2.0 {
        stage.width - padding * 2.0
    } else {
        stage.width
    };
    let avail_h = if stage.height > padding * 2.0 {
        stage.height - padding * 2.0
    } else {
        stage.height
    };
    (avail_w / natural.width)
        .min(avail_h / natural.height)
        .clamp(0.05, 1.0)
}

pub fn min_scale_for(fit_scale: f32) -> f32 {
    let fit = if fit_scale.is_finite() && fit_scale > 0.0 {
        fit_scale
    } else {
        VIEWER_MIN_SCALE
    };
    VIEWER_MIN_SCALE.min(fit)
}

pub fn clamp_scale(scale: f32, fit_scale: f32) -> f32 {
    let min = min_scale_for(fit_scale);
    if !scale.is_finite() {
        return if fit_scale.is_finite() {
            fit_scale.clamp(min, VIEWER_MAX_SCALE)
        } else {
            1.0
        };
    }
    scale.clamp(min, VIEWER_MAX_SCALE)
}

pub fn step_zoom(current_scale: f32, direction: i32, fit_scale: f32) -> f32 {
    let next = if direction > 0 {
        current_scale * VIEWER_ZOOM_STEP
    } else {
        current_scale / VIEWER_ZOOM_STEP
    };
    clamp_scale(next, fit_scale)
}

/// Wheel zoom using GPUI scroll delta convention (positive `delta_y` = scroll up = zoom in).
pub fn wheel_zoom(current_scale: f32, gpui_delta_y: f32, fit_scale: f32) -> f32 {
    if gpui_delta_y == 0.0 || !gpui_delta_y.is_finite() {
        return current_scale;
    }
    let clamped = gpui_delta_y.clamp(-120.0, 120.0);
    clamp_scale(current_scale * (clamped * 0.0025).exp(), fit_scale)
}

/// Trackpad pinch zoom using GPUI `PinchEvent.delta` (positive = zoom in).
pub fn pinch_zoom(current_scale: f32, pinch_delta: f32, fit_scale: f32) -> f32 {
    if pinch_delta == 0.0 || !pinch_delta.is_finite() {
        return current_scale;
    }
    let factor = (1.0 + pinch_delta).clamp(0.1, 4.0);
    clamp_scale(current_scale * factor, fit_scale)
}

fn normalize_zero(v: f32) -> f32 {
    if v == 0.0 { 0.0 } else { v }
}

pub fn clamp_pan_offset(
    offset: ViewerPoint,
    stage: ViewerSize,
    natural: ViewerSize,
    scale: f32,
) -> ViewerPoint {
    let max_x = ((natural.width * scale - stage.width) / 2.0).max(0.0);
    let max_y = ((natural.height * scale - stage.height) / 2.0).max(0.0);
    ViewerPoint::new(
        normalize_zero(offset.x.clamp(-max_x, max_x)),
        normalize_zero(offset.y.clamp(-max_y, max_y)),
    )
}

pub fn can_pan_image(stage: ViewerSize, natural: Option<ViewerSize>, scale: f32) -> bool {
    let Some(nat) = natural else {
        return false;
    };
    if !stage.is_valid() || !nat.is_valid() || !scale.is_finite() {
        return false;
    }
    nat.width * scale > stage.width + 1.0 || nat.height * scale > stage.height + 1.0
}

pub fn zoom_around_point(
    offset: ViewerPoint,
    from_scale: f32,
    to_scale: f32,
    pointer_from_center: ViewerPoint,
    stage: ViewerSize,
    natural: ViewerSize,
) -> ViewerPoint {
    if !from_scale.is_finite() || from_scale <= 0.0 {
        return ViewerPoint::default();
    }
    let ratio = to_scale / from_scale;
    let next = ViewerPoint::new(
        pointer_from_center.x - (pointer_from_center.x - offset.x) * ratio,
        pointer_from_center.y - (pointer_from_center.y - offset.y) * ratio,
    );
    clamp_pan_offset(next, stage, natural, to_scale)
}

pub fn clamp_image_index(index: usize, count: usize) -> usize {
    if count == 0 {
        0
    } else {
        index.min(count - 1)
    }
}

pub fn step_image_index(index: usize, delta: isize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let next = index.saturating_add_signed(delta);
    clamp_image_index(next, count)
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_image_viewer_key_action(
    key: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
    platform: bool,
    is_macos: bool,
    image_count: usize,
    is_text_editing: bool,
) -> Option<ImageViewerKeyAction> {
    if is_text_editing {
        return (key == "escape").then_some(ImageViewerKeyAction::CancelTextDraft);
    }
    if key == "escape" {
        return Some(ImageViewerKeyAction::Close);
    }
    let primary = if is_macos { platform } else { ctrl };
    let other_mod = if is_macos { ctrl } else { platform };
    if primary && !other_mod && !alt && !shift && key.eq_ignore_ascii_case("c") {
        return Some(ImageViewerKeyAction::CopyImage);
    }
    if primary && !other_mod && !alt && !shift && key.eq_ignore_ascii_case("z") {
        return Some(ImageViewerKeyAction::Undo);
    }
    if primary || other_mod || alt {
        return None;
    }
    match key {
        "+" | "=" => Some(ImageViewerKeyAction::ZoomIn),
        "-" if !shift => Some(ImageViewerKeyAction::ZoomOut),
        "0" if !shift => Some(ImageViewerKeyAction::ZoomReset),
        "left" if !shift && image_count > 1 => Some(ImageViewerKeyAction::PrevImage),
        "right" if !shift && image_count > 1 => Some(ImageViewerKeyAction::NextImage),
        _ => None,
    }
}

fn gpui_to_image_format(format: ImageFormat) -> Option<image::ImageFormat> {
    match format {
        ImageFormat::Png => Some(image::ImageFormat::Png),
        ImageFormat::Jpeg => Some(image::ImageFormat::Jpeg),
        ImageFormat::Webp => Some(image::ImageFormat::WebP),
        ImageFormat::Gif => Some(image::ImageFormat::Gif),
        ImageFormat::Bmp => Some(image::ImageFormat::Bmp),
        ImageFormat::Tiff => Some(image::ImageFormat::Tiff),
        ImageFormat::Ico => Some(image::ImageFormat::Ico),
        ImageFormat::Pnm => Some(image::ImageFormat::Pnm),
        ImageFormat::Svg => None,
    }
}

fn orientation_swaps_dimensions(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

fn decode_dynamic_image_with_orientation(
    format: ImageFormat,
    bytes: &[u8],
) -> Result<DynamicImage, String> {
    let decode_with_orientation =
        |reader: ImageReader<Cursor<&[u8]>>| -> Result<DynamicImage, String> {
            let mut decoder = reader
                .into_decoder()
                .map_err(|err| format!("이미지 디코더 생성 실패: {err}"))?;
            let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
            let mut img = DynamicImage::from_decoder(decoder)
                .map_err(|err| format!("이미지 디코딩 실패: {err}"))?;
            img.apply_orientation(orientation);
            Ok(img)
        };

    if let Some(img_fmt) = gpui_to_image_format(format) {
        decode_with_orientation(ImageReader::with_format(Cursor::new(bytes), img_fmt)).or_else(
            |_| {
                let guessed = ImageReader::new(Cursor::new(bytes))
                    .with_guessed_format()
                    .map_err(|err| format!("이미지 포맷 판별 실패: {err}"))?;
                decode_with_orientation(guessed)
            },
        )
    } else {
        let guessed = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|err| format!("이미지 포맷 판별 실패: {err}"))?;
        decode_with_orientation(guessed)
    }
}

/// Read natural display dimensions `(width, height)` from image bytes without full decode.
/// Honors EXIF orientation when present.
pub fn image_dimensions_from_bytes(format: ImageFormat, bytes: &[u8]) -> Option<ViewerSize> {
    if bytes.is_empty() {
        return None;
    }
    if format == ImageFormat::Svg {
        let (w, h) = safe_svg_dimensions(bytes)?;
        return Some(ViewerSize::new(w, h));
    }

    let read_from_decoder = |mut decoder: Box<dyn image::ImageDecoder>| -> Option<ViewerSize> {
        let (mut w, mut h) = decoder.dimensions();
        if let Ok(orient) = decoder.orientation()
            && orientation_swaps_dimensions(orient)
        {
            std::mem::swap(&mut w, &mut h);
        }
        let vs = ViewerSize::new(w as f32, h as f32);
        vs.is_valid().then_some(vs)
    };

    if let Some(img_fmt) = gpui_to_image_format(format)
        && let Ok(decoder) = ImageReader::with_format(Cursor::new(bytes), img_fmt).into_decoder()
        && let Some(sz) = read_from_decoder(Box::new(decoder))
    {
        return Some(sz);
    }

    let guessed = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let decoder = guessed.into_decoder().ok()?;
    read_from_decoder(Box::new(decoder))
}

/// Convert image bytes to PNG bytes suitable for `ClipboardItem::new_image`.
/// PNG inputs with a valid signature pass through without re-encoding.
pub fn prepare_clipboard_image_png(format: ImageFormat, bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.is_empty() {
        return Err("이미지 데이터가 비어 있어요".to_string());
    }
    if format == ImageFormat::Png && bytes.starts_with(PNG_SIGNATURE) {
        return Ok(bytes.to_vec());
    }
    if format == ImageFormat::Svg {
        return rasterize_svg_preview(bytes).map(|r| r.png_bytes);
    }

    let decoded = decode_dynamic_image_with_orientation(format, bytes)?;
    let mut png_bytes = Vec::new();
    decoded
        .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .map_err(|err| format!("PNG 변환 실패: {err}"))?;
    Ok(png_bytes)
}

fn scroll_delta_to_gpui_y(delta: ScrollDelta, line_height: Pixels) -> f32 {
    match delta {
        ScrollDelta::Pixels(p) => f32::from(p.y),
        ScrollDelta::Lines(l) => {
            let step = f32::from(line_height).max(WHEEL_LINE_PX);
            l.y * step
        }
    }
}

fn paint_round_dot(window: &mut Window, center: Point<Pixels>, diameter: f32, color: Hsla) {
    let d = diameter.max(1.0);
    window.paint_quad(quad(
        Bounds::centered_at(center, size(px(d), px(d))),
        Corners::all(px(d / 2.0)),
        color,
        Edges::default(),
        transparent_black(),
        BorderStyle::Solid,
    ));
}

fn paint_pen_annotation(
    window: &mut Window,
    pen: &PenAnnotation,
    natural: ViewerSize,
    origin: ViewerPoint,
    scale_x: f32,
    scale_y: f32,
    palette: &TpPalette,
) {
    let Some(first) = pen.points.first() else {
        return;
    };
    let metrics = compute_annotation_metrics(pen.size, natural);
    let color = resolve_annotation_color(pen.color_id, palette);
    let stroke_w = (metrics.stroke_width * scale_x.min(scale_y)).max(1.0);
    let to_win = |p: ViewerPoint| point(px(origin.x + p.x * scale_x), px(origin.y + p.y * scale_y));

    if pen.points.len() == 1 {
        paint_round_dot(window, to_win(*first), stroke_w, color);
        return;
    }

    let mut builder = PathBuilder::stroke(px(stroke_w));
    builder.move_to(to_win(*first));
    if pen.points.len() == 2 {
        builder.line_to(to_win(pen.points[1]));
    } else {
        for i in 1..pen.points.len() - 1 {
            let curr = pen.points[i];
            let next = pen.points[i + 1];
            let mid = ViewerPoint::new((curr.x + next.x) / 2.0, (curr.y + next.y) / 2.0);
            builder.curve_to(to_win(mid), to_win(curr));
        }
        if let Some(last) = pen.points.last() {
            builder.line_to(to_win(*last));
        }
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
    paint_round_dot(window, to_win(*first), stroke_w, color);
    if let Some(last) = pen.points.last() {
        paint_round_dot(window, to_win(*last), stroke_w, color);
    }
}

fn paint_arrow_annotation(
    window: &mut Window,
    arrow: &ArrowAnnotation,
    natural: ViewerSize,
    origin: ViewerPoint,
    scale_x: f32,
    scale_y: f32,
    palette: &TpPalette,
) {
    let metrics = compute_annotation_metrics(arrow.size, natural);
    let geom = compute_arrow_geometry(arrow.from, arrow.to, metrics.arrow_head_length);
    if geom.length < metrics.min_arrow_length {
        return;
    }
    let color = resolve_annotation_color(arrow.color_id, palette);
    let stroke_w = (metrics.stroke_width * scale_x.min(scale_y)).max(1.0);
    let to_win = |p: ViewerPoint| point(px(origin.x + p.x * scale_x), px(origin.y + p.y * scale_y));

    let mut shaft = PathBuilder::stroke(px(stroke_w));
    shaft.move_to(to_win(arrow.from));
    shaft.line_to(to_win(geom.shaft_end));
    if let Ok(path) = shaft.build() {
        window.paint_path(path, color);
    }
    paint_round_dot(window, to_win(arrow.from), stroke_w, color);

    let mut head = PathBuilder::fill();
    head.add_polygon(
        &[
            to_win(arrow.to),
            to_win(geom.left_wing),
            to_win(geom.right_wing),
        ],
        true,
    );
    if let Ok(path) = head.build() {
        window.paint_path(path, color);
    }
}

fn render_committed_text_annotation(
    text: &TextAnnotation,
    natural: ViewerSize,
    effective_scale: f32,
    palette: &TpPalette,
) -> AnyElement {
    let metrics = compute_annotation_metrics(text.size, natural);
    let disp_pos = natural_to_display_point(ViewerPoint::new(text.x, text.y), effective_scale);
    let font_px = (metrics.font_size * effective_scale).max(6.0);
    let line_h_px = (metrics.line_height * effective_scale).max(8.0);
    let color = resolve_annotation_color(text.color_id, palette);
    let halo = resolve_annotation_text_halo(text.color_id, palette);
    let halo_offset = (font_px * 0.06).clamp(1.0, 2.5);

    let mut container = div()
        .absolute()
        .left(px(disp_pos.x))
        .top(px(disp_pos.y));

    for (line_idx, raw_line) in text.text.split('\n').enumerate() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let line_top = line_idx as f32 * line_h_px;
        let line_str = line.to_string();
        let mut row = div().absolute().left_0().top(px(line_top));
        for (dx, dy) in [
            (-halo_offset, 0.0),
            (halo_offset, 0.0),
            (0.0, -halo_offset),
            (0.0, halo_offset),
        ] {
            row = row.child(
                div()
                    .absolute()
                    .left(px(dx))
                    .top(px(dy))
                    .text_size(px(font_px))
                    .line_height(px(line_h_px))
                    .font_semibold()
                    .whitespace_nowrap()
                    .text_color(halo)
                    .child(line_str.clone()),
            );
        }
        row = row.child(
            div()
                .relative()
                .text_size(px(font_px))
                .line_height(px(line_h_px))
                .font_semibold()
                .whitespace_nowrap()
                .text_color(color)
                .child(line_str),
        );
        container = container.child(row);
    }

    container.into_any_element()
}

pub fn render_image_viewer_modal(
    modal: &ImageViewerModal,
    target: ImageViewerTarget,
    text_input: &Entity<TextareaState>,
    attach_disabled_reason: Option<&str>,
    palette: &TpPalette,
    window: &Window,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let total = modal.items.len();
    let idx = clamp_image_index(modal.index, total);
    let Some(entry) = modal.items.get(idx) else {
        return div().into_any_element();
    };
    let dl_name = entry.name.clone();
    let dl_bytes = entry.bytes.clone();
    let ctx_url = entry.url.clone();
    let ctx_name = entry.name.clone();
    let is_draft_editor = matches!(modal.apply_mode, ImageViewerApplyMode::ReplaceDraft { .. });

    let viewport = window.viewport_size();
    let viewport_size = ViewerSize::new(f32::from(viewport.width), f32::from(viewport.height));
    let stage_size = modal.effective_stage_size(viewport_size);
    let fit_scale = modal.fit_scale_for_stage(stage_size);
    let effective_scale = modal.effective_scale(fit_scale);
    let has_natural_size = entry.natural_size.is_some();
    let zoom_pct = (effective_scale * 100.0).round() as i32;
    let can_zoom_out = has_natural_size && effective_scale > min_scale_for(fit_scale) + 0.001;
    let can_zoom_in = has_natural_size && effective_scale < VIEWER_MAX_SCALE - 0.001;
    let is_manual = modal.mode == ViewerZoomMode::Manual;
    let can_pan = modal.can_pan(stage_size);
    let is_dragging = modal.drag.is_some();
    let stage_cursor = match modal.tool {
        AnnotationTool::Text => CursorStyle::IBeam,
        AnnotationTool::Pen | AnnotationTool::Arrow => CursorStyle::Crosshair,
        AnnotationTool::None => {
            if is_dragging {
                CursorStyle::ClosedHand
            } else if can_pan {
                CursorStyle::OpenHand
            } else {
                CursorStyle::Arrow
            }
        }
    };

    let (copy_icon, copy_label, is_copied, copy_error) = match &modal.copy_feedback {
        Some(ImageCopyFeedback::Copied { .. }) => (IconName::Check, "복사됨", true, None),
        Some(ImageCopyFeedback::Error(err)) => {
            (IconName::Copy, "복사 실패", false, Some(err.clone()))
        }
        None => (IconName::Copy, "사진 복사", false, None),
    };

    let clamped_offset = entry
        .natural_size
        .map(|nat| clamp_pan_offset(modal.offset, stage_size, nat, effective_scale))
        .unwrap_or_default();

    let stage_bounds_cell = modal.stage_bounds.clone();
    let stage_bounds_tracker = canvas(
        move |bounds, _, _| {
            stage_bounds_cell.set(Some(bounds));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0();

    let image_el: AnyElement = if let Some(nat) = entry.natural_size {
        let disp_w = (nat.width * effective_scale).max(1.0);
        let disp_h = (nat.height * effective_scale).max(1.0);
        let image_bounds_cell = modal.image_bounds.clone();
        let vector_annotations = modal.annotations.clone();
        let live_draft = modal.live_draft.clone();
        let paint_palette = *palette;

        let annotation_canvas = canvas(
            move |bounds, _, _| {
                image_bounds_cell.set(Some(bounds));
                bounds
            },
            move |bounds: Bounds<Pixels>, _, window, _| {
                let bw = f32::from(bounds.size.width);
                let bh = f32::from(bounds.size.height);
                if bw <= 0.0 || bh <= 0.0 || !nat.is_valid() {
                    return;
                }
                let origin = ViewerPoint::new(f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let sx = bw / nat.width;
                let sy = bh / nat.height;

                for item in &vector_annotations {
                    match item {
                        Annotation::Pen(pen) => {
                            paint_pen_annotation(window, pen, nat, origin, sx, sy, &paint_palette);
                        }
                        Annotation::Arrow(arrow) => {
                            paint_arrow_annotation(
                                window,
                                arrow,
                                nat,
                                origin,
                                sx,
                                sy,
                                &paint_palette,
                            );
                        }
                        Annotation::Text(_) => {}
                    }
                }
                if let Some(draft) = &live_draft {
                    match draft {
                        LiveAnnotationDraft::Pen(pen) => {
                            paint_pen_annotation(window, pen, nat, origin, sx, sy, &paint_palette);
                        }
                        LiveAnnotationDraft::Arrow(arrow) => {
                            paint_arrow_annotation(
                                window,
                                arrow,
                                nat,
                                origin,
                                sx,
                                sy,
                                &paint_palette,
                            );
                        }
                    }
                }
            },
        )
        .absolute()
        .inset_0();

        let committed_texts: Vec<AnyElement> = modal
            .annotations
            .iter()
            .filter_map(|item| match item {
                Annotation::Text(text) => Some(render_committed_text_annotation(
                    text,
                    nat,
                    effective_scale,
                    palette,
                )),
                _ => None,
            })
            .collect();

        let text_draft_overlay = modal.text_draft.as_ref().map(|draft| {
            let editor_pos = compute_text_editor_position(
                ViewerPoint::new(draft.x, draft.y),
                effective_scale,
                ViewerSize::new(disp_w, disp_h),
                stage_size,
                clamped_offset,
                ViewerSize::new(TEXT_EDITOR_MIN_WIDTH_PX, TEXT_EDITOR_ESTIMATED_HEIGHT_PX),
            );
            let active_color = resolve_annotation_color(modal.color_id, palette);

            v_flex()
                .id(("img-viewer-text-editor", draft.id))
                .absolute()
                .left(px(editor_pos.x))
                .top(px(editor_pos.y))
                .w(px(TEXT_EDITOR_MIN_WIDTH_PX))
                .gap_1()
                .rounded_lg()
                .border_2()
                .border_color(palette.primary)
                .bg(palette.surface)
                .p_1p5()
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(
                    div().w_full().text_color(active_color).child(
                        Textarea::new(text_input)
                            .w_full()
                            .min_h(px(40.0))
                            .max_h(px(120.0)),
                    ),
                )
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new("img-viewer-text-confirm")
                                        .primary()
                                        .small()
                                        .icon(AssetIconName::Check)
                                        .label("확인")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.commit_image_viewer_text_draft(target, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("img-viewer-text-cancel")
                                        .secondary()
                                        .small()
                                        .label("취소")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.cancel_image_viewer_text_draft(target, window, cx);
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .text_size(rems(0.65))
                                .text_color(palette.text_muted)
                                .whitespace_nowrap()
                                .child("Enter 확정 · Shift+Enter 줄바꿈"),
                        ),
                )
        });

        div()
            .relative()
            .left(px(clamped_offset.x))
            .top(px(clamped_offset.y))
            .flex_shrink_0()
            .w(px(disp_w))
            .h(px(disp_h))
            .child(
                div()
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .child(img(entry.image.clone()).size_full())
                    .child(annotation_canvas)
                    .children(committed_texts),
            )
            .when_some(text_draft_overlay, |el, editor| el.child(editor))
            .into_any_element()
    } else {
        modal.image_bounds.set(None);
        img(entry.image.clone())
            .max_w_full()
            .max_h_full()
            .object_fit(ObjectFit::Contain)
            .into_any_element()
    };

    let has_edits = modal.has_unsaved_edits();
    let can_undo = !modal.annotations.is_empty();
    let attach_disabled = attach_disabled_reason.is_some();
    let apply_label = modal.apply_mode.apply_label();
    let apply_icon = if apply_label == "적용" {
        AssetIconName::Check
    } else {
        AssetIconName::Paperclip
    };
    let undo_tooltip = if cfg!(target_os = "macos") {
        "실행 취소 (⌘Z)"
    } else {
        "실행 취소 (Ctrl+Z)"
    };
    let pending_action = modal.pending_action;
    let action_error = modal.action_error.clone();
    let disabled_reason_owned = attach_disabled_reason.map(str::to_string);

    let footer = v_flex()
        .flex_shrink_0()
        .gap_2()
        .border_t_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .px_4()
        .py_2p5()
        .when_some(pending_action, |col, pending| {
            let (prompt_msg, confirm_label) = match pending {
                PendingViewerAction::Close => (
                    "편집 중인 내용이 있어요. 저장하지 않고 닫을까요?",
                    "버리고 닫기",
                ),
                PendingViewerAction::SwitchIndex(_) => (
                    "편집 중인 내용이 있어요. 저장하지 않고 다른 이미지로 이동할까요?",
                    "버리고 이동",
                ),
            };
            col.child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.warning.s300)
                    .bg(palette.warning.s50)
                    .px_3()
                    .py_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.warning.s900)
                            .child(prompt_msg),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new("img-viewer-discard-cancel")
                                    .secondary()
                                    .small()
                                    .label("계속 편집")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.cancel_image_viewer_pending_action(target, cx);
                                    })),
                            )
                            .child(
                                Button::new("img-viewer-discard-confirm")
                                    .primary()
                                    .small()
                                    .label(confirm_label)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.confirm_image_viewer_discard(target, window, cx);
                                    })),
                            ),
                    ),
            )
        })
        .when_some(action_error, |col, err| {
            col.child(
                div()
                    .text_xs()
                    .text_color(palette.danger.s700)
                    .child(err),
            )
        })
        .child(
            h_flex()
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
                            h_flex().items_center().gap_1().children(
                                AnnotationTool::ALL.into_iter().enumerate().map(|(i, tool)| {
                                    let active = modal.tool == tool;
                                    let btn = Button::new(("img-viewer-tool", i))
                                        .small()
                                        .icon(tool.icon())
                                        .label(tool.label())
                                        .disabled(!has_natural_size && tool != AnnotationTool::None)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.select_image_viewer_tool(
                                                target, tool, window, cx,
                                            );
                                        }));
                                    if active {
                                        btn.primary()
                                    } else {
                                        btn.secondary()
                                    }
                                }),
                            ),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .rounded_lg()
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.grey.s50)
                                .px_2()
                                .py_1()
                                .children(AnnotationColorId::ALL.into_iter().enumerate().map(
                                    |(i, color_id)| {
                                        let active = modal.color_id == color_id;
                                        let color_label = color_id.label();
                                        let swatch_color =
                                            resolve_annotation_color(color_id, palette);
                                        div()
                                            .id(("img-viewer-color", i))
                                            .cursor_pointer()
                                            .w(px(20.0))
                                            .h(px(20.0))
                                            .rounded_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(color_label).build(window, cx)
                                            })
                                            .when(active, |el| {
                                                el.border_2().border_color(palette.primary)
                                            })
                                            .when(!active, |el| {
                                                el.border_1().border_color(palette.grey.s300)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.set_image_viewer_color(target, color_id, cx);
                                            }))
                                            .child(
                                                div()
                                                    .w(px(14.0))
                                                    .h(px(14.0))
                                                    .rounded_full()
                                                    .bg(swatch_color),
                                            )
                                    },
                                )),
                        )
                        .child(
                            h_flex().items_center().gap_1().children(
                                AnnotationSize::ALL.into_iter().enumerate().map(|(i, sz)| {
                                    let active = modal.stroke_size == sz;
                                    let btn = Button::new(("img-viewer-size", i))
                                        .small()
                                        .label(sz.label())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_image_viewer_stroke_size(target, sz, cx);
                                        }));
                                    if active {
                                        btn.primary()
                                    } else {
                                        btn.secondary()
                                    }
                                }),
                            ),
                        ),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .child(
                            Button::new("img-viewer-undo")
                                .secondary()
                                .small()
                                .icon(AssetIconName::Undo)
                                .label("실행 취소")
                                .tooltip(undo_tooltip)
                                .disabled(!can_undo)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.undo_image_viewer_annotation(target, cx);
                                })),
                        )
                        .child(
                            Button::new("img-viewer-clear")
                                .secondary()
                                .small()
                                .icon(AssetIconName::Trash)
                                .label("초기화")
                                .tooltip("전체 지우기")
                                .disabled(!has_edits)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.clear_image_viewer_annotations(target, window, cx);
                                })),
                        )
                        .child({
                            let btn = Button::new("img-viewer-apply")
                                .primary()
                                .small()
                                .icon(apply_icon)
                                .label(apply_label)
                                .disabled(!has_edits || attach_disabled || !has_natural_size)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.apply_image_viewer_annotations(target, window, cx);
                                }));
                            if let Some(reason) = disabled_reason_owned.as_deref() {
                                btn.tooltip(reason.to_string())
                            } else {
                                btn
                            }
                        }),
                ),
        )
        .when_some(disabled_reason_owned, |col, reason| {
            col.child(
                div()
                    .text_xs()
                    .text_color(palette.text_muted)
                    .child(reason),
            )
        });

    let card = v_flex()
        .id("chat-image-viewer-card")
        .size_full()
        .max_w(px(MODAL_MAX_WIDTH_PX))
        .max_h(px(MODAL_MAX_HEIGHT_PX))
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .shadow_xl()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            h_flex()
                .flex_shrink_0()
                .justify_between()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(palette.border)
                .px_4()
                .py_2p5()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .truncate()
                                .child(entry.name.clone()),
                        )
                        .when(total > 1, |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(palette.text_muted)
                                    .child(format!("{} / {}", idx + 1, total)),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .when(total > 1, |row| {
                            row.child(
                                Button::new("img-viewer-prev")
                                    .secondary()
                                    .small()
                                    .label("이전")
                                    .tooltip("이전 이미지 (←)")
                                    .disabled(idx == 0)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.request_step_image_viewer_index(
                                            target, -1, window, cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("img-viewer-next")
                                    .secondary()
                                    .small()
                                    .label("다음")
                                    .tooltip("다음 이미지 (→)")
                                    .disabled(idx + 1 >= total)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.request_step_image_viewer_index(target, 1, window, cx);
                                    })),
                            )
                        })
                        .child(
                            Button::new("img-viewer-zoom-out")
                                .secondary()
                                .small()
                                .label("-")
                                .tooltip("축소 (-)")
                                .disabled(!can_zoom_out)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.zoom_image_viewer_step(target, -1, window, cx);
                                })),
                        )
                        .child(
                            Button::new("img-viewer-zoom-pct")
                                .ghost()
                                .small()
                                .label(format!("{zoom_pct}%"))
                                .tooltip("화면 맞춤 (0)")
                                .disabled(!is_manual)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.reset_image_viewer_zoom(target, cx);
                                })),
                        )
                        .child(
                            Button::new("img-viewer-zoom-in")
                                .secondary()
                                .small()
                                .label("+")
                                .tooltip("확대 (+)")
                                .disabled(!can_zoom_in)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.zoom_image_viewer_step(target, 1, window, cx);
                                })),
                        )
                        .child(
                            Button::new("img-viewer-zoom-fit")
                                .secondary()
                                .small()
                                .label("맞춤")
                                .tooltip("화면 맞춤 (0)")
                                .disabled(!is_manual)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.reset_image_viewer_zoom(target, cx);
                                })),
                        )
                        .child(
                            Button::new("img-viewer-copy")
                                .secondary()
                                .small()
                                .icon(copy_icon)
                                .label(copy_label)
                                .tooltip(if cfg!(target_os = "macos") {
                                    "사진 복사 (⌘C)"
                                } else {
                                    "사진 복사 (Ctrl+C)"
                                })
                                .when(is_copied, |btn| btn.text_color(palette.success.s700))
                                .when(copy_error.is_some(), |btn| {
                                    btn.text_color(palette.danger.s700)
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy_image_viewer_current(target, cx);
                                })),
                        )
                        .when(!is_draft_editor, |row| {
                            row.child(
                                Button::new("img-viewer-download")
                                    .secondary()
                                    .small()
                                    .label("다운로드")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.save_bytes_with_prompt(
                                            target,
                                            dl_name.clone(),
                                            dl_bytes.clone(),
                                            cx,
                                        );
                                    })),
                            )
                        })
                        .child(
                            Button::new("img-viewer-close")
                                .ghost()
                                .small()
                                .icon(IconName::Close)
                                .tooltip("닫기 (Esc)")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.request_close_image_viewer(target, window, cx);
                                })),
                        ),
                ),
        )
        .when_some(copy_error, |col, err| {
            col.child(
                div()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(palette.danger.s200)
                    .bg(palette.danger.s50)
                    .px_4()
                    .py_1p5()
                    .text_xs()
                    .text_color(palette.danger.s700)
                    .child(format!("사진 복사에 실패했어요: {err}")),
            )
        })
        .child(
            div()
                .id("chat-image-viewer-stage")
                .relative()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.background)
                .overflow_hidden()
                .cursor(stage_cursor)
                .on_scroll(cx.listener(move |this, ev: &ScrollEvent, window, cx| {
                    let dy = scroll_delta_to_gpui_y(ev.delta, window.line_height());
                    let pos = ViewerPoint::new(f32::from(ev.position.x), f32::from(ev.position.y));
                    this.zoom_image_viewer_wheel(target, dy, pos, window, cx);
                    cx.stop_propagation();
                }))
                .on_pinch(cx.listener(move |this, ev: &PinchEvent, window, cx| {
                    let pos = ViewerPoint::new(f32::from(ev.position.x), f32::from(ev.position.y));
                    this.zoom_image_viewer_pinch(target, ev.delta, pos, window, cx);
                    cx.stop_propagation();
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        let pos =
                            ViewerPoint::new(f32::from(ev.position.x), f32::from(ev.position.y));
                        this.handle_image_viewer_stage_mouse_down(
                            target,
                            pos,
                            ev.click_count,
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
                .when(!is_draft_editor, |stage| {
                    stage.on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            this.open_context_menu(
                                ev.position,
                                build_image_attachment_menu_items(&ctx_url, &ctx_name, true, true),
                                window,
                                cx,
                            );
                            cx.stop_propagation();
                        }),
                    )
                })
                .child(stage_bounds_tracker)
                .child(image_el),
        )
        .child(footer);

    div()
        .id("chat-image-viewer-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p_5()
        .bg(hsla(0.0, 0.0, 0.0, 0.65))
        .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, window, cx| {
            let pos = ViewerPoint::new(f32::from(ev.position.x), f32::from(ev.position.y));
            if ev.pressed_button != Some(MouseButton::Left) {
                this.end_image_viewer_pointer(target, None, true, window, cx);
                return;
            }
            this.move_image_viewer_pointer(target, pos, window, cx);
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseUpEvent, window, cx| {
                let pos = ViewerPoint::new(f32::from(ev.position.x), f32::from(ev.position.y));
                this.end_image_viewer_pointer(target, Some(pos), true, window, cx);
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseUpEvent, window, cx| {
                let pos = ViewerPoint::new(f32::from(ev.position.x), f32::from(ev.position.y));
                this.end_image_viewer_pointer(target, Some(pos), true, window, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                let busy_pointer = this
                    .image_viewer_ref(target)
                    .is_some_and(|v| v.drag.is_some() || v.live_draft.is_some());
                if !busy_pointer {
                    this.request_close_image_viewer(target, window, cx);
                }
            }),
        )
        .child(card)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{dark_palette, light_palette};
    use image::{ImageBuffer, Rgba};

    fn make_entry(name: &str, format: ImageFormat, bytes: Vec<u8>) -> ImageViewerEntry {
        let image = Arc::new(Image::from_bytes(format, bytes.clone()));
        ImageViewerEntry::new(format!("/attachments/{name}"), name.to_string(), image, bytes)
    }

    fn encode_test_image(w: u32, h: u32, fmt: image::ImageFormat) -> Vec<u8> {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_fn(w, h, |x, y| Rgba([(x % 255) as u8, (y % 255) as u8, 128, 255]));
        let dyn_img = if fmt == image::ImageFormat::Jpeg {
            DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(img).to_rgb8())
        } else {
            DynamicImage::ImageRgba8(img)
        };
        let mut buf = Vec::new();
        dyn_img
            .write_to(&mut Cursor::new(&mut buf), fmt)
            .expect("encode test image");
        buf
    }

    fn encode_solid_png(w: u32, h: u32, pixel: [u8; 4]) -> Vec<u8> {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_pixel(w, h, Rgba(pixel));
        let mut buf = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png)
            .expect("encode solid png");
        buf
    }

    #[test]
    fn compute_fit_scale_handles_large_small_and_degenerate_sizes() {
        let stage = ViewerSize::new(1000.0, 800.0);
        let fit = compute_fit_scale(stage, ViewerSize::new(2000.0, 1000.0), 24.0);
        assert!((fit - 952.0 / 2000.0).abs() < 1e-4);

        assert_eq!(
            compute_fit_scale(stage, ViewerSize::new(300.0, 200.0), 24.0),
            1.0
        );
        assert_eq!(
            compute_fit_scale(ViewerSize::new(0.0, 500.0), ViewerSize::new(100.0, 100.0), 24.0),
            1.0
        );
        assert_eq!(
            compute_fit_scale(stage, ViewerSize::new(0.0, 100.0), 24.0),
            1.0
        );
        let tiny_fit = compute_fit_scale(
            ViewerSize::new(40.0, 40.0),
            ViewerSize::new(80.0, 80.0),
            24.0,
        );
        assert!((tiny_fit - 0.5).abs() < 1e-4);
        assert_eq!(
            compute_fit_scale(stage, ViewerSize::new(50_000.0, 50_000.0), 24.0),
            0.05
        );
    }

    #[test]
    fn scale_clamping_and_step_wheel_pinch_zoom() {
        assert_eq!(min_scale_for(0.5), VIEWER_MIN_SCALE);
        assert_eq!(min_scale_for(0.06), 0.06);

        assert_eq!(clamp_scale(0.01, 0.5), VIEWER_MIN_SCALE);
        assert_eq!(clamp_scale(0.01, 0.05), 0.05);
        assert_eq!(clamp_scale(20.0, 0.5), VIEWER_MAX_SCALE);
        assert_eq!(clamp_scale(f32::NAN, 0.5), 0.5);

        assert!((step_zoom(1.0, 1, 0.5) - 1.25).abs() < 1e-4);
        assert!((step_zoom(1.0, -1, 0.5) - 0.8).abs() < 1e-4);
        assert_eq!(step_zoom(7.5, 1, 0.5), VIEWER_MAX_SCALE);
        assert_eq!(step_zoom(0.11, -1, 0.5), VIEWER_MIN_SCALE);

        assert!(wheel_zoom(1.0, 80.0, 0.5) > 1.0);
        assert!(wheel_zoom(1.0, -80.0, 0.5) < 1.0);
        assert_eq!(wheel_zoom(1.5, 0.0, 0.5), 1.5);
        assert_eq!(wheel_zoom(1.0, 5000.0, 0.5), wheel_zoom(1.0, 120.0, 0.5));

        assert!(pinch_zoom(1.0, 0.25, 0.5) > 1.2);
        assert!(pinch_zoom(1.0, -0.2, 0.5) < 0.9);
        assert_eq!(pinch_zoom(1.0, -5.0, 0.5), VIEWER_MIN_SCALE);
        assert_eq!(pinch_zoom(1.0, 0.0, 0.5), 1.0);
    }

    #[test]
    fn pan_clamping_and_zoom_around_point() {
        let stage = ViewerSize::new(800.0, 600.0);
        let natural = ViewerSize::new(1000.0, 800.0);

        assert!(!can_pan_image(stage, Some(natural), 0.5));
        assert!(!can_pan_image(stage, None, 2.0));
        assert!(can_pan_image(stage, Some(natural), 1.0));

        let fitted = clamp_pan_offset(ViewerPoint::new(100.0, -100.0), stage, natural, 0.5);
        assert_eq!(fitted, ViewerPoint::new(0.0, 0.0));
        assert!(!fitted.x.is_sign_negative());

        let clamped = clamp_pan_offset(ViewerPoint::new(900.0, -700.0), stage, natural, 2.0);
        assert_eq!(clamped, ViewerPoint::new(600.0, -500.0));

        let shifted = zoom_around_point(
            ViewerPoint::new(0.0, 0.0),
            1.0,
            2.0,
            ViewerPoint::new(150.0, -100.0),
            stage,
            natural,
        );
        assert_eq!(shifted, ViewerPoint::new(-150.0, 100.0));
    }

    #[test]
    fn window_and_natural_coordinate_transforms_round_trip_across_zoom_and_pan() {
        let natural = ViewerSize::new(1200.0, 800.0);

        // 0.5x zoomed-out rect (600x400) at (100, 50)
        assert_eq!(
            window_to_natural_point(
                ViewerPoint::new(400.0, 250.0),
                ViewerRect::new(100.0, 50.0, 600.0, 400.0),
                natural,
            ),
            ViewerPoint::new(600.0, 400.0)
        );

        // 2x zoomed-in & panned rect (2400x1600) at (-300, -200)
        assert_eq!(
            window_to_natural_point(
                ViewerPoint::new(900.0, 600.0),
                ViewerRect::new(-300.0, -200.0, 2400.0, 1600.0),
                natural,
            ),
            ViewerPoint::new(600.0, 400.0)
        );

        // Out-of-bounds clamping and invalid rect guard
        assert_eq!(
            window_to_natural_point(
                ViewerPoint::new(-50.0, 9999.0),
                ViewerRect::new(0.0, 0.0, 600.0, 400.0),
                natural,
            ),
            ViewerPoint::new(0.0, 800.0)
        );
        assert_eq!(
            window_to_natural_point(
                ViewerPoint::new(50.0, 50.0),
                ViewerRect::new(0.0, 0.0, 0.0, 400.0),
                natural,
            ),
            ViewerPoint::default()
        );

        // Full stage -> displayed image rect -> window -> natural -> display round-trip
        let stage_origin = ViewerPoint::new(40.0, 80.0);
        let stage_size = ViewerSize::new(800.0, 600.0);
        for (scale, offset) in [
            (0.5_f32, ViewerPoint::new(0.0, 0.0)),
            (1.0, ViewerPoint::new(120.0, -50.0)),
            (2.5, ViewerPoint::new(-400.0, 250.0)),
        ] {
            let rect =
                compute_displayed_image_rect(stage_origin, stage_size, natural, scale, offset);
            let sample = ViewerPoint::new(345.0, 612.0);
            let disp = natural_to_display_point(sample, scale);
            let win_pt = ViewerPoint::new(rect.left + disp.x, rect.top + disp.y);
            let recovered = window_to_natural_point(win_pt, rect, natural);
            assert!((recovered.x - sample.x).abs() < 1e-3);
            assert!((recovered.y - sample.y).abs() < 1e-3);
        }
    }

    #[test]
    fn annotation_metrics_arrow_geometry_and_file_name_match_web_rules() {
        let small = compute_annotation_metrics(AnnotationSize::Medium, ViewerSize::new(400.0, 300.0));
        let medium =
            compute_annotation_metrics(AnnotationSize::Medium, ViewerSize::new(1000.0, 800.0));
        let large =
            compute_annotation_metrics(AnnotationSize::Medium, ViewerSize::new(4000.0, 3000.0));
        assert!(small.stroke_width < medium.stroke_width);
        assert!(medium.stroke_width < large.stroke_width);
        assert!(small.font_size < medium.font_size);
        assert!(medium.font_size < large.font_size);

        let thin = compute_annotation_metrics(AnnotationSize::Thin, ViewerSize::new(1000.0, 1000.0));
        let thick =
            compute_annotation_metrics(AnnotationSize::Thick, ViewerSize::new(1000.0, 1000.0));
        assert!(thin.stroke_width < medium.stroke_width && medium.stroke_width < thick.stroke_width);
        assert!(
            thin.arrow_head_length < medium.arrow_head_length
                && medium.arrow_head_length < thick.arrow_head_length
        );

        let long_arrow =
            compute_arrow_geometry(ViewerPoint::new(0.0, 0.0), ViewerPoint::new(100.0, 0.0), 22.0);
        assert!((long_arrow.length - 100.0).abs() < 1e-3);
        assert!(long_arrow.shaft_end.x < 100.0 && long_arrow.shaft_end.x > 70.0);
        assert!(long_arrow.left_wing.y.abs() > 0.0);
        assert!((long_arrow.left_wing.y + long_arrow.right_wing.y).abs() < 1e-3);

        let short_arrow =
            compute_arrow_geometry(ViewerPoint::new(0.0, 0.0), ViewerPoint::new(20.0, 0.0), 22.0);
        assert!((short_arrow.shaft_end.x - 13.25).abs() < 1e-3);

        let zero_arrow = compute_arrow_geometry(
            ViewerPoint::new(10.0, 20.0),
            ViewerPoint::new(10.0, 20.0),
            22.0,
        );
        assert_eq!(zero_arrow.length, 0.0);

        assert_eq!(annotated_file_name("screenshot.png"), "screenshot-annotated.png");
        assert_eq!(annotated_file_name("PHOTO.JPG"), "PHOTO-annotated.png");
        assert_eq!(
            annotated_file_name("archive.tar.webp"),
            "archive.tar-annotated.png"
        );
        assert_eq!(annotated_file_name("clipboard"), "clipboard-annotated.png");
        assert_eq!(annotated_file_name("/tmp/path/shot.jpeg"), "shot-annotated.png");
        assert_eq!(
            annotated_file_name(r"C:\shots\capture.png"),
            "capture-annotated.png"
        );
        assert_eq!(
            annotated_file_name("shot-annotated.png"),
            "shot-annotated.png"
        );
        assert_eq!(annotated_file_name(".png"), "image-annotated.png");
        assert_eq!(annotated_file_name(""), "image-annotated.png");
    }

    #[test]
    fn annotation_state_handles_pen_arrow_text_undo_clear_and_unsaved_guards() {
        let png = encode_test_image(1000, 800, image::ImageFormat::Png);
        let stage = ViewerSize::new(600.0, 400.0);
        let mut modal = ImageViewerModal::new(
            vec![
                make_entry("a.png", ImageFormat::Png, png.clone()),
                make_entry("b.png", ImageFormat::Png, png),
            ],
            0,
        );

        assert!(!modal.has_unsaved_edits());
        assert_eq!(modal.tool, AnnotationTool::None);

        // Pen tool disables pan and records smoothed points (skipping sub-1.5px jitter).
        modal.select_tool(AnnotationTool::Pen);
        assert!(!modal.can_pan(stage));
        assert!(modal.begin_stroke(ViewerPoint::new(100.0, 100.0)));
        assert!(!modal.move_stroke(ViewerPoint::new(100.5, 100.5)));
        assert!(modal.move_stroke(ViewerPoint::new(150.0, 120.0)));
        assert!(modal.finish_stroke(Some(ViewerPoint::new(200.0, 180.0)), true));
        assert_eq!(modal.annotations.len(), 1);
        assert!(modal.has_unsaved_edits());

        // Short arrow below min_arrow_length is discarded; valid arrow is committed.
        modal.select_tool(AnnotationTool::Arrow);
        modal.set_color(AnnotationColorId::Blue);
        modal.set_stroke_size(AnnotationSize::Thick);
        assert!(modal.begin_stroke(ViewerPoint::new(200.0, 200.0)));
        assert!(modal.finish_stroke(Some(ViewerPoint::new(202.0, 202.0)), true));
        assert_eq!(modal.annotations.len(), 1);

        assert!(modal.begin_stroke(ViewerPoint::new(200.0, 200.0)));
        assert!(modal.move_stroke(ViewerPoint::new(400.0, 300.0)));
        assert!(modal.finish_stroke(Some(ViewerPoint::new(420.0, 310.0)), true));
        assert_eq!(modal.annotations.len(), 2);

        // Text draft commits when switching tools; trailing spaces stripped.
        modal.select_tool(AnnotationTool::Text);
        assert!(modal.begin_text_draft(ViewerPoint::new(995.0, 795.0)).is_some());
        let draft = modal.text_draft.as_ref().expect("text draft created");
        assert!(draft.x < 995.0 && draft.y < 795.0);
        assert!(modal.update_text_draft("메모 1\n메모 2   ".to_string()));
        assert!(modal.has_text_draft_content());

        // Switching tool auto-commits active text draft.
        modal.select_tool(AnnotationTool::None);
        assert!(modal.text_draft.is_none());
        assert_eq!(modal.annotations.len(), 3);
        assert!(matches!(
            modal.annotations.last(),
            Some(Annotation::Text(t)) if t.text == "메모 1\n메모 2"
        ));

        // Unsaved edits guard close & switch.
        assert!(!modal.request_close());
        assert_eq!(modal.pending_action, Some(PendingViewerAction::Close));
        assert!(modal.cancel_pending_action());
        assert!(modal.pending_action.is_none());

        assert!(modal.request_step_index(1));
        assert_eq!(modal.index, 0);
        assert_eq!(
            modal.pending_action,
            Some(PendingViewerAction::SwitchIndex(1))
        );

        // Undo removes last annotation and clears pending banner.
        assert!(modal.undo_last());
        assert_eq!(modal.annotations.len(), 2);
        assert!(modal.pending_action.is_none());

        // Confirm discard switches image and clears all annotations.
        assert!(modal.request_step_index(1));
        assert_eq!(
            modal.confirm_discard_pending(),
            Some(PendingViewerAction::SwitchIndex(1))
        );
        assert_eq!(modal.index, 1);
        assert!(modal.annotations.is_empty());
        assert!(!modal.has_unsaved_edits());

        // Clean modal closes immediately.
        assert!(modal.request_close());

        // Pending discard banner clears when the only uncommitted text draft is cancelled or emptied.
        modal.select_tool(AnnotationTool::Text);
        assert!(modal.begin_text_draft(ViewerPoint::new(100.0, 100.0)).is_some());
        assert!(modal.update_text_draft("unsaved draft".to_string()));
        assert!(!modal.request_close());
        assert_eq!(modal.pending_action, Some(PendingViewerAction::Close));
        assert!(modal.update_text_draft("   ".to_string()));
        assert!(modal.pending_action.is_none());

        assert!(modal.update_text_draft("again".to_string()));
        assert!(!modal.request_close());
        assert_eq!(modal.pending_action, Some(PendingViewerAction::Close));
        assert!(modal.cancel_text_draft());
        assert!(modal.pending_action.is_none());
    }

    #[test]
    fn text_editor_position_stays_inside_visible_stage_when_zoomed_in() {
        let stage = ViewerSize::new(600.0, 400.0);
        let disp = ViewerSize::new(2400.0, 1600.0);
        let editor = ViewerSize::new(240.0, 108.0);
        // At 2x zoom with zero offset, visible image window is x in [900..1500], y in [600..1000].
        let pos = compute_text_editor_position(
            ViewerPoint::new(740.0, 490.0), // display (1480, 980) near bottom-right of visible stage
            2.0,
            disp,
            stage,
            ViewerPoint::default(),
            editor,
        );
        assert!(pos.x >= 900.0 && pos.x + editor.width <= 1500.0);
        assert!(pos.y >= 600.0 && pos.y + editor.height <= 1000.0);
    }

    #[test]
    fn composite_annotated_png_strips_xml_control_chars_and_crlf() {
        let palette = light_palette();
        let base_png = encode_solid_png(300, 200, [255, 255, 255, 255]);
        let out = composite_annotated_png(
            ImageFormat::Png,
            &base_png,
            &[Annotation::Text(TextAnnotation {
                color_id: AnnotationColorId::Black,
                size: AnnotationSize::Medium,
                x: 20.0,
                y: 20.0,
                text: "\x1b[31mANSI\x00\r\nline2 & <tag>".to_string(),
            })],
            &palette,
        )
        .expect("control chars and CRLF should be sanitized cleanly");
        assert!(out.starts_with(PNG_SIGNATURE));
    }

    #[test]
    fn composite_annotated_png_renders_pen_arrow_and_text_onto_raster_and_svg() {
        let palette = light_palette();
        let base_png = encode_solid_png(400, 300, [255, 255, 255, 255]);
        let annotations = vec![
            Annotation::Pen(PenAnnotation {
                color_id: AnnotationColorId::Red,
                size: AnnotationSize::Thick,
                points: vec![
                    ViewerPoint::new(20.0, 30.0),
                    ViewerPoint::new(120.0, 30.0),
                    ViewerPoint::new(200.0, 30.0),
                ],
            }),
            Annotation::Arrow(ArrowAnnotation {
                color_id: AnnotationColorId::Blue,
                size: AnnotationSize::Thick,
                from: ViewerPoint::new(40.0, 120.0),
                to: ViewerPoint::new(260.0, 120.0),
            }),
            Annotation::Text(TextAnnotation {
                color_id: AnnotationColorId::Green,
                size: AnnotationSize::Medium,
                x: 40.0,
                y: 180.0,
                text: "HELLO\nWORLD".to_string(),
            }),
        ];

        let out_png =
            composite_annotated_png(ImageFormat::Png, &base_png, &annotations, &palette)
                .expect("composite png ok");
        assert!(out_png.starts_with(PNG_SIGNATURE));
        assert_eq!(
            image_dimensions_from_bytes(ImageFormat::Png, &out_png),
            Some(ViewerSize::new(400.0, 300.0))
        );

        let decoded = image::load_from_memory(&out_png)
            .expect("decode output png")
            .to_rgba8();

        // Pen line at y=30 should paint reddish pixels (R > G and R > B).
        let pen_px = decoded.get_pixel(100, 30);
        assert!(
            pen_px[0] > 150 && pen_px[0] > pen_px[1] + 50,
            "expected red pen pixel at (100,30), got {pen_px:?}"
        );

        // Arrow shaft at (140, 120) should paint bluish pixels (B > R).
        let arrow_px = decoded.get_pixel(140, 120);
        assert!(
            arrow_px[2] > 140 && arrow_px[2] > arrow_px[0] + 50,
            "expected blue arrow pixel at (140,120), got {arrow_px:?}"
        );

        // Text region (40..220, 180..260) should contain non-white painted glyph pixels.
        let mut text_painted = 0usize;
        for y in 180..260 {
            for x in 40..220 {
                let p = decoded.get_pixel(x, y);
                if p[0] < 240 || p[1] < 240 || p[2] < 240 {
                    text_painted += 1;
                }
            }
        }
        assert!(
            text_painted > 20,
            "expected painted text pixels in text region, got {text_painted}"
        );

        // Unannotated corner remains pure white.
        assert_eq!(decoded.get_pixel(390, 290).0, [255, 255, 255, 255]);

        // SVG source also composites with HiDPI scaling and dark palette cleanly.
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100" fill="#ffffff"/></svg>"##;
        let svg_out = composite_annotated_png(
            ImageFormat::Svg,
            svg,
            &[Annotation::Pen(PenAnnotation {
                color_id: AnnotationColorId::Red,
                size: AnnotationSize::Thick,
                points: vec![ViewerPoint::new(10.0, 50.0), ViewerPoint::new(190.0, 50.0)],
            })],
            &dark_palette(),
        )
        .expect("svg composite ok");
        assert!(svg_out.starts_with(PNG_SIGNATURE));
        let svg_decoded = image::load_from_memory(&svg_out)
            .expect("decode svg composite")
            .to_rgba8();
        assert_eq!((svg_decoded.width(), svg_decoded.height()), (400, 200));
        // Scaled center (200, 100) corresponds to natural (100, 50) -> painted red.
        let svg_pen_px = svg_decoded.get_pixel(200, 100);
        assert!(svg_pen_px[0] > svg_pen_px[1] + 40, "got {svg_pen_px:?}");

        // Invalid/empty bytes return error.
        assert!(composite_annotated_png(ImageFormat::Png, &[], &annotations, &palette).is_err());
        assert!(
            composite_annotated_png(ImageFormat::Png, b"corrupt", &annotations, &palette).is_err()
        );
    }

    #[test]
    fn zooming_mid_drag_reanchors_start_pointer_and_reopen_uses_unique_copy_generations() {
        let png = encode_test_image(1600, 1200, image::ImageFormat::Png);
        let stage = ViewerSize::new(600.0, 400.0);
        let mut modal1 = ImageViewerModal::new(
            vec![make_entry("a.png", ImageFormat::Png, png.clone())],
            0,
        );
        let gen1 = modal1.mark_copied();
        let mut modal2 =
            ImageViewerModal::new(vec![make_entry("a.png", ImageFormat::Png, png)], 0);
        let gen2 = modal2.mark_copied();
        assert_ne!(gen1, gen2);
        assert!(!modal2.clear_copy_if_generation(gen1));

        assert!(modal2.zoom_step(1, stage));
        assert!(modal2.zoom_step(1, stage));
        assert!(modal2.zoom_step(1, stage));
        assert!(modal2.begin_drag(ViewerPoint::new(100.0, 100.0), stage));
        modal2.move_drag(ViewerPoint::new(150.0, 120.0), stage);
        let offset_before_zoom = modal2.offset;
        assert!(modal2.zoom_to_scale_around(
            2.5,
            ViewerPoint::new(160.0, 130.0),
            ViewerPoint::new(10.0, 10.0),
            stage,
        ));
        let offset_after_zoom = modal2.offset;
        assert_ne!(offset_after_zoom, offset_before_zoom);
        let drag = modal2.drag.expect("drag preserved");
        assert_eq!(drag.start_pointer, ViewerPoint::new(160.0, 130.0));
        assert_eq!(drag.start_offset, offset_after_zoom);
    }

    #[test]
    fn image_index_helpers_clamp_without_wrapping() {
        assert_eq!(clamp_image_index(0, 0), 0);
        assert_eq!(clamp_image_index(5, 3), 2);
        assert_eq!(step_image_index(0, -1, 3), 0);
        assert_eq!(step_image_index(0, 1, 3), 1);
        assert_eq!(step_image_index(2, 1, 3), 2);
        assert_eq!(step_image_index(2, -1, 3), 1);
        assert_eq!(step_image_index(0, 1, 0), 0);
    }

    #[test]
    fn modal_resets_view_and_copy_feedback_on_image_switch_and_guards_stale_clear() {
        let png = encode_test_image(1200, 800, image::ImageFormat::Png);
        let stage = ViewerSize::new(600.0, 400.0);
        let mut modal = ImageViewerModal::new(
            vec![
                make_entry("a.png", ImageFormat::Png, png.clone()),
                make_entry("b.png", ImageFormat::Png, png),
            ],
            0,
        );
        assert_eq!(modal.mode, ViewerZoomMode::Fit);
        assert!(modal.zoom_step(1, stage));
        assert!(modal.zoom_step(1, stage));
        assert!(modal.zoom_step(1, stage));
        assert_eq!(modal.mode, ViewerZoomMode::Manual);
        assert!(modal.begin_drag(ViewerPoint::new(100.0, 100.0), stage));
        modal.move_drag(ViewerPoint::new(180.0, 130.0), stage);
        assert_ne!(modal.offset, ViewerPoint::default());

        let gen1 = modal.mark_copied();
        assert!(matches!(
            modal.copy_feedback,
            Some(ImageCopyFeedback::Copied { generation }) if generation == gen1
        ));
        let gen2 = modal.mark_copied();
        assert!(!modal.clear_copy_if_generation(gen1));
        assert!(modal.copy_feedback.is_some());

        assert!(modal.step_index(1));
        assert_eq!(modal.index, 1);
        assert_eq!(modal.mode, ViewerZoomMode::Fit);
        assert_eq!(modal.scale, 1.0);
        assert_eq!(modal.offset, ViewerPoint::default());
        assert!(modal.drag.is_none());
        assert!(modal.copy_feedback.is_none());
        assert!(!modal.clear_copy_if_generation(gen2));

        assert!(!modal.step_index(1));
    }

    #[test]
    fn key_action_resolution_matches_platform_text_editing_and_image_count() {
        assert_eq!(
            resolve_image_viewer_key_action("escape", false, false, false, false, true, 1, false),
            Some(ImageViewerKeyAction::Close)
        );
        // While typing a text annotation, Escape cancels the draft and other shortcuts pass through.
        assert_eq!(
            resolve_image_viewer_key_action("escape", false, false, false, false, true, 2, true),
            Some(ImageViewerKeyAction::CancelTextDraft)
        );
        assert_eq!(
            resolve_image_viewer_key_action("+", false, false, false, false, true, 2, true),
            None
        );
        assert_eq!(
            resolve_image_viewer_key_action("z", false, false, false, true, true, 2, true),
            None
        );
        // Undo shortcut: Cmd+Z on macOS, Ctrl+Z on Linux/Windows.
        assert_eq!(
            resolve_image_viewer_key_action("z", false, false, false, true, true, 1, false),
            Some(ImageViewerKeyAction::Undo)
        );
        assert_eq!(
            resolve_image_viewer_key_action("z", true, false, false, false, true, 1, false),
            None
        );
        assert_eq!(
            resolve_image_viewer_key_action("z", true, false, false, false, false, 1, false),
            Some(ImageViewerKeyAction::Undo)
        );
        assert_eq!(
            resolve_image_viewer_key_action("z", true, false, true, false, false, 1, false),
            None
        );

        assert_eq!(
            resolve_image_viewer_key_action("+", false, false, false, false, true, 1, false),
            Some(ImageViewerKeyAction::ZoomIn)
        );
        assert_eq!(
            resolve_image_viewer_key_action("=", false, false, true, false, false, 1, false),
            Some(ImageViewerKeyAction::ZoomIn)
        );
        assert_eq!(
            resolve_image_viewer_key_action("-", false, false, false, false, false, 1, false),
            Some(ImageViewerKeyAction::ZoomOut)
        );
        assert_eq!(
            resolve_image_viewer_key_action("0", false, false, false, false, false, 1, false),
            Some(ImageViewerKeyAction::ZoomReset)
        );
        assert_eq!(
            resolve_image_viewer_key_action("0", false, false, false, true, true, 1, false),
            None
        );
        assert_eq!(
            resolve_image_viewer_key_action("0", true, false, false, false, false, 1, false),
            None
        );
        assert_eq!(
            resolve_image_viewer_key_action("c", false, false, false, true, true, 1, false),
            Some(ImageViewerKeyAction::CopyImage)
        );
        assert_eq!(
            resolve_image_viewer_key_action("c", true, false, false, false, true, 1, false),
            None
        );
        assert_eq!(
            resolve_image_viewer_key_action("c", true, false, false, false, false, 1, false),
            Some(ImageViewerKeyAction::CopyImage)
        );
        assert_eq!(
            resolve_image_viewer_key_action("left", false, false, false, false, true, 1, false),
            None
        );
        assert_eq!(
            resolve_image_viewer_key_action("left", false, false, false, false, true, 2, false),
            Some(ImageViewerKeyAction::PrevImage)
        );
        assert_eq!(
            resolve_image_viewer_key_action("right", false, false, false, false, true, 2, false),
            Some(ImageViewerKeyAction::NextImage)
        );
    }

    #[test]
    fn image_dimensions_and_clipboard_png_conversion() {
        let png = encode_test_image(32, 24, image::ImageFormat::Png);
        assert_eq!(
            image_dimensions_from_bytes(ImageFormat::Png, &png),
            Some(ViewerSize::new(32.0, 24.0))
        );
        let passthrough = prepare_clipboard_image_png(ImageFormat::Png, &png).expect("png ok");
        assert_eq!(passthrough, png);

        let jpeg = encode_test_image(40, 30, image::ImageFormat::Jpeg);
        assert_eq!(
            image_dimensions_from_bytes(ImageFormat::Jpeg, &jpeg),
            Some(ViewerSize::new(40.0, 30.0))
        );
        let transcoded = prepare_clipboard_image_png(ImageFormat::Jpeg, &jpeg).expect("jpeg->png");
        assert!(transcoded.starts_with(PNG_SIGNATURE));
        assert_eq!(
            image_dimensions_from_bytes(ImageFormat::Png, &transcoded),
            Some(ViewerSize::new(40.0, 30.0))
        );

        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="40"><rect width="60" height="40" fill="red"/></svg>"#;
        assert_eq!(
            image_dimensions_from_bytes(ImageFormat::Svg, svg),
            Some(ViewerSize::new(60.0, 40.0))
        );
        let svg_png = prepare_clipboard_image_png(ImageFormat::Svg, svg).expect("svg->png");
        assert!(svg_png.starts_with(PNG_SIGNATURE));

        assert!(prepare_clipboard_image_png(ImageFormat::Png, &[]).is_err());
        assert!(prepare_clipboard_image_png(ImageFormat::Png, b"not-an-image").is_err());
        assert_eq!(image_dimensions_from_bytes(ImageFormat::Png, b"bad"), None);
    }
}
