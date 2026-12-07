//! Shared Windows notification-area and macOS menu-bar tray.
use crate::{
    auxiliary_windows::{self, AuxiliaryWindowKind},
    system::CloseBehavior,
};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Emitter, Manager,
};

const TRAY_ID: &str = "jarvis";

#[cfg(feature = "browser-probe")]
pub(crate) mod probe;

fn build_menu(app: &tauri::AppHandle) -> tauri::Result<Menu<tauri::DynRuntime>> {
    let menu = Menu::new(app)?;
    for (id, label, _) in TrayAction::MENU_ITEMS {
        menu.append(&MenuItem::with_id(app, id, label, true, None::<&str>)?)?;
    }
    Ok(menu)
}

#[derive(Debug, PartialEq, Eq)]
enum TrayAction {
    Menu,
    Open,
    Settings,
    About,
    Quit,
}

impl TrayAction {
    const MENU_ITEMS: [(&'static str, &'static str, Self); 4] = [
        ("tray.open", "Abrir", Self::Open),
        ("tray.settings", "Configurações", Self::Settings),
        ("tray.about", "Sobre", Self::About),
        ("tray.quit", "Encerrar", Self::Quit),
    ];

    fn from_click(button: MouseButton, state: MouseButtonState) -> Option<Self> {
        if state != MouseButtonState::Up {
            return None;
        }
        match button {
            MouseButton::Left if !cfg!(target_os = "macos") => Some(Self::Open),
            MouseButton::Left | MouseButton::Right => Some(Self::Menu),
            _ => None,
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::MENU_ITEMS
            .into_iter()
            .find_map(|(item_id, _, action)| (id == item_id).then_some(action))
    }
}

fn show_main(app: &tauri::AppHandle) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or("A janela do Mutira não está disponível.")?;
    window
        .show()
        .and_then(|_| window.unminimize())
        .and_then(|_| window.set_focus())
        .map_err(|error| error.to_string())
}

fn report(app: &tauri::AppHandle, error: impl std::fmt::Display) {
    eprintln!("System tray: {error}");
    let _ = app.emit_to("main", "app:auxiliary-error", error.to_string());
}

fn act(app: &tauri::AppHandle, action: TrayAction) {
    match action {
        TrayAction::Menu => open_menu(app),
        TrayAction::Open => {
            if let Err(error) = show_main(app) {
                report(app, error);
            }
        }
        TrayAction::Settings => {
            auxiliary_windows::open_from_menu(app, AuxiliaryWindowKind::Settings)
        }
        TrayAction::About => auxiliary_windows::open_from_menu(app, AuxiliaryWindowKind::About),
        TrayAction::Quit => {
            if crate::app_exit::request(app) {
                if let Err(error) = show_main(app) {
                    report(app, error);
                }
            } else {
                app.exit(0);
            }
        }
    }
}

#[derive(Default)]
struct TrayState {
    opening: AtomicBool,
}

fn open_menu(app: &tauri::AppHandle) {
    if app
        .state::<TrayState>()
        .opening
        .swap(true, Ordering::AcqRel)
    {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let handle = app.clone();
        let open = move || {
            let result = handle
                .tray_by_id(TRAY_ID)
                .map(|tray| tray.with_inner_tray_icon(|tray| tray.show_menu()))
                .transpose();
            handle
                .state::<TrayState>()
                .opening
                .store(false, Ordering::Release);
            if let Err(error) = result {
                report(&handle, error);
            }
        };
        // AppKit's menu loop must not re-enter an active winit event handler.
        #[cfg(target_os = "macos")]
        dispatch2::DispatchQueue::main().exec_async(open);
        #[cfg(not(target_os = "macos"))]
        if let Err(error) = app.run_on_main_thread(open) {
            app.state::<TrayState>()
                .opening
                .store(false, Ordering::Release);
            report(&app, error);
        }
    });
}

fn tray_image() -> Result<image::RgbaImage, image::ImageError> {
    #[cfg(target_os = "macos")]
    let mark = include_bytes!("../icons/mutira-menu-bar.png");
    #[cfg(not(target_os = "macos"))]
    let mark = include_bytes!("../icons/32x32.png");
    image::load_from_memory(mark).map(image::DynamicImage::into_rgba8)
}

pub(crate) fn install(app: &tauri::AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(TrayState::default());
    let image = tray_image()?;
    let (width, height) = image.dimensions();
    let menu = build_menu(app)?;
    let tray = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .icon(tauri::image::Image::new_owned(
            image.into_raw(),
            width,
            height,
        ))
        .icon_as_template(cfg!(target_os = "macos"))
        .tooltip("Mutira")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            if let Some(action) = TrayAction::from_id(event.id().as_ref()) {
                act(app, action);
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button,
                button_state,
                ..
            } = event
            {
                if let Some(action) = TrayAction::from_click(button, button_state) {
                    act(tray.app_handle(), action);
                }
            }
        })
        .build(app)?;
    // The explicit popup keeps AppKit menu tracking outside the window event handler.
    tray.with_inner_tray_icon(|tray| tray.set_show_menu_on_right_click(false))?;
    Ok(())
}

fn should_hide(behavior: CloseBehavior, prepared: bool, tray_available: bool) -> bool {
    behavior == CloseBehavior::Tray && !prepared && tray_available
}

pub(crate) fn hide_on_close(window: &tauri::Window) -> bool {
    let app = window.app_handle();
    if crate::app_exit::prepared(app) {
        return false;
    }
    let preferences = match app.state::<crate::system::SystemState>().preferences() {
        Ok(preferences) => preferences,
        Err(error) => {
            report(app, error);
            return true;
        }
    };
    if !should_hide(
        preferences.close_behavior,
        crate::app_exit::prepared(app),
        app.tray_by_id(TRAY_ID).is_some(),
    ) {
        return false;
    }
    crate::desktop::flush(app);
    if let Err(error) = window.hide() {
        report(app, error);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn notification_area_uses_the_mutira_app_icon() {
        let icon = tray_image().unwrap();
        let app_icon = image::load_from_memory(include_bytes!("../icons/32x32.png"))
            .unwrap()
            .into_rgba8();
        assert_eq!(icon, app_icon);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn menu_bar_uses_the_monochrome_mutira_mark_with_transparent_insets() {
        let icon = tray_image().unwrap();
        assert_eq!(icon.dimensions(), (32, 32));
        for (x, y, pixel) in icon.enumerate_pixels() {
            assert_eq!(&pixel.0[..3], &[0, 0, 0]);
            if !(4..28).contains(&x) || !(4..28).contains(&y) {
                assert_eq!(pixel[3], 0, "nontransparent margin at ({x}, {y})");
            }
        }
        for (x, y) in [(6, 21), (16, 15), (25, 21)] {
            assert_eq!(icon.get_pixel(x, y)[3], 255);
        }
        assert_eq!(icon.get_pixel(16, 21)[3], 0);
    }

    #[test]
    fn tray_menu_lists_four_actions_in_order() {
        assert_eq!(
            TrayAction::MENU_ITEMS.map(|(_, label, _)| label),
            ["Abrir", "Configurações", "Sobre", "Encerrar"]
        );
        assert_eq!(TrayAction::from_id("tray.open"), Some(TrayAction::Open));
        assert_eq!(
            TrayAction::from_id("tray.settings"),
            Some(TrayAction::Settings)
        );
        assert_eq!(TrayAction::from_id("tray.about"), Some(TrayAction::About));
        assert_eq!(TrayAction::from_id("tray.quit"), Some(TrayAction::Quit));
        assert_eq!(TrayAction::from_id("tray.running.chat"), None);
        assert_eq!(TrayAction::from_id("tray.recent.chat"), None);
        assert_eq!(TrayAction::from_id("other"), None);
    }

    #[test]
    fn tray_clicks_follow_native_conventions_without_acting_on_press_or_middle_click() {
        for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            assert_eq!(TrayAction::from_click(button, MouseButtonState::Down), None);
        }
        assert_eq!(
            TrayAction::from_click(MouseButton::Middle, MouseButtonState::Up),
            None
        );
        assert_eq!(
            TrayAction::from_click(MouseButton::Right, MouseButtonState::Up),
            Some(TrayAction::Menu)
        );
        #[cfg(target_os = "windows")]
        assert_eq!(
            TrayAction::from_click(MouseButton::Left, MouseButtonState::Up),
            Some(TrayAction::Open)
        );
        #[cfg(target_os = "macos")]
        assert_eq!(
            TrayAction::from_click(MouseButton::Left, MouseButtonState::Up),
            Some(TrayAction::Menu)
        );
    }

    #[test]
    fn hiding_requires_the_preference_and_a_tray_and_never_intercepts_confirmed_exit() {
        use crate::system::CloseBehavior;
        assert!(should_hide(CloseBehavior::Tray, false, true));
        assert!(!should_hide(CloseBehavior::Exit, false, true));
        assert!(!should_hide(CloseBehavior::Tray, true, true));
        assert!(!should_hide(CloseBehavior::Tray, false, false));
    }
}
