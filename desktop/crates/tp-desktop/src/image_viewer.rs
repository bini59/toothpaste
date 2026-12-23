use crate::context_menu::build_image_attachment_menu_items;
use crate::shell::DesktopShell;
use crate::svg_preview::{rasterize_svg_preview, safe_svg_dimensions};
use crate::theme::TpPalette;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Bounds, Context, CursorStyle, Image, ImageFormat, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, ObjectFit, ParentElement as _, PinchEvent, Pixels,
    ScrollDelta, ScrollEvent, Styled as _, StyledImage as _, Window, canvas, div, hsla, img,
    prelude::FluentBuilder as _, px,
};
use image::{DynamicImage, ImageDecoder as _, ImageReader, metadata::Orientation};
use std::cell::Cell;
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
    PrevImage,
    NextImage,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    CopyImage,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageViewerDragState {
    pub start_pointer: ViewerPoint,
    pub start_offset: ViewerPoint,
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
    /// Last prepainted stage bounds in window coordinates (updated without triggering re-render).
    stage_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Default for ImageViewerModal {
    fn default() -> Self {
        Self::new(Vec::new(), 0)
    }
}

impl ImageViewerModal {
    pub fn new(items: Vec<ImageViewerEntry>, index: usize) -> Self {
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
            stage_bounds: Rc::new(Cell::new(None)),
        }
    }

    pub fn current_entry(&self) -> Option<&ImageViewerEntry> {
        let idx = clamp_image_index(self.index, self.items.len());
        self.items.get(idx)
    }

    pub fn current_natural_size(&self) -> Option<ViewerSize> {
        self.current_entry().and_then(|e| e.natural_size)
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
        true
    }

    pub fn step_index(&mut self, delta: isize) -> bool {
        let next = step_image_index(self.index, delta, self.items.len());
        self.set_index(next)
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
        if self.current_natural_size().is_none() {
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
    // Backdrop p_5 (20px each side) + borders, title bar (~40px), toolbar (~52px),
    // and card max dimensions.
    let w = (viewport_w - 42.0).clamp(200.0, MODAL_MAX_WIDTH_PX - 2.0);
    let h = (viewport_h - 134.0).clamp(160.0, MODAL_MAX_HEIGHT_PX - 54.0);
    ViewerSize::new(w, h)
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

pub fn resolve_image_viewer_key_action(
    key: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
    platform: bool,
    is_macos: bool,
    image_count: usize,
) -> Option<ImageViewerKeyAction> {
    if key == "escape" {
        return Some(ImageViewerKeyAction::Close);
    }
    let primary = if is_macos { platform } else { ctrl };
    let other_mod = if is_macos { ctrl } else { platform };
    if primary && !other_mod && !alt && !shift && key.eq_ignore_ascii_case("c") {
        return Some(ImageViewerKeyAction::CopyImage);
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

    let decode_with_orientation = |reader: ImageReader<Cursor<&[u8]>>| -> Result<DynamicImage, String> {
        let mut decoder = reader
            .into_decoder()
            .map_err(|err| format!("이미지 디코더 생성 실패: {err}"))?;
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        let mut img = DynamicImage::from_decoder(decoder)
            .map_err(|err| format!("이미지 디코딩 실패: {err}"))?;
        img.apply_orientation(orientation);
        Ok(img)
    };

    let decoded = if let Some(img_fmt) = gpui_to_image_format(format) {
        decode_with_orientation(ImageReader::with_format(Cursor::new(bytes), img_fmt))
            .or_else(|_| {
                let guessed = ImageReader::new(Cursor::new(bytes))
                    .with_guessed_format()
                    .map_err(|err| format!("이미지 포맷 판별 실패: {err}"))?;
                decode_with_orientation(guessed)
            })?
    } else {
        let guessed = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|err| format!("이미지 포맷 판별 실패: {err}"))?;
        decode_with_orientation(guessed)?
    };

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

pub fn render_image_viewer_modal(
    modal: &ImageViewerModal,
    target: ImageViewerTarget,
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
    let can_pan = can_pan_image(stage_size, entry.natural_size, effective_scale);
    let is_dragging = modal.drag.is_some();
    let stage_cursor = if is_dragging {
        CursorStyle::ClosedHand
    } else if can_pan {
        CursorStyle::OpenHand
    } else {
        CursorStyle::Arrow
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
        img(entry.image.clone())
            .relative()
            .left(px(clamped_offset.x))
            .top(px(clamped_offset.y))
            .flex_shrink_0()
            .w(px(disp_w))
            .h(px(disp_h))
            .into_any_element()
    } else {
        img(entry.image.clone())
            .max_w_full()
            .max_h_full()
            .object_fit(ObjectFit::Contain)
            .into_any_element()
    };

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
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.step_image_viewer_index(target, -1, cx);
                                    })),
                            )
                            .child(
                                Button::new("img-viewer-next")
                                    .secondary()
                                    .small()
                                    .label("다음")
                                    .tooltip("다음 이미지 (→)")
                                    .disabled(idx + 1 >= total)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.step_image_viewer_index(target, 1, cx);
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
                        .child(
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
                        .child(
                            Button::new("img-viewer-close")
                                .ghost()
                                .small()
                                .icon(IconName::Close)
                                .tooltip("닫기 (Esc)")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.close_image_viewer(target, cx);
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
                        if ev.click_count >= 2 {
                            this.toggle_image_viewer_double_click(target, pos, window, cx);
                        } else {
                            this.begin_image_viewer_drag(target, pos, window, cx);
                        }
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_down(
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
                .child(stage_bounds_tracker)
                .child(image_el),
        );

    div()
        .id("chat-image-viewer-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p_5()
        .bg(hsla(0.0, 0.0, 0.0, 0.65))
        .on_mouse_move(cx.listener(move |this, ev: &gpui_kit::MouseMoveEvent, window, cx| {
            if ev.pressed_button != Some(MouseButton::Left) {
                this.end_image_viewer_drag(target, cx);
                return;
            }
            let pos = ViewerPoint::new(f32::from(ev.position.x), f32::from(ev.position.y));
            this.move_image_viewer_drag(target, pos, window, cx);
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.end_image_viewer_drag(target, cx);
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.end_image_viewer_drag(target, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                let dragging = this
                    .image_viewer_ref(target)
                    .is_some_and(|v| v.drag.is_some());
                if !dragging {
                    this.close_image_viewer(target, cx);
                }
            }),
        )
        .child(card)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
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

    #[test]
    fn compute_fit_scale_handles_large_small_and_degenerate_sizes() {
        let stage = ViewerSize::new(1000.0, 800.0);
        // Large image downscaled with 24px padding on each side (952x752 available).
        let fit = compute_fit_scale(stage, ViewerSize::new(2000.0, 1000.0), 24.0);
        assert!((fit - 952.0 / 2000.0).abs() < 1e-4);

        // Small image never upscales past 1:1.
        assert_eq!(compute_fit_scale(stage, ViewerSize::new(300.0, 200.0), 24.0), 1.0);

        // Degenerate dimensions fall back to 1.0.
        assert_eq!(compute_fit_scale(ViewerSize::new(0.0, 500.0), ViewerSize::new(100.0, 100.0), 24.0), 1.0);
        assert_eq!(compute_fit_scale(stage, ViewerSize::new(0.0, 100.0), 24.0), 1.0);

        // Stage smaller than double padding uses raw stage size.
        let tiny_fit = compute_fit_scale(ViewerSize::new(40.0, 40.0), ViewerSize::new(80.0, 80.0), 24.0);
        assert!((tiny_fit - 0.5).abs() < 1e-4);

        // Huge image respects 0.05 floor.
        assert_eq!(compute_fit_scale(stage, ViewerSize::new(50_000.0, 50_000.0), 24.0), 0.05);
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

        // GPUI positive delta_y zooms in, negative zooms out, zero is no-op.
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

        // At 0.5x image is smaller than stage so offset always clamps to (0, 0).
        let fitted = clamp_pan_offset(ViewerPoint::new(100.0, -100.0), stage, natural, 0.5);
        assert_eq!(fitted, ViewerPoint::new(0.0, 0.0));
        assert!(!fitted.x.is_sign_negative());

        // At 2x image is 2000x1600 -> max offset is (600, 500).
        let clamped = clamp_pan_offset(ViewerPoint::new(900.0, -700.0), stage, natural, 2.0);
        assert_eq!(clamped, ViewerPoint::new(600.0, -500.0));

        // Zooming around an off-center pointer shifts offset smoothly toward the pointer.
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
    fn zooming_mid_drag_reanchors_start_pointer_and_reopen_uses_unique_copy_generations() {
        let png = encode_test_image(1600, 1200, image::ImageFormat::Png);
        let stage = ViewerSize::new(600.0, 400.0);
        let mut modal1 = ImageViewerModal::new(
            vec![make_entry("a.png", ImageFormat::Png, png.clone())],
            0,
        );
        let gen1 = modal1.mark_copied();
        let mut modal2 = ImageViewerModal::new(
            vec![make_entry("a.png", ImageFormat::Png, png)],
            0,
        );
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

        // Switching image resets zoom, offset, drag, and copy feedback.
        assert!(modal.step_index(1));
        assert_eq!(modal.index, 1);
        assert_eq!(modal.mode, ViewerZoomMode::Fit);
        assert_eq!(modal.scale, 1.0);
        assert_eq!(modal.offset, ViewerPoint::default());
        assert!(modal.drag.is_none());
        assert!(modal.copy_feedback.is_none());
        assert!(!modal.clear_copy_if_generation(gen2));

        // Stepping past the end is a no-op.
        assert!(!modal.step_index(1));
    }

    #[test]
    fn key_action_resolution_matches_platform_and_image_count() {
        assert_eq!(
            resolve_image_viewer_key_action("escape", false, false, false, false, true, 1),
            Some(ImageViewerKeyAction::Close)
        );
        assert_eq!(
            resolve_image_viewer_key_action("+", false, false, false, false, true, 1),
            Some(ImageViewerKeyAction::ZoomIn)
        );
        assert_eq!(
            resolve_image_viewer_key_action("=", false, false, true, false, false, 1),
            Some(ImageViewerKeyAction::ZoomIn)
        );
        assert_eq!(
            resolve_image_viewer_key_action("-", false, false, false, false, false, 1),
            Some(ImageViewerKeyAction::ZoomOut)
        );
        assert_eq!(
            resolve_image_viewer_key_action("0", false, false, false, false, false, 1),
            Some(ImageViewerKeyAction::ZoomReset)
        );
        // Cmd+0 / Ctrl+0 belong to global UI zoom, not image viewer reset.
        assert_eq!(
            resolve_image_viewer_key_action("0", false, false, false, true, true, 1),
            None
        );
        assert_eq!(
            resolve_image_viewer_key_action("0", true, false, false, false, false, 1),
            None
        );
        // Cmd+C on macOS, Ctrl+C on Linux/Windows.
        assert_eq!(
            resolve_image_viewer_key_action("c", false, false, false, true, true, 1),
            Some(ImageViewerKeyAction::CopyImage)
        );
        assert_eq!(
            resolve_image_viewer_key_action("c", true, false, false, false, true, 1),
            None
        );
        assert_eq!(
            resolve_image_viewer_key_action("c", true, false, false, false, false, 1),
            Some(ImageViewerKeyAction::CopyImage)
        );
        // Arrows only navigate with multiple images.
        assert_eq!(
            resolve_image_viewer_key_action("left", false, false, false, false, true, 1),
            None
        );
        assert_eq!(
            resolve_image_viewer_key_action("left", false, false, false, false, true, 2),
            Some(ImageViewerKeyAction::PrevImage)
        );
        assert_eq!(
            resolve_image_viewer_key_action("right", false, false, false, false, true, 2),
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
