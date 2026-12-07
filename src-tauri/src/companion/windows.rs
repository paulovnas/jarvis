use super::*;
use std::time::Instant;
use windows_sys::Win32::{
    Foundation::{GetLastError, SetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{
        ClientToScreen, CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject,
        GetMonitorInfoW, GetWindowRgn, MonitorFromWindow, PtInRegion, SetWindowRgn, HRGN,
        MONITORINFO, MONITOR_DEFAULTTONULL, RGN_OR,
    },
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON},
        Shell::{
            DefSubclassProc, GetWindowSubclass, RemoveWindowSubclass, SHQueryUserNotificationState,
            SetWindowSubclass, QUNS_RUNNING_D3D_FULL_SCREEN,
        },
        WindowsAndMessaging::{
            GetClientRect, GetCursorPos, GetDesktopWindow, GetForegroundWindow, GetShellWindow,
            GetSystemMetrics, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic,
            IsWindowVisible, IsZoomed, SetForegroundWindow, SetWindowLongW, SetWindowPos,
            ShowWindow, GWL_EXSTYLE, GWL_STYLE, MA_NOACTIVATE, SHOW_WINDOW_CMD, SM_SWAPBUTTON,
            STYLESTRUCT, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
            SW_HIDE, SW_SHOWNA, WM_DISPLAYCHANGE, WM_MOUSEACTIVATE, WM_NCDESTROY, WM_SETTINGCHANGE,
            WM_STYLECHANGING, WS_CAPTION, WS_EX_NOACTIVATE, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
            WS_SYSMENU, WS_THICKFRAME,
        },
    },
};

const FRAME_STYLES: u32 = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME;
const FRAME_SUBCLASS: usize = 1;
const NO_ACTIVATE_FRAME: u32 = SWP_NOACTIVATE | SWP_NOZORDER;
const DRAG_RELEASE_GRACE: Duration = Duration::from_millis(150);
const FULLSCREEN_POLL: Duration = Duration::from_millis(200);

#[derive(Default)]
pub(super) struct State {
    monitor: Mutex<Option<String>>,
    clip: Mutex<Option<Clip>>,
    refresh_requested: AtomicBool,
    show_requested: AtomicBool,
    drag_released_at: Mutex<Option<Instant>>,
}

pub(super) fn on_window_thread<T: Send + 'static>(
    window: &tauri::WebviewWindow,
    run: impl FnOnce(&tauri::WebviewWindow) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let owner = window.clone();
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    // The pinned CEF runtime executes inline on its main thread.
    window
        .run_on_main_thread(move || {
            let _ = sender.send(run(&owner));
        })
        .map_err(|error| error.to_string())?;
    receiver
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "A janela do dock não respondeu.".to_string())?
}

pub(super) fn initialize(app: &tauri::AppHandle) -> Result<(), String> {
    let monitor = app
        .get_webview_window("main")
        .map(|main| main.current_monitor())
        .transpose()
        .map_err(|error| error.to_string())?
        .flatten();
    let state = app.state::<CompanionState>();
    state.windows.show_requested.store(false, Ordering::SeqCst);
    *state
        .windows
        .monitor
        .lock()
        .map_err(|_| "Tela do dock indisponível.")? = monitor.and_then(|m| m.name().cloned());
    *state
        .windows
        .clip
        .lock()
        .map_err(|_| "Área visual do dock indisponível.")? = None;
    Ok(())
}

fn tracked_monitor<'a, T>(
    displays: &'a [T],
    tracked: Option<&str>,
    primary: Option<&'a T>,
    name: impl Fn(&'a T) -> Option<&'a str>,
) -> Option<&'a T> {
    tracked
        .and_then(|tracked| {
            displays
                .iter()
                .find(|display| name(display) == Some(tracked))
        })
        .or(primary)
        .or_else(|| displays.first())
}

pub(super) fn dock_screen(window: &tauri::WebviewWindow) -> Result<Screen, String> {
    let displays = window
        .available_monitors()
        .map_err(|error| error.to_string())?;
    let primary = window
        .primary_monitor()
        .map_err(|error| error.to_string())?;
    let state = window.app_handle().state::<CompanionState>();
    let mut tracked = state
        .windows
        .monitor
        .lock()
        .map_err(|_| "Tela do dock indisponível.")?;
    let monitor = tracked_monitor(&displays, tracked.as_deref(), primary.as_ref(), |monitor| {
        monitor.name().map(String::as_str)
    })
    .ok_or("Nenhuma tela disponível.")?;
    let removed = tracked.is_some() && tracked.as_ref() != monitor.name();
    *tracked = monitor.name().cloned();
    drop(tracked);
    if removed {
        dock::cancel_drag(window.app_handle());
    }
    let area = monitor.work_area();
    Ok(Screen {
        x: area.position.x,
        y: area.position.y,
        width: area.size.width,
        height: area.size.height,
        scale: monitor.scale_factor(),
        ..Screen::default()
    })
}

pub(super) fn refresh_layout(app: &tauri::AppHandle) {
    let state = app.state::<CompanionState>();
    state
        .windows
        .refresh_requested
        .store(true, Ordering::SeqCst);
    state.pointer_wake.notify_one();
}

#[derive(Default)]
struct FrameGuard {
    app: Option<tauri::AppHandle>,
    focusable: std::cell::Cell<bool>,
    previous_foreground: std::cell::Cell<HWND>,
}

pub(super) fn install(window: &tauri::WebviewWindow) -> Result<(), String> {
    on_window_thread(window, |window| {
        let handle = window.hwnd().map_err(|error| error.to_string())?.0 as HWND;
        install_frame_guard(handle, Some(window.app_handle().clone()))
    })
}

pub(super) fn show(window: &tauri::WebviewWindow) -> Result<(), String> {
    on_window_thread(window, |window| {
        let state = window.app_handle().state::<CompanionState>();
        state.windows.show_requested.store(true, Ordering::SeqCst);
        update_visibility(window)?;
        state.pointer_wake.notify_one();
        Ok(())
    })
}

fn fills_monitor(client: RECT, monitor: RECT, framed_maximized: bool) -> bool {
    !framed_maximized
        && client.left <= monitor.left
        && client.top <= monitor.top
        && client.right >= monitor.right
        && client.bottom >= monitor.bottom
}

fn fullscreen_on_dock_monitor(dock: HWND, foreground: HWND) -> Option<bool> {
    if foreground.is_null() {
        return Some(false);
    }
    // SAFETY: These read-only queries accept HWNDs supplied by Win32. All output
    // buffers are stack values, and a failed query leaves visibility unchanged.
    unsafe {
        if foreground == dock
            || foreground == GetDesktopWindow()
            || foreground == GetShellWindow()
            || IsIconic(foreground) != 0
            || IsWindowVisible(foreground) == 0
        {
            return Some(false);
        }
        let monitor = MonitorFromWindow(dock, MONITOR_DEFAULTTONULL);
        if monitor.is_null() {
            return None;
        }
        let mut notification_state = 0;
        if MonitorFromWindow(foreground, MONITOR_DEFAULTTONULL) == monitor
            && SHQueryUserNotificationState(&mut notification_state) >= 0
            && notification_state == QUNS_RUNNING_D3D_FULL_SCREEN
        {
            return Some(true);
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut client = RECT::default();
        if GetMonitorInfoW(monitor, &mut info) == 0 || GetClientRect(foreground, &mut client) == 0 {
            return None;
        }
        let mut upper_left = POINT {
            x: client.left,
            y: client.top,
        };
        let mut lower_right = POINT {
            x: client.right,
            y: client.bottom,
        };
        if ClientToScreen(foreground, &mut upper_left) == 0
            || ClientToScreen(foreground, &mut lower_right) == 0
        {
            return None;
        }
        let frame = GetWindowLongW(foreground, GWL_STYLE) as u32;
        let framed_maximized =
            IsZoomed(foreground) != 0 && frame & (WS_CAPTION | WS_THICKFRAME) != 0;
        // Client bounds exclude captions and invisible resize borders. Compare
        // against the entire monitor, including the ordinary taskbar area.
        Some(fills_monitor(
            RECT {
                left: upper_left.x,
                top: upper_left.y,
                right: lower_right.x,
                bottom: lower_right.y,
            },
            info.rcMonitor,
            framed_maximized,
        ))
    }
}

fn visibility_command(visible: bool, fullscreen: Option<bool>) -> Option<SHOW_WINDOW_CMD> {
    match (visible, fullscreen) {
        (true, Some(true)) => Some(SW_HIDE),
        (false, Some(false)) => Some(SW_SHOWNA),
        _ => None,
    }
}

fn visibility_change(dock: HWND, foreground: HWND) -> Option<SHOW_WINDOW_CMD> {
    // SAFETY: The HWND belongs to the live Tauri dock window.
    let visible = unsafe { IsWindowVisible(dock) != 0 };
    visibility_command(visible, fullscreen_on_dock_monitor(dock, foreground))
}

fn update_visibility(window: &tauri::WebviewWindow) -> Result<(), String> {
    let dock = window.hwnd().map_err(|error| error.to_string())?.0 as HWND;
    // SAFETY: Foreground selection is read-only, and the companion HWND is
    // changed only on its owner thread without activation when restoring it.
    unsafe {
        if let Some(command) = visibility_change(dock, GetForegroundWindow()) {
            ShowWindow(dock, command);
        }
    }
    Ok(())
}

fn install_frame_guard(handle: HWND, app: Option<tauri::AppHandle>) -> Result<(), String> {
    let state = Box::into_raw(Box::new(FrameGuard {
        app,
        ..FrameGuard::default()
    }));
    // SAFETY: Install and release the frame guard on the HWND's owner thread.
    unsafe {
        if GetWindowThreadProcessId(handle, std::ptr::null_mut()) != GetCurrentThreadId()
            || SetWindowSubclass(handle, Some(frame_guard), FRAME_SUBCLASS, state as usize) == 0
        {
            drop(Box::from_raw(state));
            return Err("Não foi possível preparar a janela do dock.".into());
        }
        let styles = GetWindowLongW(handle, GWL_STYLE) as u32 & !FRAME_STYLES;
        let extended = GetWindowLongW(handle, GWL_EXSTYLE) as u32 | WS_EX_NOACTIVATE;
        if !update_style(handle, GWL_STYLE, styles)
            || !update_style(handle, GWL_EXSTYLE, extended)
            || SetWindowPos(
                handle,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                NO_ACTIVATE_FRAME | SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE,
            ) == 0
        {
            if RemoveWindowSubclass(handle, Some(frame_guard), FRAME_SUBCLASS) != 0 {
                drop(Box::from_raw(state));
            }
            return Err("Não foi possível remover a moldura do dock.".into());
        }
    }
    Ok(())
}

unsafe fn update_style(handle: HWND, index: i32, styles: u32) -> bool {
    // SAFETY: The caller owns the HWND on the current thread. A zero return
    // may indicate an old value of zero, so reset and check the last error.
    unsafe {
        SetLastError(0);
        SetWindowLongW(handle, index, styles as i32) != 0 || GetLastError() == 0
    }
}

unsafe extern "system" fn frame_guard(
    handle: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: Common Controls supplies the registered state and live STYLESTRUCT.
    // Teardown unregisters the subclass before dropping its owned state.
    unsafe {
        let state = data as *const FrameGuard;
        match message {
            WM_NCDESTROY => {
                RemoveWindowSubclass(handle, Some(frame_guard), FRAME_SUBCLASS);
                drop(Box::from_raw(state.cast_mut()));
                return DefSubclassProc(handle, message, wparam, lparam);
            }
            WM_MOUSEACTIVATE if !(*state).focusable.get() => return MA_NOACTIVATE as LRESULT,
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
                if let Some(app) = &(*state).app {
                    refresh_layout(app);
                }
            }
            _ => {}
        }
        let result = DefSubclassProc(handle, message, wparam, lparam);
        if message == WM_STYLECHANGING && lparam != 0 {
            let styles = &mut *(lparam as *mut STYLESTRUCT);
            if wparam == GWL_STYLE as usize {
                styles.styleNew &= !FRAME_STYLES;
            } else if wparam == GWL_EXSTYLE as usize {
                if (*state).focusable.get() {
                    styles.styleNew &= !WS_EX_NOACTIVATE;
                } else {
                    styles.styleNew |= WS_EX_NOACTIVATE;
                }
            }
        }
        result
    }
}

fn set_native_focusable(handle: HWND, focusable: bool) -> Result<(), String> {
    let mut data = 0;
    // SAFETY: This runs on the HWND's owner thread and reads the state installed
    // by this module. Native calls may dispatch callbacks, so no state borrow
    // is held across those calls.
    unsafe {
        if GetWindowSubclass(handle, Some(frame_guard), FRAME_SUBCLASS, &mut data) == 0 {
            return Err("Foco do dock indisponível.".into());
        }
        let state = data as *const FrameGuard;
        if (*state).focusable.get() == focusable {
            return Ok(());
        }
        let foreground = GetForegroundWindow();
        let extended = GetWindowLongW(handle, GWL_EXSTYLE) as u32;
        let next = if focusable {
            extended & !WS_EX_NOACTIVATE
        } else {
            extended | WS_EX_NOACTIVATE
        };
        (*state).focusable.set(focusable);
        if !update_style(handle, GWL_EXSTYLE, next) {
            (*state).focusable.set(!focusable);
            return Err("Não foi possível alterar o foco do dock.".into());
        }
        if focusable && foreground != handle {
            (*state).previous_foreground.set(foreground);
        } else if !focusable {
            let previous = (*state).previous_foreground.replace(std::ptr::null_mut());
            if !previous.is_null() && foreground == handle {
                SetForegroundWindow(previous);
            }
        }
    }
    Ok(())
}

pub(super) fn set_interacting(app: &tauri::AppHandle, active: bool) -> Result<(), String> {
    let window = app
        .get_webview_window(LABEL)
        .ok_or("Assistente flutuante indisponível.")?;
    on_window_thread(&window, move |window| {
        if active
            && !window
                .app_handle()
                .state::<CompanionState>()
                .expanded
                .load(Ordering::SeqCst)
        {
            return Ok(());
        }
        let handle = window.hwnd().map_err(|error| error.to_string())?.0 as HWND;
        set_native_focusable(handle, active)?;
        if active {
            window.set_focus().map_err(|error| error.to_string())?;
            window
                .as_ref()
                .set_focus()
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    })
}

pub(super) fn on_focus_lost(window: &tauri::Window) {
    let Ok(handle) = window.hwnd() else { return };
    // Winit reports a host focus loss when the CEF child receives keyboard focus.
    // SAFETY: The read-only query compares two native window handles.
    if std::ptr::eq(unsafe { GetForegroundWindow() }, handle.0) {
        return;
    }
    let app = window.app_handle();
    let _ = set_interacting(app, false);
    collapse_on_external_interaction(app);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RoundedRect {
    bounds: [i32; 4],
    diameter: i32,
}

impl RoundedRect {
    fn new([x, y, width, height]: [f64; 4], scale: f64) -> Self {
        let [left, top, right, bottom] =
            [x, y, x + width, y + height].map(|edge| (edge * scale).round() as i32);
        // Tailwind rounded-2xl is 16 logical px. GDI takes the full diameter.
        let diameter = ((32.0 * scale).round() as i32)
            .min(right - left)
            .min(bottom - top);
        Self {
            bounds: [left, top, right, bottom],
            diameter,
        }
    }

    fn create(self) -> HRGN {
        let [left, top, right, bottom] = self.bounds;
        // SAFETY: The bounds and corner rectangle are passed by value.
        unsafe { CreateRoundRectRgn(left, top, right, bottom, self.diameter, self.diameter) }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Clip {
    rail: RoundedRect,
    panel: Option<RoundedRect>,
}

impl Clip {
    fn new(geometry: &Geometry, scale: f64) -> Self {
        let (rail, panel) = dock::clip_rects(geometry);
        Self {
            rail: RoundedRect::new(rail, scale),
            panel: panel.map(|panel| RoundedRect::new(panel, scale)),
        }
    }

    fn apply(self, handle: HWND) -> Result<(), String> {
        const ERROR: &str = "Não foi possível atualizar a área visual do dock.";
        let region = self.rail.create();
        if region.is_null() {
            return Err(ERROR.into());
        }
        // SAFETY: The regions belong to this thread until SetWindowRgn succeeds.
        // On success the operating system takes ownership of the combined region.
        unsafe {
            if let Some(panel) = self.panel {
                let panel_region = panel.create();
                if panel_region.is_null() {
                    DeleteObject(region);
                    return Err(ERROR.into());
                }
                let kind = CombineRgn(region, region, panel_region, RGN_OR);
                DeleteObject(panel_region);
                if kind == 0 {
                    DeleteObject(region);
                    return Err(ERROR.into());
                }
            }
            if SetWindowRgn(handle, region, 1) == 0 {
                DeleteObject(region);
                return Err(ERROR.into());
            }
        }
        Ok(())
    }
}

pub(super) fn set_geometry(
    window: &tauri::WebviewWindow,
    placement: &Placement,
    scale: f64,
) -> Result<(), String> {
    let state = window.app_handle().state::<CompanionState>();
    let handle = window.hwnd().map_err(|error| error.to_string())?.0 as HWND;
    let clip = Clip::new(&placement.geometry, scale);
    let previous = *state
        .windows
        .clip
        .lock()
        .map_err(|_| "Área visual do dock indisponível.")?;
    // SAFETY: This is the companion HWND on its owner thread. A single
    // nonactivating bounds update moves and sizes the whole Chromium surface.
    unsafe {
        let mut bounds = RECT::default();
        if GetWindowRect(handle, &mut bounds) == 0 {
            return Err("Posição do dock indisponível.".into());
        }
        let position = placement.position;
        let width = placement.size.width as i32;
        let height = placement.size.height as i32;
        let moved = bounds.left != position.x || bounds.top != position.y;
        let resized = bounds.right - bounds.left != width || bounds.bottom - bounds.top != height;
        if (moved || resized)
            && SetWindowPos(
                handle,
                std::ptr::null_mut(),
                position.x,
                position.y,
                width,
                height,
                NO_ACTIVATE_FRAME,
            ) == 0
        {
            return Err("Não foi possível posicionar o dock.".into());
        }
    }
    if previous != Some(clip) {
        clip.apply(handle)?;
        *state
            .windows
            .clip
            .lock()
            .map_err(|_| "Área visual do dock indisponível.")? = Some(clip);
    }
    if !placement.geometry.expanded {
        set_native_focusable(handle, false)?;
    }
    Ok(())
}

fn cursor() -> Option<POINT> {
    let mut cursor = POINT::default();
    // SAFETY: GetCursorPos writes physical coordinates to a live stack value.
    (unsafe { GetCursorPos(&mut cursor) } != 0).then_some(cursor)
}

fn button_pressed(button: u16) -> bool {
    // SAFETY: This read-only API accepts the Win32 virtual-key values below.
    unsafe { GetAsyncKeyState(i32::from(button)) & i16::MIN != 0 }
}

fn primary_cursor() -> (bool, Option<i32>) {
    // SAFETY: SM_SWAPBUTTON is a read-only system setting. Key state uses physical buttons.
    let primary = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 {
        VK_RBUTTON
    } else {
        VK_LBUTTON
    };
    if !button_pressed(primary) {
        return (false, None);
    }
    let y = cursor().map(|cursor| cursor.y);
    (button_pressed(primary), y)
}

fn physical_drag_origin(pointer_y: f64, rail: &Geometry, top: i32, scale: f64) -> Option<f64> {
    (rail.compact_y..rail.compact_y + rail.compact_height)
        .contains(&pointer_y)
        .then(|| f64::from(top) + (pointer_y * scale).round())
}

pub(super) fn start_drag(app: &tauri::AppHandle, pointer_y: Option<f64>) -> Result<(), String> {
    let window = app
        .get_webview_window(LABEL)
        .ok_or("Assistente flutuante indisponível.")?;
    on_window_thread(&window, move |window| {
        let app = window.app_handle();
        let state = app.state::<CompanionState>();
        if state.dragging.load(Ordering::SeqCst) {
            return Ok(());
        }
        let (held, initial_cursor) = primary_cursor();
        if pointer_y.is_none() && !held {
            return Ok(());
        }
        let screen = dock_screen(window)?;
        let start = if let Some(pointer_y) = pointer_y {
            let rail = dock::placement(screen, &dock::layout(app), false).geometry;
            let handle = window.hwnd().map_err(|error| error.to_string())?.0 as HWND;
            let mut bounds = RECT::default();
            // SAFETY: The live companion HWND and stack RECT belong to this call.
            if unsafe { GetWindowRect(handle, &mut bounds) } == 0 {
                return Err("Posição do dock indisponível.".into());
            }
            let origin = physical_drag_origin(pointer_y, &rail, bounds.top, screen.scale)
                .ok_or("Posição inicial do arraste inválida.")?;
            initial_cursor
                .map(f64::from)
                .filter(|current| held && (current - origin).abs() <= 1.0)
                .unwrap_or(origin)
        } else {
            f64::from(initial_cursor.ok_or("Posição do cursor indisponível.")?)
        };
        *state
            .windows
            .drag_released_at
            .lock()
            .map_err(|_| "Arraste do dock indisponível.")? = (!held).then(Instant::now);
        dock::start_drag(app, screen, start)?;
        sample_drag(app);
        state.pointer_wake.notify_one();
        Ok(())
    })
}

#[derive(Debug, Eq, PartialEq)]
enum DragSample {
    Move(i32),
    Waiting,
    Finish,
}

fn drag_sample(
    released_at: &mut Option<Instant>,
    now: Instant,
    held: bool,
    cursor_y: Option<i32>,
) -> DragSample {
    if released_at.is_none() && held {
        return cursor_y.map_or(DragSample::Waiting, DragSample::Move);
    }
    let released_at = *released_at.get_or_insert(now);
    // Give a queued browser pointerup time to deliver its exact gesture delta.
    if now.duration_since(released_at) >= DRAG_RELEASE_GRACE {
        DragSample::Finish
    } else {
        DragSample::Waiting
    }
}

fn sample_drag(app: &tauri::AppHandle) {
    let state = app.state::<CompanionState>();
    if !state.dragging.load(Ordering::SeqCst) {
        return;
    }
    let Ok(mut released_at) = state.windows.drag_released_at.lock() else {
        return;
    };
    let (held, cursor_y) = if released_at.is_none() {
        primary_cursor()
    } else {
        (false, None)
    };
    let sample = drag_sample(&mut released_at, Instant::now(), held, cursor_y);
    drop(released_at);
    match sample {
        DragSample::Move(y) => dock::move_drag(app, f64::from(y)),
        DragSample::Finish => finish_drag(app),
        DragSample::Waiting => {}
    }
}

fn update_drag(window: &tauri::WebviewWindow) -> Result<(), String> {
    on_window_thread(window, |window| {
        sample_drag(window.app_handle());
        Ok(())
    })
}

pub(super) fn finish_from_renderer(app: &tauri::AppHandle, delta_y: Option<f64>) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = on_window_thread(&window, move |window| {
            let app = window.app_handle();
            let state = app.state::<CompanionState>();
            if state.dragging.load(Ordering::SeqCst) {
                if let Some(delta_y) = delta_y.filter(|delta| delta.is_finite()) {
                    dock::move_drag_by(app, delta_y);
                    finish_drag(app);
                } else {
                    sample_drag(app);
                }
            }
            Ok(())
        });
    }
}

fn cursor_in_clip(handle: HWND) -> bool {
    let Some(point) = cursor() else { return true };
    // SAFETY: Win32 copies the HWND's region into a GDI allocation owned by
    // this function. Screen coordinates are relative to the full window.
    unsafe {
        let mut bounds = RECT::default();
        let region = CreateRectRgn(0, 0, 0, 0);
        if region.is_null() {
            return true;
        }
        let inside = GetWindowRect(handle, &mut bounds) == 0
            || GetWindowRgn(handle, region) == 0
            || PtInRegion(region, point.x - bounds.left, point.y - bounds.top) != 0;
        DeleteObject(region);
        inside
    }
}

pub(super) fn start_pointer_watch(app: &tauri::AppHandle) {
    let state = app.state::<CompanionState>();
    if !state.pointer_worker_started.swap(true, Ordering::SeqCst) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let mut foreground = 0;
            let mut pressed = false;
            let mut next_visibility = Instant::now();
            loop {
                let state = app.state::<CompanionState>();
                while !state.enabled.load(Ordering::SeqCst)
                    || !(state.expanded.load(Ordering::SeqCst)
                        || state.dragging.load(Ordering::SeqCst)
                        || state.windows.show_requested.load(Ordering::SeqCst)
                        || state.windows.refresh_requested.load(Ordering::SeqCst))
                {
                    state.pointer_wake.notified().await;
                    // SAFETY: The read-only query returns the active window handle.
                    foreground = unsafe { GetForegroundWindow() } as usize;
                    pressed = [VK_LBUTTON, VK_MBUTTON, VK_RBUTTON]
                        .into_iter()
                        .any(button_pressed);
                }
                let Some(window) = app.get_webview_window(LABEL) else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                let Ok(handle) = window.hwnd() else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                let handle = handle.0 as usize;
                let dragging = state.dragging.load(Ordering::SeqCst);
                let expanded = state.expanded.load(Ordering::SeqCst);
                if dragging {
                    let _ = update_drag(&window);
                }
                if state
                    .windows
                    .refresh_requested
                    .swap(false, Ordering::SeqCst)
                {
                    if let Err(error) = apply_current_geometry(&window) {
                        if let Ok(mut stored) = state.error.lock() {
                            *stored = Some(error);
                        }
                    }
                }
                // SAFETY: The read-only query does not dereference the HWND.
                let next_foreground = unsafe { GetForegroundWindow() } as usize;
                let now = Instant::now();
                if now >= next_visibility && state.windows.show_requested.load(Ordering::SeqCst) {
                    next_visibility = now + FULLSCREEN_POLL;
                    if visibility_change(handle as HWND, next_foreground as HWND).is_some() {
                        let _ = on_window_thread(&window, |window| {
                            let state = window.app_handle().state::<CompanionState>();
                            if state.enabled.load(Ordering::SeqCst)
                                && state.windows.show_requested.load(Ordering::SeqCst)
                            {
                                update_visibility(window)?;
                            }
                            Ok(())
                        });
                    }
                }
                let next_pressed = [VK_LBUTTON, VK_MBUTTON, VK_RBUTTON]
                    .into_iter()
                    .any(button_pressed);
                let changed_app = next_foreground != 0
                    && next_foreground != foreground
                    && next_foreground != handle;
                let outside =
                    expanded && next_pressed && !pressed && !cursor_in_clip(handle as HWND);
                if expanded && !dragging && (changed_app || outside) {
                    collapse_on_external_interaction(&app);
                }
                foreground = next_foreground;
                pressed = next_pressed;
                let interval = if dragging || expanded {
                    Duration::from_millis(25)
                } else {
                    FULLSCREEN_POLL
                };
                tokio::select! {
                    _ = tokio::time::sleep(interval) => {},
                    _ = state.pointer_wake.notified() => {},
                }
            }
        });
    }
    state.pointer_wake.notify_one();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Input::KeyboardAndMouse::{GetActiveWindow, GetFocus},
            Shell::{DefSubclassProc, GetWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, GetClientRect, GetWindowLongW, IsWindowVisible,
                SendMessageW, SetWindowLongW, SetWindowPos, ShowWindow, GWL_EXSTYLE, GWL_STYLE,
                SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_SHOWNA, WM_NCDESTROY, WS_EX_NOACTIVATE,
                WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW,
            },
        },
    };

    #[test]
    fn fullscreen_covers_the_dock_display_including_the_taskbar_area() {
        let primary = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let secondary = RECT {
            left: -1600,
            top: -180,
            right: 0,
            bottom: 720,
        };
        let work_area = RECT {
            bottom: 1032,
            ..primary
        };
        assert!(fills_monitor(primary, primary, false));
        assert!(fills_monitor(secondary, secondary, false));
        assert!(!fills_monitor(primary, secondary, false));
        assert!(!fills_monitor(work_area, primary, false));
        assert!(!fills_monitor(primary, primary, true));
    }

    #[test]
    fn fullscreen_hides_the_dock_and_restores_it_without_activation() {
        assert_eq!(visibility_command(true, Some(true)), Some(SW_HIDE));
        assert_eq!(visibility_command(false, Some(true)), None);
        assert_eq!(visibility_command(false, Some(false)), Some(SW_SHOWNA));
        assert_eq!(visibility_command(true, Some(false)), None);
        assert_eq!(visibility_command(false, None), None);
        assert_eq!(
            fullscreen_on_dock_monitor(null_mut(), null_mut()),
            Some(false)
        );
    }

    struct NativeWindow(HWND);

    impl NativeWindow {
        fn create(width: i32, height: i32) -> Self {
            let class = "STATIC\0".encode_utf16().collect::<Vec<_>>();
            // SAFETY: This test creates and owns an offscreen native window.
            let handle = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                    class.as_ptr(),
                    null(),
                    WS_OVERLAPPEDWINDOW,
                    -32000,
                    -32000,
                    width,
                    height,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null(),
                )
            };
            assert!(!handle.is_null(), "Native test window creation failed");
            Self(handle)
        }
    }

    impl Drop for NativeWindow {
        fn drop(&mut self) {
            // SAFETY: This test created the window on the current thread.
            unsafe { DestroyWindow(self.0) };
        }
    }

    unsafe extern "system" fn observe_destroy(
        handle: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        data: usize,
    ) -> LRESULT {
        // SAFETY: The stack cell outlives the test window, and the callback
        // runs synchronously on its owner thread during DestroyWindow.
        unsafe {
            if message == WM_NCDESTROY {
                let mut reference = 0;
                let removed =
                    GetWindowSubclass(handle, Some(frame_guard), FRAME_SUBCLASS, &mut reference)
                        == 0;
                (*(data as *const Cell<bool>)).set(removed);
            }
            DefSubclassProc(handle, message, wparam, lparam)
        }
    }

    #[test]
    fn companion_frame_stays_absent_after_native_style_and_geometry_updates() {
        let removed = Cell::new(false);
        // SAFETY: All calls operate on this test-owned, offscreen window.
        // No installed Jarvis window or system input is modified.
        unsafe {
            let active = GetActiveWindow();
            let focus = GetFocus();
            let window = NativeWindow::create(320, 180);
            let handle = window.0;
            let styles = GetWindowLongW(handle, GWL_STYLE) as u32;
            let preserved = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
            let extended = GetWindowLongW(handle, GWL_EXSTYLE) as u32 & preserved;
            assert_ne!(
                styles & FRAME_STYLES,
                0,
                "Regression requires caption styles"
            );
            assert_ne!(
                SetWindowSubclass(
                    handle,
                    Some(observe_destroy),
                    2,
                    std::ptr::from_ref(&removed) as usize,
                ),
                0
            );
            install_frame_guard(handle, None).unwrap();
            assert_eq!(GetWindowLongW(handle, GWL_STYLE) as u32 & FRAME_STYLES, 0);
            for index in 0..8 {
                // Winit reapplies its ordinary top-level styles on flag updates.
                SetWindowLongW(handle, GWL_STYLE, styles as i32);
                SetWindowLongW(handle, GWL_EXSTYLE, (extended & !WS_EX_NOACTIVATE) as i32);
                assert_eq!(GetWindowLongW(handle, GWL_STYLE) as u32 & FRAME_STYLES, 0);
                assert_ne!(
                    SetWindowPos(
                        handle,
                        null_mut(),
                        -32000 + index,
                        -32000 + index,
                        320 + index,
                        180 + index,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    ),
                    0
                );
                ShowWindow(handle, SW_SHOWNA);
                assert_ne!(IsWindowVisible(handle), 0);
                assert_eq!(GetWindowLongW(handle, GWL_STYLE) as u32 & FRAME_STYLES, 0);
                assert_eq!(
                    GetWindowLongW(handle, GWL_EXSTYLE) as u32 & preserved,
                    extended
                );
                let mut bounds = std::mem::zeroed();
                assert_ne!(GetWindowRect(handle, &mut bounds), 0);
                assert_eq!([bounds.left, bounds.top], [-32000 + index, -32000 + index]);
                assert_eq!(
                    [bounds.right - bounds.left, bounds.bottom - bounds.top],
                    [320 + index, 180 + index]
                );
                assert_ne!(GetClientRect(handle, &mut bounds), 0);
                assert_eq!([bounds.right, bounds.bottom], [320 + index, 180 + index]);
                assert_eq!(GetActiveWindow(), active);
                assert_eq!(GetFocus(), focus);
                assert_eq!(
                    SendMessageW(handle, WM_MOUSEACTIVATE, 0, 0),
                    MA_NOACTIVATE as LRESULT
                );
                ShowWindow(handle, SW_HIDE);
                assert_eq!(IsWindowVisible(handle), 0);
            }
            set_native_focusable(handle, true).unwrap();
            assert_eq!(
                GetWindowLongW(handle, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE,
                0
            );
            SetWindowLongW(handle, GWL_EXSTYLE, extended as i32);
            assert_eq!(
                GetWindowLongW(handle, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE,
                0
            );
            set_native_focusable(handle, false).unwrap();
            assert_eq!(
                GetWindowLongW(handle, GWL_EXSTYLE) as u32 & preserved,
                extended
            );
            drop(window);
            assert!(
                removed.get(),
                "Frame subclass must remove itself before native cleanup"
            );
        }
    }

    #[test]
    fn monitor_stays_with_the_dock_until_removed() {
        fn name<'a>(display: &'a Option<&'static str>) -> Option<&'a str> {
            *display
        }
        let primary = Some("primary");
        let secondary = Some("secondary");
        let displays = [primary, secondary];
        assert_eq!(
            tracked_monitor(&displays, None, Some(&primary), name),
            Some(&primary)
        );
        assert_eq!(
            tracked_monitor(&displays, secondary, Some(&primary), name),
            Some(&secondary)
        );
        assert_eq!(
            tracked_monitor(&[primary], secondary, Some(&primary), name),
            Some(&primary)
        );
        assert_eq!(
            tracked_monitor(&[secondary], None, None, name),
            Some(&secondary)
        );
        assert!(tracked_monitor(&[], secondary, None, name).is_none());
    }

    #[test]
    fn queued_drag_uses_the_initial_client_position_at_the_dock_dpi() {
        let screen = Screen {
            x: -1920,
            y: -840,
            width: 1920,
            height: 1080,
            scale: 1.25,
            ..Screen::default()
        };
        let placement = dock::placement(screen, &dock::Preferences::default(), false);
        let rail = &placement.geometry;
        let client_y = rail.compact_y + 14.0;
        let top = placement.position.y - 3;
        assert_eq!(
            physical_drag_origin(client_y, rail, top, screen.scale),
            Some(f64::from(top) + (client_y * 1.25).round())
        );
        for invalid_y in [
            rail.compact_y - 1.0,
            rail.compact_y + rail.compact_height,
            f64::NAN,
            f64::INFINITY,
        ] {
            assert_eq!(
                physical_drag_origin(invalid_y, rail, top, screen.scale),
                None
            );
        }
    }

    #[test]
    fn release_fallback_only_uses_samples_taken_while_primary_button_was_held() {
        let now = Instant::now();
        let mut released_at = None;
        assert_eq!(
            drag_sample(&mut released_at, now, true, Some(300)),
            DragSample::Move(300)
        );
        // A cursor sampled across the release, or after a second press, belongs outside this drag.
        assert_eq!(
            drag_sample(&mut released_at, now, false, Some(400)),
            DragSample::Waiting
        );
        assert_eq!(
            drag_sample(
                &mut released_at,
                now + Duration::from_millis(25),
                true,
                Some(500)
            ),
            DragSample::Waiting
        );
        assert_eq!(
            drag_sample(&mut released_at, now + DRAG_RELEASE_GRACE, false, None),
            DragSample::Finish
        );
    }

    #[test]
    fn native_clip_leaves_the_gap_and_rail_padding_click_through() {
        let window = NativeWindow::create(900, 1200);
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let screen = Screen {
                x: -2000,
                y: 48,
                width: 1600,
                height: 1500,
                scale,
                ..Screen::default()
            };
            for side in [dock::Side::Left, dock::Side::Right] {
                for vertical_position in [0, 5000, 10_000] {
                    let prefs = dock::Preferences {
                        side,
                        vertical_position,
                        ..dock::Preferences::default()
                    };
                    let expanded = dock::placement(screen, &prefs, true);
                    let expanded_clip = Clip::new(&expanded.geometry, scale);
                    let [rail_left, rail_top, rail_right, rail_bottom] = expanded_clip.rail.bounds;
                    let [panel_left, _, panel_right, _] = expanded_clip.panel.unwrap().bounds;
                    let gap = match side {
                        dock::Side::Left => rail_right..panel_left,
                        dock::Side::Right => panel_right..rail_left,
                    };
                    assert_eq!(gap.len(), (8.0 * scale).round() as usize);
                    for is_expanded in [false, true] {
                        let layout = dock::placement(screen, &prefs, is_expanded);
                        Clip::new(&layout.geometry, scale).apply(window.0).unwrap();
                        // SAFETY: The region is copied from this test's window and
                        // released here. All samples are window-local physical pixels.
                        unsafe {
                            let region = CreateRectRgn(0, 0, 0, 0);
                            assert!(!region.is_null());
                            assert_ne!(GetWindowRgn(window.0, region), 0);
                            let rail_x = (rail_left + rail_right) / 2;
                            let rail_y = (rail_top + rail_bottom) / 2;
                            assert_ne!(PtInRegion(region, rail_x, rail_y), 0);
                            assert_eq!(PtInRegion(region, rail_left, rail_top), 0);
                            assert_eq!(PtInRegion(region, rail_x, rail_bottom), 0);
                            for x in gap.clone() {
                                assert_eq!(PtInRegion(region, x, rail_y), 0);
                            }
                            assert_eq!(
                                PtInRegion(region, (panel_left + panel_right) / 2, rail_y) != 0,
                                is_expanded
                            );
                            DeleteObject(region);
                        }
                    }
                }
            }
        }
    }
}
