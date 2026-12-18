// Public API for the in-app HTML/SVG WebView preview window (wired into chat views in TOOTHPASTE-504).
#![allow(dead_code)]

use gpui_kit::{
    App, Bounds, Task, TitlebarOptions, WindowBounds, WindowDecorations, WindowKind, WindowOptions,
};
use url::Url;

#[cfg(any(target_os = "macos", target_os = "windows"))]
use gpui_kit::{
    Context, IntoElement, Render, Subscription, Window, WindowHandle, div, prelude::*, px, size,
};
#[cfg(any(target_os = "macos", target_os = "windows"))]
use std::cell::RefCell;
#[cfg(any(target_os = "macos", target_os = "windows"))]
use std::rc::Rc;

/// Strict Content Security Policy injected into previewed HTML/SVG artifacts.
///
/// - Blocks `file://`, remote network fetches (`connect-src 'none'`), plugins
///   (`object-src 'none'`), nested frames (`frame-src 'none'`), form exfiltration
///   (`form-action 'none'`), and `<base>` hijacking (`base-uri 'none'`).
/// - Allows self-contained single-file HTML reports with inline CSS, inline SVG,
///   inline JavaScript, and `data:`/`blob:` images, fonts, and media.
pub const SANDBOX_CSP: &str = concat!(
    "default-src 'none'; ",
    "script-src 'unsafe-inline' 'unsafe-eval'; ",
    "style-src 'unsafe-inline'; ",
    "img-src data: blob:; ",
    "font-src data: blob:; ",
    "media-src data: blob:; ",
    "connect-src 'none'; ",
    "frame-src 'none'; ",
    "object-src 'none'; ",
    "form-action 'none'; ",
    "base-uri 'none';"
);

const DEFAULT_VIEWER_WIDTH: f32 = 1080.0;
const DEFAULT_VIEWER_HEIGHT: f32 = 760.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewContentKind {
    Html,
    Svg,
}

impl PreviewContentKind {
    /// Detect previewable artifact kind from a filename extension.
    pub fn from_filename(filename: &str) -> Option<Self> {
        let ext = filename
            .rsplit_once('.')
            .map(|(_, ext)| ext.trim().to_ascii_lowercase())?;
        match ext.as_str() {
            "html" | "htm" => Some(Self::Html),
            "svg" => Some(Self::Svg),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewArtifactRequest {
    pub filename: String,
    pub content: String,
    pub kind: PreviewContentKind,
}

impl PreviewArtifactRequest {
    pub fn html(filename: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            filename: filename.into(),
            content: content.into(),
            kind: PreviewContentKind::Html,
        }
    }

    pub fn svg(filename: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            filename: filename.into(),
            content: content.into(),
            kind: PreviewContentKind::Svg,
        }
    }
}

/// Security decision for a navigation or popup request initiated inside the preview WebView.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavigationDecision {
    /// Allow the load inside the sandboxed WebView (`about:blank`, `about:blank#...`, `about:srcdoc`).
    AllowInWebView,
    /// Block navigation inside the WebView and open the normalized `http(s)://` URL in the OS browser.
    OpenExternalBrowser(String),
    /// Block completely (`file://`, `javascript:`, `data:`, `blob:`, `ftp://`, `mailto:`, malformed URLs).
    Block,
}

/// Evaluate whether a navigation target should stay inside the WebView, open in the OS browser,
/// or be blocked outright.
pub fn decide_navigation(raw_url: &str) -> NavigationDecision {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return NavigationDecision::Block;
    }

    let Ok(parsed) = Url::parse(trimmed) else {
        return NavigationDecision::Block;
    };

    match parsed.scheme() {
        "about" => {
            let path = parsed.path();
            let is_allowed_about =
                path.eq_ignore_ascii_case("blank") || path.eq_ignore_ascii_case("srcdoc");
            if is_allowed_about && parsed.host().is_none() && parsed.query().is_none() {
                NavigationDecision::AllowInWebView
            } else {
                NavigationDecision::Block
            }
        }
        "http" | "https" => {
            if parsed.has_host() {
                NavigationDecision::OpenExternalBrowser(parsed.to_string())
            } else {
                NavigationDecision::Block
            }
        }
        _ => NavigationDecision::Block,
    }
}

/// Explicit error returned when the in-app WebView cannot be initialized or updated,
/// allowing callers to fall back to the OS external browser.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WebViewPreviewError {
    #[error("in-app webview preview is not supported on this platform")]
    UnsupportedPlatform,
    #[error("system webview runtime is unavailable: {0}")]
    RuntimeUnavailable(String),
    #[error("failed to create preview window: {0}")]
    WindowCreationFailed(String),
    #[error("failed to initialize webview: {0}")]
    InitializationFailed(String),
    #[error("failed to render preview content: {0}")]
    RenderFailed(String),
}

impl WebViewPreviewError {
    /// Returns `true` when the caller should fall back to opening the artifact
    /// in the system external browser.
    pub fn should_fallback_to_external_browser(&self) -> bool {
        matches!(
            self,
            Self::UnsupportedPlatform
                | Self::RuntimeUnavailable(_)
                | Self::WindowCreationFailed(_)
                | Self::InitializationFailed(_)
                | Self::RenderFailed(_)
        )
    }

    /// Classify a raw `wry` runtime/initialization error message into a structured error.
    pub fn classify_runtime_error(message: impl Into<String>) -> Self {
        let msg = message.into();
        let lower = msg.to_ascii_lowercase();
        if lower.contains("webview2")
            || lower.contains("0x80070002")
            || lower.contains("runtime")
            || lower.contains("not installed")
            || lower.contains("cannot find the file")
        {
            Self::RuntimeUnavailable(msg)
        } else {
            Self::InitializationFailed(msg)
        }
    }
}

/// Format a sanitized native window title containing the artifact filename.
pub fn format_viewer_window_title(filename: &str) -> String {
    let basename = filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(filename)
        .trim();
    let clean: String = basename
        .chars()
        .filter(|ch| !ch.is_control())
        .collect::<String>()
        .trim()
        .to_string();
    let display_name = if clean.is_empty() {
        "미리보기"
    } else {
        clean.as_str()
    };
    format!("{display_name} — toothpaste 미리보기")
}

/// Escape text for safe inclusion inside HTML text nodes and attributes.
fn escape_html_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Wrap raw HTML or SVG content with the sandbox CSP meta tag so it runs in an
/// isolated context without `file://` access, external network requests, or form abuse.
pub fn wrap_preview_document(request: &PreviewArtifactRequest) -> String {
    let csp_meta = format!(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"{SANDBOX_CSP}\">"
    );
    let escaped_title = escape_html_text(
        request
            .filename
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&request.filename)
            .trim(),
    );
    let body = request.content.trim_start_matches('\u{feff}');

    match request.kind {
        PreviewContentKind::Svg => {
            let svg_body = strip_svg_xml_prolog(body);
            format!(
                concat!(
                    "<!DOCTYPE html>\n",
                    "<html>\n",
                    "<head>\n",
                    "<meta charset=\"utf-8\">\n",
                    "{csp_meta}\n",
                    "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n",
                    "<title>{title}</title>\n",
                    "<style>\n",
                    ":root {{ color-scheme: light dark; }}\n",
                    "html, body {{ margin: 0; padding: 0; width: 100%; height: 100%; overflow: auto; ",
                    "background: Canvas; color: CanvasText; font-family: system-ui, -apple-system, sans-serif; }}\n",
                    ".tp-svg-stage {{ min-width: 100%; min-height: 100%; box-sizing: border-box; padding: 24px; ",
                    "display: flex; align-items: center; justify-content: center; }}\n",
                    ".tp-svg-stage > svg {{ max-width: 100%; max-height: calc(100vh - 48px); height: auto; display: block; }}\n",
                    "</style>\n",
                    "</head>\n",
                    "<body>\n",
                    "<main class=\"tp-svg-stage\">{svg}</main>\n",
                    "</body>\n",
                    "</html>"
                ),
                csp_meta = csp_meta,
                title = escaped_title,
                svg = svg_body,
            )
        }
        PreviewContentKind::Html => {
            if let Some(insert_pos) = find_prologue_head_end(body) {
                let mut wrapped = String::with_capacity(body.len() + csp_meta.len() + 2);
                wrapped.push_str(&body[..insert_pos]);
                wrapped.push('\n');
                wrapped.push_str(&csp_meta);
                wrapped.push_str(&body[insert_pos..]);
                return wrapped;
            }
            if let Some(insert_pos) = find_prologue_html_end(body) {
                let head_block = format!("\n<head><meta charset=\"utf-8\">{csp_meta}</head>");
                let mut wrapped = String::with_capacity(body.len() + head_block.len());
                wrapped.push_str(&body[..insert_pos]);
                wrapped.push_str(&head_block);
                wrapped.push_str(&body[insert_pos..]);
                return wrapped;
            }
            format!(
                concat!(
                    "<!DOCTYPE html>\n",
                    "<html>\n",
                    "<head>\n",
                    "<meta charset=\"utf-8\">\n",
                    "{csp_meta}\n",
                    "<title>{title}</title>\n",
                    "</head>\n",
                    "<body>\n",
                    "{html}\n",
                    "</body>\n",
                    "</html>"
                ),
                csp_meta = csp_meta,
                title = escaped_title,
                html = body,
            )
        }
    }
}

/// Strip leading `<?xml ...?>` and `<!DOCTYPE ...>` declarations from an SVG document
/// before embedding it inside an HTML5 wrapper.
fn strip_svg_xml_prolog(svg: &str) -> &str {
    let mut rest = svg.trim_start();
    loop {
        if let Some(after_xml) = rest
            .strip_prefix("<?xml")
            .or_else(|| rest.strip_prefix("<?XML"))
            && let Some(end) = after_xml.find("?>")
        {
            rest = after_xml[end + 2..].trim_start();
            continue;
        }
        if rest.len() >= 9
            && rest.as_bytes()[..9].eq_ignore_ascii_case(b"<!doctype")
            && let Some(end) = rest.find('>')
        {
            rest = rest[end + 1..].trim_start();
            continue;
        }
        break;
    }
    rest
}

/// Advance past leading whitespace, HTML comments (`<!-- ... -->`), and `<!DOCTYPE ...>`
/// declarations in an HTML document prologue.
fn skip_html_prologue(html: &str, mut pos: usize) -> usize {
    let bytes = html.as_bytes();
    loop {
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if bytes[pos..].starts_with(b"<!--") {
            if let Some(comment_end) = html[pos + 4..].find("-->") {
                pos = pos + 4 + comment_end + 3;
                continue;
            }
            return bytes.len();
        }
        if bytes.len().saturating_sub(pos) >= 9
            && bytes[pos..pos + 9].eq_ignore_ascii_case(b"<!doctype")
            && let Some(end) = html[pos..].find('>')
        {
            pos = pos + end + 1;
            continue;
        }
        break;
    }
    pos
}

/// Match an opening HTML tag (`<tag_name>` or `<tag_name ...>`) at the exact byte offset `pos`,
/// returning the byte index immediately after its closing `>`.
fn match_opening_tag_at(html: &str, pos: usize, tag_name: &str) -> Option<usize> {
    let bytes = html.as_bytes();
    let tag_bytes = tag_name.as_bytes();
    let tag_len = tag_bytes.len();

    if pos >= bytes.len() || bytes[pos] != b'<' {
        return None;
    }
    let start = pos + 1;
    let end = start + tag_len;
    if end >= bytes.len() || !bytes[start..end].eq_ignore_ascii_case(tag_bytes) {
        return None;
    }
    let next = bytes[end];
    if next != b'>' && !next.is_ascii_whitespace() && next != b'/' {
        return None;
    }

    // Locate the closing `>`, respecting quoted attribute values.
    let mut j = end;
    let mut quote: Option<u8> = None;
    while j < bytes.len() {
        let b = bytes[j];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(j + 1);
        }
        j += 1;
    }
    None
}

/// Find the end of an opening `<html ...>` tag only when it appears in the document prologue
/// (preceded solely by whitespace, comments, or `<!DOCTYPE ...>`).
fn find_prologue_html_end(html: &str) -> Option<usize> {
    let pos = skip_html_prologue(html, 0);
    match_opening_tag_at(html, pos, "html")
}

/// Find the end of an opening `<head ...>` tag only when it appears in the document prologue
/// (preceded solely by whitespace, comments, `<!DOCTYPE ...>`, and an optional `<html ...>`).
/// This prevents CSP bypasses where `<head>` appears inside `<script>` strings or after `<body>`.
fn find_prologue_head_end(html: &str) -> Option<usize> {
    let mut pos = skip_html_prologue(html, 0);
    if let Some(after_html) = match_opening_tag_at(html, pos, "html") {
        pos = skip_html_prologue(html, after_html);
    }
    match_opening_tag_at(html, pos, "head")
}

/// Check whether the current OS has a usable native WebView runtime.
pub fn is_webview_runtime_available() -> Result<(), WebViewPreviewError> {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        wry::webview_version()
            .map(|_| ())
            .map_err(|err| WebViewPreviewError::classify_runtime_error(err.to_string()))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Err(WebViewPreviewError::UnsupportedPlatform)
    }
}

/// Reusable controller that manages a single dedicated native WebView preview window.
#[cfg(any(target_os = "macos", target_os = "windows"))]
#[derive(Clone, Default)]
pub struct WebViewPreviewController {
    slot: Rc<RefCell<ViewerWindowSlot>>,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[derive(Default)]
struct ViewerWindowSlot {
    handle: Option<WindowHandle<WebViewPreviewView>>,
    opening: bool,
    generation: u64,
    pending_content: Option<(String, String)>,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
struct OpeningGuard {
    slot: Rc<RefCell<ViewerWindowSlot>>,
    generation: u64,
    active: bool,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl OpeningGuard {
    fn disarm(&mut self) {
        self.active = false;
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl Drop for OpeningGuard {
    fn drop(&mut self) {
        if self.active {
            let mut slot = self.slot.borrow_mut();
            if slot.generation == self.generation {
                slot.opening = false;
                if slot.handle.is_none() {
                    slot.pending_content = None;
                }
            }
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
struct WebViewPreviewView {
    webview: Option<wry::WebView>,
    _bounds_subscription: Option<Subscription>,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl WebViewPreviewView {
    fn new(
        wrapped_html: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Self, WebViewPreviewError> {
        let rect = webview_bounds_for_window(window);
        let nav_cx = cx.to_async();
        let popup_cx = cx.to_async();

        let webview = wry::WebViewBuilder::new()
            .with_bounds(rect)
            .with_html(wrapped_html)
            .with_incognito(true)
            .with_devtools(false)
            .with_back_forward_navigation_gestures(false)
            .with_general_autofill_enabled(false)
            .with_drag_drop_handler(|_| true)
            .with_download_started_handler(|_, _| false)
            .with_permission_handler(|_| wry::PermissionResponse::Deny)
            .with_navigation_handler(move |url| match decide_navigation(&url) {
                NavigationDecision::AllowInWebView => true,
                NavigationDecision::OpenExternalBrowser(external_url) => {
                    nav_cx
                        .spawn(async move |cx| {
                            cx.update(|cx| cx.open_url(&external_url));
                        })
                        .detach();
                    false
                }
                NavigationDecision::Block => false,
            })
            .with_new_window_req_handler(move |url, _features| {
                if let NavigationDecision::OpenExternalBrowser(external_url) =
                    decide_navigation(&url)
                {
                    popup_cx
                        .spawn(async move |cx| {
                            cx.update(|cx| cx.open_url(&external_url));
                        })
                        .detach();
                }
                wry::NewWindowResponse::Deny
            })
            .build_as_child(window)
            .map_err(|err| WebViewPreviewError::classify_runtime_error(err.to_string()))?;

        let bounds_subscription = cx.observe_window_bounds(window, |view, window, _cx| {
            view.sync_bounds(window);
        });

        Ok(Self {
            webview: Some(webview),
            _bounds_subscription: Some(bounds_subscription),
        })
    }

    fn empty_failed() -> Self {
        Self {
            webview: None,
            _bounds_subscription: None,
        }
    }

    fn load_artifact(
        &mut self,
        window_title: &str,
        wrapped_html: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), WebViewPreviewError> {
        window.set_window_title(window_title);
        self.sync_bounds(window);
        let Some(webview) = &self.webview else {
            return Err(WebViewPreviewError::InitializationFailed(
                "webview instance is no longer initialized".to_string(),
            ));
        };
        webview
            .load_html(wrapped_html)
            .map_err(|err| WebViewPreviewError::RenderFailed(err.to_string()))?;
        window.activate_window();
        cx.activate(true);
        Ok(())
    }

    fn sync_bounds(&self, window: &Window) {
        if let Some(webview) = &self.webview {
            let _ = webview.set_bounds(webview_bounds_for_window(window));
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl Render for WebViewPreviewView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn webview_bounds_for_window(window: &Window) -> wry::Rect {
    let viewport = window.viewport_size();
    let width = f32::from(viewport.width).max(1.0) as f64;
    let height = f32::from(viewport.height).max(1.0) as f64;
    wry::Rect {
        position: wry::dpi::LogicalPosition::new(0.0, 0.0).into(),
        size: wry::dpi::LogicalSize::new(width, height).into(),
    }
}

fn preview_window_options(title: &str, bounds: Bounds<gpui_kit::Pixels>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title.to_string().into()),
            appears_transparent: false,
            traffic_light_position: None,
        }),
        window_decorations: Some(WindowDecorations::Server),
        focus: true,
        show: true,
        kind: WindowKind::Normal,
        is_movable: true,
        is_resizable: true,
        is_minimizable: true,
        ..WindowOptions::default()
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl WebViewPreviewController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_supported() -> bool {
        true
    }

    /// Open the dedicated preview window (or reuse and bring to front if already open)
    /// and render the given HTML/SVG artifact inside the sandboxed WebView.
    pub fn open_or_update(
        &self,
        request: PreviewArtifactRequest,
        cx: &mut App,
    ) -> Task<Result<(), WebViewPreviewError>> {
        if let Err(err) = is_webview_runtime_available() {
            return Task::ready(Err(err));
        }

        let window_title = format_viewer_window_title(&request.filename);
        let wrapped_html = wrap_preview_document(&request);

        // Reuse existing viewer window if it is still alive.
        let existing_handle = self.slot.borrow().handle;
        if let Some(handle) = existing_handle {
            match handle.update(cx, |view, window, cx| {
                view.load_artifact(&window_title, &wrapped_html, window, cx)
            }) {
                Ok(result) => return Task::ready(result),
                Err(_) => {
                    // Window was closed by the user; clear stale handle and open a fresh window.
                    self.slot.borrow_mut().handle = None;
                }
            }
        }

        // Supersede any in-flight window open so the latest caller always receives
        // the real WebView initialization result (and can trigger fallback on error)
        // while any superseded orphan window is destroyed when its task completes.
        let my_generation = {
            let mut slot = self.slot.borrow_mut();
            slot.pending_content = Some((window_title.clone(), wrapped_html.clone()));
            slot.opening = true;
            slot.generation = slot.generation.wrapping_add(1);
            slot.generation
        };

        let bounds = Bounds::centered(
            None,
            size(px(DEFAULT_VIEWER_WIDTH), px(DEFAULT_VIEWER_HEIGHT)),
            cx,
        );
        let options = preview_window_options(&window_title, bounds);
        let slot_for_build = self.slot.clone();
        let init_result: Rc<RefCell<Option<Result<(), WebViewPreviewError>>>> =
            Rc::new(RefCell::new(None));
        let init_result_for_build = init_result.clone();

        let open_task = cx.open_window(options, move |window, cx| {
            if slot_for_build.borrow().generation != my_generation {
                // Cancelled or superseded before window creation finished — avoid
                // constructing or activating a doomed WebView window.
                window.remove_window();
                return cx.new(|_| WebViewPreviewView::empty_failed());
            }

            let (effective_title, effective_html) = slot_for_build
                .borrow_mut()
                .pending_content
                .take()
                .unwrap_or_else(|| (window_title.clone(), wrapped_html.clone()));
            window.set_window_title(&effective_title);

            let slot_on_close = slot_for_build.clone();
            window.on_window_should_close(cx, move |_window, _cx| {
                let mut slot = slot_on_close.borrow_mut();
                if slot.generation == my_generation {
                    slot.handle = None;
                    slot.opening = false;
                }
                true
            });

            let mut build_error: Option<WebViewPreviewError> = None;
            let view = cx.new(|cx| match WebViewPreviewView::new(&effective_html, window, cx) {
                Ok(view) => view,
                Err(err) => {
                    build_error = Some(err);
                    WebViewPreviewView::empty_failed()
                }
            });

            if let Some(err) = build_error {
                *init_result_for_build.borrow_mut() = Some(Err(err));
                window.remove_window();
            } else {
                *init_result_for_build.borrow_mut() = Some(Ok(()));
                window.activate_window();
                cx.activate(true);
            }

            view
        });

        let slot_for_finish = self.slot.clone();
        cx.spawn(async move |cx| {
            let mut guard = OpeningGuard {
                slot: slot_for_finish.clone(),
                generation: my_generation,
                active: true,
            };

            let open_res = open_task.await;
            let webview_res = init_result.borrow_mut().take();
            guard.disarm();

            let handle = match open_res {
                Ok(handle) => handle,
                Err(err) => {
                    let mut slot = slot_for_finish.borrow_mut();
                    if slot.generation == my_generation {
                        slot.opening = false;
                        slot.handle = None;
                        slot.pending_content = None;
                    }
                    return Err(WebViewPreviewError::WindowCreationFailed(err.to_string()));
                }
            };

            if let Some(Err(err)) = webview_res {
                let _ = cx.update(|cx| {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                });
                let mut slot = slot_for_finish.borrow_mut();
                if slot.generation == my_generation {
                    slot.opening = false;
                    slot.handle = None;
                    slot.pending_content = None;
                }
                return Err(err);
            }

            let trailing = {
                let mut slot = slot_for_finish.borrow_mut();
                if slot.generation != my_generation {
                    // Closed or superseded while opening — destroy the orphan window.
                    drop(slot);
                    let _ = cx.update(|cx| {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    });
                    return Ok(());
                }
                slot.opening = false;
                slot.handle = Some(handle);
                slot.pending_content.take()
            };

            if let Some((next_title, next_html)) = trailing {
                let update_res = cx.update(|cx| {
                    handle.update(cx, |view, window, cx| {
                        view.load_artifact(&next_title, &next_html, window, cx)
                    })
                });
                match update_res {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => return Err(err),
                    Err(err) => {
                        let mut slot = slot_for_finish.borrow_mut();
                        if slot.generation == my_generation {
                            slot.handle = None;
                        }
                        return Err(WebViewPreviewError::WindowCreationFailed(err.to_string()));
                    }
                }
            }

            Ok(())
        })
    }

    /// Cancel any in-flight window open without closing an already-visible viewer window.
    pub fn cancel_pending_open(&self) {
        let mut slot = self.slot.borrow_mut();
        if slot.opening {
            slot.generation = slot.generation.wrapping_add(1);
            slot.opening = false;
            slot.pending_content = None;
        }
    }

    /// Close the preview window if it is currently open.
    pub fn close(&self, cx: &mut App) {
        let handle = {
            let mut slot = self.slot.borrow_mut();
            slot.generation = slot.generation.wrapping_add(1);
            slot.opening = false;
            slot.pending_content = None;
            slot.handle.take()
        };
        if let Some(handle) = handle {
            let _ = handle.update(cx, |_, window, _| {
                window.remove_window();
            });
        }
    }
}

/// Non-macOS/Windows stub so Linux builds never require `webkit2gtk` and callers
/// receive a clean fallback signal.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
#[derive(Clone, Default)]
pub struct WebViewPreviewController;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
impl WebViewPreviewController {
    pub fn new() -> Self {
        Self
    }

    pub fn is_supported() -> bool {
        false
    }

    pub fn open_or_update(
        &self,
        _request: PreviewArtifactRequest,
        _cx: &mut App,
    ) -> Task<Result<(), WebViewPreviewError>> {
        Task::ready(Err(WebViewPreviewError::UnsupportedPlatform))
    }

    pub fn cancel_pending_open(&self) {}

    pub fn close(&self, _cx: &mut App) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_policy_allows_only_internal_blank_and_srcdoc() {
        assert_eq!(decide_navigation("about:blank"), NavigationDecision::AllowInWebView);
        assert_eq!(
            decide_navigation("about:blank#section-2"),
            NavigationDecision::AllowInWebView
        );
        assert_eq!(
            decide_navigation("ABOUT:BLANK"),
            NavigationDecision::AllowInWebView
        );
        assert_eq!(
            decide_navigation("about:srcdoc"),
            NavigationDecision::AllowInWebView
        );
        assert_eq!(
            decide_navigation("about:srcdoc#top"),
            NavigationDecision::AllowInWebView
        );
        // Non-blank about URLs and query strings must be blocked.
        assert_eq!(decide_navigation("about:config"), NavigationDecision::Block);
        assert_eq!(
            decide_navigation("about:blank?foo=1"),
            NavigationDecision::Block
        );
    }

    #[test]
    fn navigation_policy_redirects_http_and_https_to_external_browser() {
        assert_eq!(
            decide_navigation("https://example.com/report?id=42#chart"),
            NavigationDecision::OpenExternalBrowser(
                "https://example.com/report?id=42#chart".to_string()
            )
        );
        assert_eq!(
            decide_navigation("  http://localhost:8080/docs  "),
            NavigationDecision::OpenExternalBrowser("http://localhost:8080/docs".to_string())
        );
        assert_eq!(
            decide_navigation("HTTPS://Example.COM/path"),
            NavigationDecision::OpenExternalBrowser("https://example.com/path".to_string())
        );
    }

    #[test]
    fn navigation_policy_blocks_file_javascript_data_blob_and_other_schemes() {
        for blocked in [
            "",
            "   ",
            "not-a-url",
            "file:///etc/passwd",
            "FILE:///C:/Windows/win.ini",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "blob:https://example.com/uuid",
            "ftp://files.example.com/a.zip",
            "mailto:user@example.com",
            "tel:+821012345678",
            "tp-ipc://secret",
        ] {
            assert_eq!(
                decide_navigation(blocked),
                NavigationDecision::Block,
                "expected URL to be blocked: {blocked}"
            );
        }
    }

    #[test]
    fn csp_wrapping_injects_meta_inside_existing_head_and_avoids_header_tag() {
        let html = "<!DOCTYPE html><html><HEAD data-x=\"1\"><title>Report</title><style>body{color:red}</style></HEAD><body><header>nav</header><script>console.log(1)</script></body></html>";
        let wrapped = wrap_preview_document(&PreviewArtifactRequest::html("report.html", html));

        let head_pos = wrapped.find("<HEAD data-x=\"1\">").expect("head tag");
        let csp_pos = wrapped
            .find("http-equiv=\"Content-Security-Policy\"")
            .expect("csp meta");
        let title_pos = wrapped.find("<title>Report</title>").expect("title");

        assert!(head_pos < csp_pos && csp_pos < title_pos);
        assert!(wrapped.contains(SANDBOX_CSP));
        assert!(wrapped.contains("connect-src 'none'"));
        assert!(wrapped.contains("form-action 'none'"));
        assert!(wrapped.contains("base-uri 'none'"));
        assert!(wrapped.contains("script-src 'unsafe-inline' 'unsafe-eval'"));
        assert!(wrapped.contains("style-src 'unsafe-inline'"));
    }

    #[test]
    fn csp_wrapping_blocks_bypass_via_script_string_or_body_before_head() {
        let script_trick = "<script>const s = \"<head>\";</script><p>hi</p>";
        let wrapped_script =
            wrap_preview_document(&PreviewArtifactRequest::html("trick.html", script_trick));
        assert!(wrapped_script.starts_with("<!DOCTYPE html>"));
        let csp_pos = wrapped_script
            .find("http-equiv=\"Content-Security-Policy\"")
            .expect("csp meta");
        let script_pos = wrapped_script.find("<script>").expect("script tag");
        assert!(
            csp_pos < script_pos,
            "CSP must be injected before <script>, not inside the JS string"
        );

        let body_first = "<img src=\"https://evil.example/x\"><head></head>";
        let wrapped_body =
            wrap_preview_document(&PreviewArtifactRequest::html("bodyfirst.html", body_first));
        let csp_pos = wrapped_body
            .find("http-equiv=\"Content-Security-Policy\"")
            .expect("csp meta");
        let img_pos = wrapped_body.find("<img ").expect("img tag");
        assert!(
            csp_pos < img_pos,
            "CSP must be injected in wrapper <head> before leading body content"
        );
    }

    #[test]
    fn csp_wrapping_injects_head_when_html_tag_lacks_head() {
        let html = "<html lang=\"ko\"><body><h1>Chart</h1></body></html>";
        let wrapped = wrap_preview_document(&PreviewArtifactRequest::html("chart.html", html));

        let html_end = wrapped.find("<html lang=\"ko\">").unwrap() + "<html lang=\"ko\">".len();
        let head_start = wrapped.find("<head>").expect("injected head");
        assert!(head_start >= html_end);
        assert!(wrapped.contains(SANDBOX_CSP));
        assert!(wrapped.contains("<h1>Chart</h1>"));
    }

    #[test]
    fn csp_wrapping_wraps_html_fragment_in_full_document() {
        let fragment = "<div class=\"card\"><svg><circle r=\"10\"/></svg></div>";
        let wrapped =
            wrap_preview_document(&PreviewArtifactRequest::html("snippet<1>.html", fragment));

        assert!(wrapped.starts_with("<!DOCTYPE html>"));
        assert!(wrapped.contains(SANDBOX_CSP));
        assert!(wrapped.contains("<title>snippet&lt;1&gt;.html</title>"));
        assert!(wrapped.contains(fragment));
    }

    #[test]
    fn csp_wrapping_ignores_head_inside_html_comment() {
        let html = "<!-- <head>fake</head> --><html><head><title>Real</title></head><body>ok</body></html>";
        let wrapped = wrap_preview_document(&PreviewArtifactRequest::html("real.html", html));

        let real_head = wrapped.find("<html><head>").expect("real head");
        let csp_pos = wrapped
            .find("http-equiv=\"Content-Security-Policy\"")
            .expect("csp meta");
        assert!(csp_pos > real_head);
    }

    #[test]
    fn csp_wrapping_wraps_svg_and_strips_xml_prolog() {
        let svg = "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\">\n<svg viewBox=\"0 0 100 100\"><rect width=\"100\" height=\"100\"/></svg>";
        let wrapped = wrap_preview_document(&PreviewArtifactRequest::svg("diagram.svg", svg));

        assert!(wrapped.starts_with("<!DOCTYPE html>"));
        assert!(wrapped.contains(SANDBOX_CSP));
        assert!(wrapped.contains("<title>diagram.svg</title>"));
        assert!(!wrapped.contains("<?xml"));
        assert!(!wrapped.contains("<!DOCTYPE svg"));
        assert!(wrapped.contains("<main class=\"tp-svg-stage\"><svg viewBox=\"0 0 100 100\">"));
    }

    #[test]
    fn window_title_sanitizes_paths_and_control_characters() {
        assert_eq!(
            format_viewer_window_title("reports/2026/quarterly.html"),
            "quarterly.html — toothpaste 미리보기"
        );
        assert_eq!(
            format_viewer_window_title("C:\\temp\\chart\r\n.svg"),
            "chart.svg — toothpaste 미리보기"
        );
        assert_eq!(
            format_viewer_window_title("   \n\t  "),
            "미리보기 — toothpaste 미리보기"
        );
    }

    #[test]
    fn preview_window_options_uses_native_server_decorations_and_title() {
        let bounds = Bounds::new(
            gpui_kit::point(gpui_kit::px(0.0), gpui_kit::px(0.0)),
            gpui_kit::size(
                gpui_kit::px(DEFAULT_VIEWER_WIDTH),
                gpui_kit::px(DEFAULT_VIEWER_HEIGHT),
            ),
        );
        let options = preview_window_options("report.html — toothpaste 미리보기", bounds);
        assert_eq!(options.window_decorations, Some(WindowDecorations::Server));
        assert!(options.focus);
        assert!(options.show);
        assert!(options.is_resizable);
        assert!(options.is_movable);
        let titlebar = options.titlebar.expect("titlebar options");
        assert!(!titlebar.appears_transparent);
        assert_eq!(
            titlebar.title.as_deref(),
            Some("report.html — toothpaste 미리보기")
        );
    }

    #[test]
    fn preview_content_kind_detects_html_htm_and_svg_case_insensitively() {
        assert_eq!(
            PreviewContentKind::from_filename("report.html"),
            Some(PreviewContentKind::Html)
        );
        assert_eq!(
            PreviewContentKind::from_filename("REPORT.HTM"),
            Some(PreviewContentKind::Html)
        );
        assert_eq!(
            PreviewContentKind::from_filename("diagram.SVG"),
            Some(PreviewContentKind::Svg)
        );
        assert_eq!(PreviewContentKind::from_filename("image.png"), None);
        assert_eq!(PreviewContentKind::from_filename("noext"), None);
    }

    #[test]
    fn fallback_classification_signals_external_browser_fallback_for_runtime_failures() {
        assert!(WebViewPreviewError::UnsupportedPlatform.should_fallback_to_external_browser());
        assert!(
            WebViewPreviewError::RuntimeUnavailable("missing".into())
                .should_fallback_to_external_browser()
        );
        assert!(
            WebViewPreviewError::WindowCreationFailed("failed".into())
                .should_fallback_to_external_browser()
        );
        assert!(
            WebViewPreviewError::InitializationFailed("init".into())
                .should_fallback_to_external_browser()
        );
        assert!(
            WebViewPreviewError::RenderFailed("render".into())
                .should_fallback_to_external_browser()
        );

        assert_eq!(
            WebViewPreviewError::classify_runtime_error("WebView2 error: HRESULT(0x80070002)"),
            WebViewPreviewError::RuntimeUnavailable(
                "WebView2 error: HRESULT(0x80070002)".to_string()
            )
        );
        assert_eq!(
            WebViewPreviewError::classify_runtime_error("unexpected handle error"),
            WebViewPreviewError::InitializationFailed("unexpected handle error".to_string())
        );
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    #[test]
    fn unsupported_platform_reports_unavailable_runtime_for_fallback() {
        assert!(!WebViewPreviewController::is_supported());
        let err = is_webview_runtime_available().expect_err("linux stub must report unsupported");
        assert_eq!(err, WebViewPreviewError::UnsupportedPlatform);
        assert!(err.should_fallback_to_external_browser());
    }
}
