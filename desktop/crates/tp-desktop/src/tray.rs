use crate::shell::ShellAsyncEvent;
use tokio::sync::mpsc;
use tp_core::TrayBadgeSummary;

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    Open,
    CheckUpdate,
    Quit,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
const TRAY_ID: &str = "toothpaste-tray";
#[cfg(any(target_os = "macos", target_os = "windows"))]
const MENU_OPEN_ID: &str = "tray-open";
#[cfg(any(target_os = "macos", target_os = "windows"))]
const MENU_CHECK_UPDATE_ID: &str = "tray-check-update";
#[cfg(any(target_os = "macos", target_os = "windows"))]
const MENU_QUIT_ID: &str = "tray-quit";

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
const ICON_SIZE: u32 = 32;

/// Generate a crisp 32x32 RGBA tray/menu-bar icon with an optional urgent notification dot.
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub fn build_tray_icon_rgba(has_urgent: bool) -> (Vec<u8>, u32, u32) {
    let size = ICON_SIZE as usize;
    let mut rgba = vec![0u8; size * size * 4];

    for y in 0..size {
        for x in 0..size {
            let idx = (y * size + x) * 4;
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            // Rounded square background (margin 2px, radius 7px).
            let dx = (fx - 16.0).abs() - 7.0;
            let dy = (fy - 16.0).abs() - 7.0;
            let outside = (dx.max(0.0).hypot(dy.max(0.0))) - 7.0;

            if outside <= 0.0 {
                // Mint-teal toothpaste brand background.
                rgba[idx] = 20;
                rgba[idx + 1] = 148;
                rgba[idx + 2] = 136;
                rgba[idx + 3] = 255;

                // Crisp white 'T' glyph in the center.
                let in_top_bar = (7..=24).contains(&x) && (8..=12).contains(&y);
                let in_stem = (14..=17).contains(&x) && (12..=24).contains(&y);
                if in_top_bar || in_stem {
                    rgba[idx] = 255;
                    rgba[idx + 1] = 255;
                    rgba[idx + 2] = 255;
                    rgba[idx + 3] = 255;
                }
            }

            // Red urgent dot in the top-right corner when urgent alerts are active.
            if has_urgent {
                let dist = (fx - 25.5).hypot(fy - 6.5);
                if dist <= 5.2 {
                    rgba[idx] = 239;
                    rgba[idx + 1] = 68;
                    rgba[idx + 2] = 68;
                    rgba[idx + 3] = 255;
                } else if dist <= 6.3 {
                    rgba[idx] = 255;
                    rgba[idx + 1] = 255;
                    rgba[idx + 2] = 255;
                    rgba[idx + 3] = 255;
                }
            }
        }
    }

    (rgba, ICON_SIZE, ICON_SIZE)
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub struct TrayController {
    tray: Option<tray_icon::TrayIcon>,
    has_urgent_icon: bool,
    visible: bool,
    last_summary: TrayBadgeSummary,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl TrayController {
    pub fn new(visible: bool, event_tx: mpsc::UnboundedSender<ShellAsyncEvent>) -> Self {
        let menu_tx = event_tx.clone();
        let menu_handler: std::sync::Arc<dyn Fn(tray_icon::menu::MenuEvent) + Send + Sync> =
            std::sync::Arc::new(move |event: tray_icon::menu::MenuEvent| {
                let action = match event.id().as_ref() {
                    MENU_OPEN_ID => Some(TrayAction::Open),
                    MENU_CHECK_UPDATE_ID => Some(TrayAction::CheckUpdate),
                    MENU_QUIT_ID => Some(TrayAction::Quit),
                    _ => None,
                };
                if let Some(action) = action {
                    let _ = menu_tx.send(ShellAsyncEvent::TrayAction(action));
                }
            });
        tray_icon::menu::MenuEvent::set_event_handler(Some(menu_handler));

        let click_tx = event_tx;
        tray_icon::TrayIconEvent::set_event_handler(Some(
            move |event: tray_icon::TrayIconEvent| {
                #[cfg(target_os = "windows")]
                match event {
                    tray_icon::TrayIconEvent::Click {
                        button: tray_icon::MouseButton::Left,
                        button_state: tray_icon::MouseButtonState::Up,
                        ..
                    }
                    | tray_icon::TrayIconEvent::DoubleClick {
                        button: tray_icon::MouseButton::Left,
                        ..
                    } => {
                        let _ = click_tx.send(ShellAsyncEvent::TrayAction(TrayAction::Open));
                    }
                    _ => {}
                }
                #[cfg(not(target_os = "windows"))]
                {
                    let _ = (&event, &click_tx);
                }
            },
        ));

        let tray = build_tray_icon(false, visible);
        Self {
            tray,
            has_urgent_icon: false,
            visible,
            last_summary: TrayBadgeSummary {
                tooltip: "toothpaste".to_string(),
                ..TrayBadgeSummary::default()
            },
        }
    }

    pub fn is_supported() -> bool {
        true
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        if let Some(tray) = &self.tray {
            let _ = tray.set_visible(visible);
        }
        if visible {
            self.apply_summary(true);
        }
    }

    pub fn update_badge(&mut self, summary: &TrayBadgeSummary) {
        if self.last_summary == *summary {
            return;
        }
        self.last_summary = summary.clone();
        if self.visible {
            self.apply_summary(false);
        }
    }

    fn apply_summary(&mut self, force: bool) {
        let Some(tray) = &self.tray else {
            return;
        };
        let _ = tray.set_tooltip(Some(self.last_summary.tooltip.as_str()));
        #[cfg(target_os = "macos")]
        {
            let title = self
                .last_summary
                .badge_text
                .as_deref()
                .map(|count| format!(" {count}"));
            tray.set_title(title.as_deref());
        }
        let urgent = self.last_summary.urgent > 0;
        if force || urgent != self.has_urgent_icon {
            let (rgba, w, h) = build_tray_icon_rgba(urgent);
            if let Ok(icon) = tray_icon::Icon::from_rgba(rgba, w, h) {
                let _ = tray.set_icon(Some(icon));
                self.has_urgent_icon = urgent;
            }
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn build_tray_icon(has_urgent: bool, visible: bool) -> Option<tray_icon::TrayIcon> {
    let menu = tray_icon::menu::Menu::new();
    let open_item = tray_icon::menu::MenuItem::with_id(MENU_OPEN_ID, "열기", true, None);
    let update_item =
        tray_icon::menu::MenuItem::with_id(MENU_CHECK_UPDATE_ID, "업데이트 확인", true, None);
    let separator = tray_icon::menu::PredefinedMenuItem::separator();
    let quit_item = tray_icon::menu::MenuItem::with_id(MENU_QUIT_ID, "종료", true, None);
    let _ = menu.append_items(&[&open_item, &update_item, &separator, &quit_item]);

    let (rgba, w, h) = build_tray_icon_rgba(has_urgent);
    let icon = tray_icon::Icon::from_rgba(rgba, w, h).ok()?;

    let tray = tray_icon::TrayIconBuilder::new()
        .with_id(TRAY_ID)
        .with_menu(Box::new(menu))
        .with_icon(icon)
        .with_tooltip("toothpaste")
        .with_menu_on_left_click(cfg!(target_os = "macos"))
        .build()
        .ok()?;
    let _ = tray.set_visible(visible);
    Some(tray)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub struct TrayController {
    visible: bool,
    last_summary: TrayBadgeSummary,
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
impl TrayController {
    pub fn new(visible: bool, _event_tx: mpsc::UnboundedSender<ShellAsyncEvent>) -> Self {
        Self {
            visible,
            last_summary: TrayBadgeSummary {
                tooltip: "toothpaste".to_string(),
                ..TrayBadgeSummary::default()
            },
        }
    }

    pub fn is_supported() -> bool {
        false
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    pub fn update_badge(&mut self, summary: &TrayBadgeSummary) {
        self.last_summary = summary.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::{ICON_SIZE, build_tray_icon_rgba};

    #[test]
    fn tray_icon_rgba_has_expected_dimensions_and_urgent_dot() {
        let (normal, w, h) = build_tray_icon_rgba(false);
        let (urgent, uw, uh) = build_tray_icon_rgba(true);
        assert_eq!((w, h), (ICON_SIZE, ICON_SIZE));
        assert_eq!((uw, uh), (ICON_SIZE, ICON_SIZE));
        assert_eq!(normal.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        assert_eq!(urgent.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        assert_ne!(normal, urgent);
    }
}
