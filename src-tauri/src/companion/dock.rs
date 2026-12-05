//! Shortcuts and the chat scope of the floating macOS dock.
use super::*;
use crate::bots::{self, BotChatTarget};
use serde::Deserialize;
use tauri::State;

#[cfg(any(target_os = "macos", test))]
const RAIL_WIDTH: f64 = 52.0;
#[cfg(any(target_os = "macos", test))]
const BUTTON_HEIGHT: f64 = 44.0;
#[cfg(any(target_os = "macos", test))]
const DRAG_HANDLE_HEIGHT: f64 = 18.0;
#[cfg(any(target_os = "macos", test))]
const PANEL_WIDTH: f64 = 372.0;
#[cfg(any(target_os = "macos", test))]
const PANEL_HEIGHT: f64 = 570.0;
#[cfg(any(target_os = "macos", test))]
const EDGE_GAP: f64 = 8.0;
const POSITION_MAX: u16 = 10_000;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Side {
    Left,
    #[default]
    Right,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub(crate) struct Preferences {
    pub(crate) side: Side,
    pub(crate) targets: Vec<BotChatTarget>,
    pub(crate) vertical_position: u16,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            side: Side::Right,
            targets: vec![BotChatTarget::Bot(bots::PRIMARY_BOT_ID.into())],
            vertical_position: POSITION_MAX / 2,
        }
    }
}

impl Preferences {
    fn validate(&self) -> Result<(), String> {
        if self.vertical_position > POSITION_MAX {
            return Err("Posição vertical do dock inválida.".into());
        }
        let mut seen = std::collections::HashSet::new();
        for target in &self.targets {
            let (kind, id) = match target {
                BotChatTarget::Bot(id) => ("bot", id),
                BotChatTarget::Group(id) => ("group", id),
            };
            if id.is_empty()
                || id.len() > 128
                || id.chars().any(char::is_control)
                || !seen.insert((kind, id))
            {
                return Err("A lista de atalhos do dock é inválida.".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Selection {
    target: BotChatTarget,
    conversation_id: String,
}

pub(crate) fn layout(app: &tauri::AppHandle) -> Preferences {
    let preferences = app.state::<crate::desktop::DesktopState>().companion_dock();
    #[cfg(target_os = "macos")]
    if let Some(drag) = app
        .state::<CompanionState>()
        .dock_drag
        .lock()
        .ok()
        .and_then(|drag| *drag)
    {
        return Preferences {
            vertical_position: drag.position,
            ..preferences
        };
    }
    preferences
}

#[cfg(any(target_os = "macos", test))]
fn vertical_space(screen: Screen, prefs: &Preferences) -> (f64, f64) {
    let available = (f64::from(screen.height) / screen.scale - EDGE_GAP * 2.0).max(1.0);
    let rail = (BUTTON_HEIGHT * (prefs.targets.len() + 1) as f64 + 12.0 + DRAG_HANDLE_HEIGHT)
        .min(available);
    (available, rail)
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn placement(screen: Screen, prefs: &Preferences, expanded: bool) -> Placement {
    let scale = screen.scale;
    let available_width = (f64::from(screen.width) / scale - EDGE_GAP * 2.0).max(1.0);
    let (available_height, rail_height) = vertical_space(screen, prefs);
    let rail_width = RAIL_WIDTH.min(available_width);
    // Keep the Chromium backing surface in place while the renderer reveals the panel.
    let width = (rail_width + EDGE_GAP + PANEL_WIDTH).min(available_width);
    let height = PANEL_HEIGHT.max(rail_height).min(available_height);
    let physical = PhysicalSize::new(
        (width * scale).round() as u32,
        (height * scale).round() as u32,
    );
    let offset = (EDGE_GAP * scale).round() as i32;
    let x = if prefs.side == Side::Right {
        screen.x + (screen.width.saturating_sub(physical.width)) as i32 - offset
    } else {
        screen.x + offset
    };
    let rail_top = (available_height - rail_height)
        * f64::from(prefs.vertical_position.min(POSITION_MAX))
        / f64::from(POSITION_MAX);
    let centered_rail = (height - rail_height) / 2.0;
    let host_top = (rail_top - centered_rail).clamp(0.0, available_height - height);
    let host_offset = (host_top * scale).round() as i32;
    let y = screen.y + offset + host_offset;
    let compact_x = if prefs.side == Side::Right {
        width - rail_width
    } else {
        0.0
    };
    let compact_y = (rail_top - f64::from(host_offset) / scale).clamp(0.0, height - rail_height);
    let (surface_x, surface_y, surface_width, surface_height) = if expanded {
        (0.0, 0.0, width, height)
    } else {
        (compact_x, compact_y, rail_width, rail_height)
    };
    Placement {
        anchor: CompanionPosition { x, y },
        position: PhysicalPosition::new(x, y),
        size: physical,
        geometry: Geometry {
            expanded,
            bubble: false,
            width,
            height,
            robot_side: if prefs.side == Side::Right {
                "right"
            } else {
                "left"
            },
            robot_vertical: "top",
            compact_x,
            compact_y,
            compact_width: rail_width,
            compact_height: rail_height,
            surface_x,
            surface_y,
            surface_width,
            surface_height,
            notch_width: 0.0,
            notch_height: 0.0,
            header_height: BUTTON_HEIGHT,
            drag_axis: "vertical",
        },
    }
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy)]
pub(super) struct Drag {
    start_y: f64,
    initial_position: u16,
    position: u16,
    travel: f64,
}

#[cfg(any(target_os = "macos", test))]
impl Drag {
    fn new(screen: Screen, prefs: &Preferences, mouse_y: f64) -> Self {
        let (available, rail) = vertical_space(screen, prefs);
        Self {
            start_y: mouse_y,
            initial_position: prefs.vertical_position,
            position: prefs.vertical_position,
            travel: available - rail,
        }
    }

    fn moved(&mut self, mouse_y: f64) -> bool {
        if self.travel <= 0.0 || !mouse_y.is_finite() {
            return false;
        }
        // AppKit's pointer coordinates increase upward.
        let delta = (self.start_y - mouse_y) / self.travel * f64::from(POSITION_MAX);
        let next = (f64::from(self.initial_position) + delta)
            .round()
            .clamp(0.0, f64::from(POSITION_MAX)) as u16;
        let changed = next != self.position;
        self.position = next;
        changed
    }
}

#[cfg(target_os = "macos")]
pub(super) fn start_drag(
    app: &tauri::AppHandle,
    screen: Screen,
    mouse_y: f64,
) -> Result<(), String> {
    let state = app.state::<CompanionState>();
    if state.dragging.load(Ordering::SeqCst) {
        return Ok(());
    }
    let drag = Drag::new(screen, &layout(app), mouse_y);
    *state
        .dock_drag
        .lock()
        .map_err(|_| "Arraste do dock indisponível.")? = Some(drag);
    state.dragging.store(true, Ordering::SeqCst);
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn move_drag(app: &tauri::AppHandle, mouse_y: f64) {
    let state = app.state::<CompanionState>();
    let changed = state
        .dock_drag
        .lock()
        .is_ok_and(|mut drag| drag.as_mut().is_some_and(|drag| drag.moved(mouse_y)));
    if changed {
        let _ = apply_geometry(app, state.expanded.load(Ordering::SeqCst));
    }
}

#[cfg(target_os = "macos")]
pub(super) fn finish_drag(app: &tauri::AppHandle) {
    let state = app.state::<CompanionState>();
    let drag = state.dock_drag.lock().ok().and_then(|mut drag| drag.take());
    if let Some(drag) = drag.filter(|drag| drag.position != drag.initial_position) {
        let desktop = app.state::<crate::desktop::DesktopState>();
        match desktop.save_companion_dock_vertical_position(drag.position) {
            Ok(preferences) => {
                let _ = app.emit_to(LABEL, "companion:dock-changed", preferences);
            }
            Err(error) => {
                let _ = apply_geometry(app, state.expanded.load(Ordering::SeqCst));
                let _ = app.emit_to(LABEL, "companion:dock-position-error", error);
            }
        }
    }
}

#[tauri::command]
pub(crate) fn get_companion_dock(app: tauri::AppHandle) -> Preferences {
    layout(&app)
}

#[tauri::command]
pub(crate) fn save_companion_dock(
    app: tauri::AppHandle,
    preferences: Preferences,
) -> Result<Preferences, String> {
    preferences.validate()?;
    app.state::<crate::desktop::DesktopState>()
        .save_companion_dock(preferences.clone())?;
    let state = app.state::<CompanionState>();
    let mut selected = state
        .dock_selection
        .lock()
        .map_err(|_| "Conversa do dock indisponível.")?;
    if selected
        .as_ref()
        .is_some_and(|active| !preferences.targets.contains(&active.target))
    {
        *selected = None;
    }
    drop(selected);
    if app.get_webview_window(LABEL).is_some() {
        apply_geometry(&app, state.expanded.load(Ordering::SeqCst))?;
    }
    let _ = app.emit_to(LABEL, "companion:dock-changed", &preferences);
    Ok(preferences)
}

#[tauri::command]
pub(crate) async fn open_companion_dock_chat(
    app: tauri::AppHandle,
    state: State<'_, crate::persistence::AppState>,
    target: BotChatTarget,
) -> Result<String, String> {
    if !layout(&app).targets.contains(&target) {
        return Err("Adicione a conversa ao dock para abri-la.".into());
    }
    let conversation_id = bots::open_bot_conversation(app.clone(), state, target.clone())
        .await
        .map_err(|error| error.to_string())?;
    let preferences = layout(&app);
    let companion = app.state::<CompanionState>();
    if !preferences.targets.contains(&target) {
        return Err("A conversa foi removida do dock.".into());
    }
    *companion
        .dock_selection
        .lock()
        .map_err(|_| "Conversa do dock indisponível.")? = Some(Selection {
        target,
        conversation_id: conversation_id.clone(),
    });
    Ok(conversation_id)
}

pub(crate) fn scoped_command(command: &str) -> bool {
    matches!(
        command,
        "subscribe_chat"
            | "get_chat_history"
            | "start_agent_turn"
            | "cancel_agent_turn"
            | "get_workflow"
            | "get_workflow_transcript"
            | "get_chat_tool_call"
            | "list_chat_reactions"
            | "set_chat_reaction"
            | "companion_open_conversation"
            | "answer_agent_question"
            | "pause_agent_question"
            | "answer_workflow_question"
            | "pause_workflow_question"
    )
}

pub(crate) fn command_targets_selection(
    app: &tauri::AppHandle,
    payload: &tauri::ipc::InvokeBody,
) -> bool {
    let tauri::ipc::InvokeBody::Json(payload) = payload else {
        return false;
    };
    let Some(id) = payload
        .get("conversationId")
        .and_then(serde_json::Value::as_str)
    else {
        return false;
    };
    app.state::<CompanionState>()
        .dock_selection
        .lock()
        .is_ok_and(|selected| {
            selected
                .as_ref()
                .is_some_and(|selection| selection.conversation_id == id)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_moves_only_the_vertical_anchor_within_the_visible_screen() {
        let screen = Screen {
            x: -1440,
            y: 32,
            width: 1440,
            height: 720,
            scale: 1.0,
            ..Screen::default()
        };
        let mut prefs = Preferences::default();
        let centered = placement(screen, &prefs, true);
        let mut drag = Drag::new(screen, &prefs, 400.0);
        assert!(!drag.moved(400.0));
        assert!(drag.moved(450.0));
        let aimed_y = centered.position.y as f64 + centered.geometry.compact_y - 50.0;
        for (mouse_y, expected) in [
            (450.0, aimed_y),
            (2_000.0, screen.y as f64 + EDGE_GAP),
            (
                -2_000.0,
                (screen.y + screen.height as i32) as f64
                    - EDGE_GAP
                    - centered.geometry.compact_height,
            ),
        ] {
            drag.moved(mouse_y);
            prefs.vertical_position = drag.position;
            let rail = placement(screen, &prefs, false);
            let panel = placement(screen, &prefs, true);
            assert!((rail.position.y as f64 + rail.geometry.compact_y - expected).abs() < 0.1);
            assert_eq!(rail.position.x, centered.position.x);
            assert_eq!(rail.position, panel.position);
            assert_eq!(rail.size, panel.size);
            assert!(panel.position.y >= screen.y);
            assert!(panel.position.y + panel.size.height as i32 <= screen.y + screen.height as i32);
        }
        assert_eq!(prefs.vertical_position, POSITION_MAX);
    }

    #[test]
    fn dock_reveals_the_panel_without_moving_the_window_or_capturing_clicks_when_closed() {
        let screen = Screen {
            x: -1440,
            y: 32,
            width: 1440,
            height: 800,
            scale: 1.0,
            ..Screen::default()
        };
        for side in [Side::Left, Side::Right] {
            let prefs = Preferences {
                side,
                ..Preferences::default()
            };
            let rail = placement(screen, &prefs, false);
            let panel = placement(screen, &prefs, true);
            assert_eq!(
                (2 * rail.position.y + rail.size.height as i32
                    - 2 * screen.y
                    - screen.height as i32)
                    .abs(),
                0
            );
            assert_eq!(rail.position, panel.position);
            assert_eq!(rail.size, panel.size);
            let hit = |placement: &Placement| {
                let geometry = &placement.geometry;
                [
                    geometry.surface_x,
                    geometry.surface_y,
                    geometry.surface_width,
                    geometry.surface_height,
                ]
            };
            assert_eq!(
                hit(&rail),
                [
                    rail.geometry.compact_x,
                    rail.geometry.compact_y,
                    RAIL_WIDTH,
                    rail.geometry.compact_height
                ]
            );
            assert!(!contains_point(
                hit(&rail),
                [panel.geometry.width / 2.0, panel.geometry.height / 2.0]
            ));
            assert!(contains_point(
                hit(&panel),
                [panel.geometry.width / 2.0, panel.geometry.height / 2.0]
            ));
            assert!(panel.position.x >= screen.x);
            assert!(panel.position.x + panel.size.width as i32 <= 0);
        }
        let prefs = Preferences {
            side: Side::Left,
            targets: vec![BotChatTarget::Bot("bot".into()); 2],
            ..Preferences::default()
        };
        assert!(prefs.validate().is_err());
    }
}
