# PLAN-FEAT-windows-bot-dock

> - **Created** 2026-12-06
> - **Type** FEAT
> - **Status** Verified in the installed Windows x64 build
> - **Complexity** L
> - **Beads epic** `jarvis-rxx`
> - **Tasks** 7 covered here, including handoff

## 1. Objective

Bring the Mutira 2.1 bot dock to the Windows x64 desktop. A user can enable the lateral rail, pin bots and groups, and read and send messages while the main window is minimized. The Windows installer and shell use the Mutira name. A same-version reinstall over the previous 2.1 installer preserves the installation and its data.

## 2. Current state

| Evidence | Location | Consequence |
| --- | --- | --- |
| `SUPPORTED` gates creation and the settings snapshot to macOS. `configure` also requires active bot services and `companion_enabled`, which defaults to `false`. | `src-tauri/src/companion.rs`, `src-tauri/src/system.rs`, `src-tauri/src/lib.rs` | Windows needs the support gate and Windows lifecycle path. The existing opt-in and service availability rules apply. |
| `dock::placement` and the macOS drag path drive the renderer with a stable CEF backing window and a rail rectangle. `DesktopState` persists `companionDock` in `desktop.json`. | `src-tauri/src/companion/dock.rs`, `src-tauri/src/desktop.rs` | The port can use the same geometry, target selection, and normalized position. |
| The dormant Windows path uses horizontal placement, a legacy physical anchor, a frame guard, a GDI region, and a pointer watcher. Its region transition holds the previous clip until the renderer sends bounds. The current dock renderer uses `companion:geometry` and never sends those bounds. | `src-tauri/src/companion.rs`, `src/components/companion/Companion.tsx` | Windows requires a native region derived from the current dock layout. |
| Vendored CEF returns real `rcWork` and monitor scale. The legacy mapper instead starts at the monitor origin and uses full monitor width. CEF handles `SetFocusable` only on Linux. | `src-tauri/vendor/tauri-runtime-cef/src/platform/windows/monitor.rs`, `src-tauri/vendor/tauri-runtime-cef/src/window.rs`, `src-tauri/src/companion.rs` | Use the complete work rectangle and native focus policy on Windows. |
| The companion webview already renders the lateral rail, roster, and compact conversation, with narrowly scoped bot/group IPC. | `src/components/companion/Companion.tsx`, `src/components/settings/SystemSettings.tsx`, `src-tauri/src/lib.rs::main_only`, `src-tauri/src/companion/dock.rs::command_targets_selection` | The port needs one shared renderer and the existing command boundary. |
| Bundle `productName` and Apps display name are already Mutira. Cargo emits `jarvis.exe`, the Windows default Start Menu folder is Jarvis, and the Windows notification runtime writes `DisplayName=Jarvis` and creates its own `Jarvis\Jarvis.lnk`. | `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.windows.conf.json`, `src-tauri/src/system/notifications/windows.rs`, `src-tauri/src/system/notifications/windows/shortcut.rs` | Both installer and runtime shell registration need coordinated naming. |

## 3. Desired state

On Windows, **Dock na área de trabalho** turns the floating rail on and off. The rail keeps its edge, pinned order, and vertical position after restart. It sits inside the chosen display's usable work area and opens inward. The compact panel accepts typing and group mentions while the main window stays minimized. Outside input reaches the underlying app, clicking outside or pressing Escape closes the panel, and a full app exit removes the rail. Windows shows Mutira in setup, Start Menu, installed apps, and the notification sender. The installed executable is named `Mutira.exe`.

## 4. Scope

### Included

- Windows lateral dock using the existing React controls, Tauri commands, bot/group conversations, shared Rust layout, and Windows host.
- Win32 work-area, DPI, input, focus, and geometry refresh for the dock.
- Windows branding with fresh and in-place same-version 2.1 NSIS verification, plus tests of the installed dock.

### Outside scope

- New dock or installer for Linux/macOS, per-monitor preference UI, horizontal monitor-to-monitor drag, virtual desktop behavior, and broader installer migrations from the distinct 2.0.5 `Uninstall\Jarvis` key.
- Cargo crate and identifier rename, data-directory migration, changes to agent execution or capability allowlists, and release publication.

## 5. Requirements

| ID | Requirement | Origin |
| --- | --- | --- |
| R1 | When a Windows user enables the shared setting, show a lateral topmost rail with the saved shortcuts. The compact rail stays available during native minimize and tray hide. Disabling or fully exiting removes it. | User request and existing dock lifecycle |
| R2 | When the user opens a pinned bot/group or the roster, show the corresponding compact panel inward from the rail. Explicit interaction can focus that panel. Outside click, focus departure, or Escape collapses it. | macOS dock behavior and Windows port |
| R3 | When the user drags the handle, move vertically and constrain the rail to the current work area. Persist the normalized position once when the gesture ends. Resizing or reconfiguring a monitor keeps the rail reachable. | `jarvis-rxx` |
| R4 | When input falls outside the visible rail and panel, Windows sends it to the window underneath. Collapsed or passive visibility preserves the foreground app. | `jarvis-rxx` |
| R5 | When installing on Windows or reinstalling into the registered 2.1 install directory, app-owned shell surfaces show Mutira and point to `Mutira.exe`. The stable app identity and account state survive. | User request |

## 6. Technical decisions

| ID | Decision | Choice | Alternative | Rationale |
| --- | --- | --- | --- | --- |
| D1 | Layout and renderer | Reuse `dock::placement`, `dock::Drag`, `DesktopState`, and `Companion.tsx`. The shared layout emits logical geometry for both backends. | Separate Windows renderer/layout | One persisted contract already covers side, shortcuts, and position. |
| D2 | Display | At creation use the main window's display, with primary fallback. Retain the current dock display until it is removed. Read all four work-area bounds and the same display's scale from pinned CEF. | Primary display only, explicit selector, or custom DPI enumeration | The user's current workspace is a meaningful default. The existing monitor API supplies authoritative native work area and scale. |
| D3 | Clip and focus | Keep a stable CEF host extent for a given layout. Apply a shaped native region to the rail and visible panel and change activation on explicit interaction. | Rectangular hit area or per-frame renderer IPC | Win32 hit testing stays aligned before the next render frame. The shaped region also clips an opaque child surface. |
| D4 | Drag | Keep the existing native pointer worker, polling while dragging or expanded. Use logical top-down Y on both platforms. | Global mouse hook or frontend mousemove IPC | The worker already polls button state. Use the start monitor's scale for the full gesture and take a final sample on release. Revisit polling only if installed validation demonstrates a missed gesture. |
| D5 | Branding | Apply a Windows-only binary name and an app-owned link migration in existing NSIS hooks. Preserve `com.foxtag.jarvis` for runtime and installer identity. | Rename Cargo package, replace NSIS template, or change AUMID | Config and hooks keep native installer behavior and user data compatible. Existing registration identifies the exact 2.1 upgrade. |

## 7. External documentation — Context7

| Library or platform | Version | Context7 query | Applied decision | Tasks |
| --- | --- | --- | --- | --- |
| Tauri, CEF runtime and CLI | Tauri 2.11.5 at `9d1a5b176e337c8395362a4e7c99bac99b36a1d1`, vendored `tauri-runtime-cef` 0.1.0 | `/tauri-apps/tauri-docs` for platform merge and NSIS hook timing. `/tauri-apps/tauri` served 2.11.6 for the closest source index. | The version pinned in Cargo and its NSIS template are authoritative for `mainBinaryName`, previous-binary handling, and hook order. [Configuration](https://tauri.app/reference/config/#mainbinaryname), [Windows Installer](https://tauri.app/distribute/windows-installer/#extending-the-installer) | T1, T3 |
| Win32 desktop APIs | Windows 11 and existing `windows-sys` 0.61.2 bindings | `/websites/learn_microsoft_en-us_windows_win32_api` for `MONITORINFO`, window region ownership and `RGN_OR`, per-monitor coordinates, and activation styles. The index serves current Win32 docs. | Use signed virtual-screen coordinates for work area, window-local physical pixels for regions, and the HWND owner's thread for subclass/style updates. [Monitor info](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-monitorinfo), [Regions](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowrgn), [Activation](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-createwindowexa) | T1 |

The lockfiles already resolve CEF 151.8.1, React 19.2.8, and `@tauri-apps/api` 2.11.1. The existing component and event contracts cover the renderer work.

## 8. Impact and contracts

### Affected files

| Action | File | Change |
| --- | --- | --- |
| Modify | `src-tauri/src/companion.rs`, `src-tauri/src/companion/dock.rs`, `src-tauri/src/desktop.rs` | Windows gate, lateral layout, monitor and input handling, position persistence and Rust regression tests. The existing Windows module may move as a unit to `src-tauri/src/companion/windows.rs`. |
| Modify | `src/components/companion/Companion.tsx`, `src/components/companion/Companion.test.tsx`, `src/components/settings/SystemSettings.test.tsx` | Product wording and renderer/settings tests. `SystemSettings.tsx` already reads the correct snapshot flag. |
| Modify | `src-tauri/tauri.windows.conf.json`, `src-tauri/windows/installer-hooks.nsh` | Binary, Start Menu folder, and narrow upgrade handling. |
| Modify | `src-tauri/src/system/notifications/windows.rs`, `src-tauri/src/system/notifications/windows/shortcut.rs`, `src-tauri/src/system/notifications/windows/tests.rs` | Windows notification branding, link ownership and target handling, and tests. |

### Contracts

- Rust owns native geometry, foreground activation, and persisted preferences. React owns roster and chat presentation within the `companion` webview. The installed CEF window opens the same local `index.html` entry point and retains the same navigation, capability, and conversation-selection checks.
- `get_companion_dock` and `save_companion_dock` keep `{ side: "left" | "right", targets: { kind: "bot" | "group", id: string }[], verticalPosition: 0..10000 }`. The drag command pair keeps its existing shape. The position spans the usable vertical travel of the rail from top to bottom.
- Preserve `set_companion_expanded` and `companion:geometry` with `dragAxis: "vertical"` and existing `compact*`, `surface*`, `robotSide`, and canvas fields. Use the same 8 logical pixel panel gap as the React renderer. `companion:dock-changed`, `companion:dock-position-error`, and `companion:collapse-request` remain the outward notifications.
- `open_companion_dock_chat(target)` remains Rust-owned and returns that bot/group's scoped conversation ID. Roster and preference mutations retain the existing IPC validation. No new service or cache is needed.

### Compatibility and data

- Windows and macOS use the same `~/.jarvis/desktop.json` schema and default values. Legacy `companionPosition` remains readable where the legacy companion path uses it. Windows lateral placement derives exclusively from `companionDock` and monitor selection. Drag completion updates only `verticalPosition` so a concurrent side or roster change survives.
- The installer keeps `productName`, bundle ID, current-user installation mode, notification AUMID, and the production/development profile separation. The Windows data and permission registry remain under the existing identity. No data migration is needed.
- Close all test app instances before replacing binaries. For package rollback, reinstall the previous 2.1 bundle from a known artifact and preserve the profile. Reinstalling the prior bundle restores its legacy shell presentation.

## 9. Implementation sequence

### T1 — Port the lateral dock to the native Windows host · Rust

**Objective**

Render and operate the shared lateral dock on a dedicated Windows HWND.

**Files**

`src-tauri/src/companion.rs`, `src-tauri/src/companion/dock.rs`, and `src-tauri/src/desktop.rs`. Extract the existing Windows module into `src-tauri/src/companion/windows.rs` if that makes ownership of the native state clearer. Add colocated unit tests.

**Implementation**

1. Add Windows to the support gate and shared dock layout/persistence. Read `Monitor::work_area().position` and `.size` together with the monitor scale. Keep signed screen coordinates through selection and physical rounding. Follow D2. Both first reveal and subsequent mode changes use the same lateral layout. Confine legacy horizontal anchor saving to its existing legacy callers.
2. Normalize AppKit's upward Y at its native call sites and Windows `GetCursorPos().y` into logical downward Y using the start display's scale. Feed those inputs to `Drag`. Start only while the primary button is held, sample the final position, and take the drag state exactly once on release so the polling and renderer finish paths can race safely. Park high-frequency polling when compact and idle. Wake for native geometry changes and refresh after `ScaleFactorChanged`, display changes, or work-area changes. If the monitor disappears during a drag, terminate the gesture safely and re-place on a valid monitor. Do not persist WM position/DPI notifications as user moves.
3. Use the existing HWND frame subclass and update style and region on the owner thread. Keep a nonactivating skipped-taskbar window while compact and on show. Because the pinned CEF runtime's Windows `set_focusable` does not change the HWND, manage `WS_EX_NOACTIVATE` on the dock explicitly and use a nonactivating show. Let the initial click reach the control. `companion_set_interacting(true)` promotes focus to the dock and its CEF child when needed. Restore passive state on collapse and actual native focus departure. Preserve the current external-collapse dedupe and dismiss on input outside the live native shape.
4. Derive the compact rail and inward panel rectangles from the selected `Geometry`. Convert units once at the applied display scale and combine rounded `HRGN`s using `RGN_OR` when expanded. Base hit testing on the same physical shape. Set the replacement clip before revealing the dock. Refresh on DPI or placement changes even if logical dimensions match. After `SetWindowRgn`, Windows owns a successfully transferred region. Free only temporary regions and failed transfers. Surface native errors through the existing error paths and clean up the window or drag state where needed.
5. Cover left/right/top/bottom, fractional scale, off-origin/negative-coordinate work areas, drag clamps and unchanged gestures, and rail-only versus expanded shape. Keep the existing native frameless window test where practical. Cover shared save and macOS drag normalization using the existing unit tests.

**Reading**

`dock::placement`, `Drag`, `DesktopState::save_companion_dock_vertical_position`, the `windows` HWND helpers, and the CEF monitor and focus dispatch in section 2.

**Reference snippet**

```text
Windows logical pointer Y = physical Y / start-display scale
Shared drag delta = current logical Y − start logical Y
```

**Expected result**

The dock remains separately usable with the main window minimized and fits the work area. The visible rail and panel accept pointer input, and the focusable panel accepts keyboard input.

**Validation guidance**

Use sections 12.2–12.5, including a non-primary display and an outside release. Check pass-through while compact and with the panel open.

**Pitfalls**

Display origins can be negative. A top/left taskbar shifts the work origin. Focus/scale dispatch can reenter the window listener. Keep locks out of synchronous native callbacks and coalesce queued relayouts. Keep preview and persistence separate.

**Task limit**

Native and shared Rust dock work. The generated IPC schema and installer are separate surfaces.

**Dependencies** None.

### T2 — Reuse the dock renderer and expose its Windows setting · React

**Objective**

Use the shared lateral renderer with accessible Mutira labels and verify that dock exposure follows the native snapshot.

**Files**

`src/components/companion/Companion.tsx`, `src/components/companion/Companion.test.tsx`, and `src/components/settings/SystemSettings.test.tsx`.

**Implementation**

1. Keep the existing shadcn rail and `DockRoster`/`DockConversation`, resize serialization, Escape/external collapse, native drag commands, and keyboard slider actions. Update dock-visible product references to Mutira in pt-BR. The existing `SystemSettings` switch already renders when `companionSupported` is true.
2. Test a snapshot with `traySupported: true` and `companionSupported: true` independently of unsupported snapshots. Exercise enablement and at least one relevant renderer path such as acknowledgement of native position, keyboard positioning, or external collapse. Preserve the user's earlier settings edits alongside the focused change.

**Reading**

`Companion.tsx::resize`, `DockConversation`, `SystemSettings.tsx`, and `DESIGN.md`.

**Reference snippet**

N/A. The existing component and IPC definitions specify the contract.

**Expected result**

Opt-in appears for the Windows snapshot. Existing bot/group shortcut, chat, and keyboard behavior use the same renderer and labels.

**Validation guidance**

Enable the dock from application settings and open the roster, a bot, and a group. Use keyboard and pointer to close the panel. See sections 12.2–12.4.

**Pitfalls**

`traySupported` and `companionSupported` are independent. Browser mocks cannot prove OS focus or hit testing.

**Task limit**

Shared renderer, wording, and component tests. Native pointer input remains Rust-owned.

**Dependencies** None. T1 and T2 share the existing IPC contract and have disjoint files.

### T3 — Brand Windows setup and notification identity as Mutira · Packaging

**Objective**

Use a single Windows product name and safely translate app-owned legacy shortcuts on same-directory 2.1 upgrades.

**Files**

`src-tauri/tauri.windows.conf.json`, `src-tauri/windows/installer-hooks.nsh`, `src-tauri/src/system/notifications/windows.rs`, `src-tauri/src/system/notifications/windows/shortcut.rs`, and `src-tauri/src/system/notifications/windows/tests.rs`.

**Implementation**

1. Set top-level `mainBinaryName` to `Mutira` and `bundle.windows.nsis.startMenuFolder` to `Mutira` in the Windows override. Let the pinned NSIS template create normal desktop and Start Menu links, write `DisplayIcon`, and remove the previous executable using its `MainBinaryName` entry.
2. In the existing hooks, scope upgrade handling to the registered `Uninstall\Mutira` entry and its same install directory, whose old binary is `jarvis.exe`. Before writing files, check whether the exact legacy executable can be replaced and exit with instructions to close it if it remains locked. An `OPEN_EXISTING` write-access probe followed by `CloseHandle` can detect a conflicting image lock without writing bytes. The stock running-process helper matches a basename across the current user's processes.
3. Use the pinned template's `IsShortcutTarget`/`SetShortcutTarget` helpers for the default installer-owned `Jarvis\Mutira.lnk` and runtime-owned `Jarvis\Jarvis.lnk`. In an upgrade with an old default shortcut, create or verify the owned replacement `Mutira\Mutira.lnk` targeting the new binary before removing obsolete links that point to the current install's old binary or have just been retargeted to the new one. Passive update mode can skip new links, so cover it explicitly. Preserve a valid custom installer choice and avoid overwriting unrelated links. Remove the old folder only when empty and keep cleanup safe on repeat runs.
4. Use `Mutira` as the production `DisplayName`, link filename and tooltip/description. Register under the existing AUMID and update the same registry record. Use the branded installer destination as the production notification link. Retain an existing link when both AUMID and target are correct. Repair only a confirmed same-install legacy executable target, and leave unrelated or unreadable entries alone. Keep development registration separate. Test preservation of a correct link and custom properties, owned stale target repair, and an unrelated collision. Update the ignored native notification test's executable path for the packaged build.

**Reading**

Pinned `crates/tauri-cli/src/interface/rust.rs`, `crates/tauri-utils/src/config.rs`, NSIS `installer.nsi::PageLeaveReinstall` and `CreateOrUpdateStartMenuShortcut`, and `utils.nsh::IsShortcutTarget` from revision `9d1a5b1`.

**Reference snippet**

```text
Windows override: mainBinaryName = "Mutira"
Production shell link: Programs\Mutira\Mutira.lnk → <install>\Mutira.exe
```

**Expected result**

Fresh and same-version installs point to `Mutira.exe`. A 2.1 upgrade replaces the old links that belong to the same installation, and the unchanged AUMID carries the Mutira display name.

**Validation guidance**

Use the prior `release-artifacts/windows-local/Mutira_2.1.0_x64-setup.exe` for sections 12.1 and 12.6. Resolve shortcut targets and check the Windows notification sender after app launch.

**Pitfalls**

NSIS hook declarations are included before the template's defines. Helpers may clobber scratch registers. Use the template's registry/shell context and preserve unrelated folder content. `/UPDATE` skips normal shortcut creation, and `MainBinaryName` is rewritten during install. Registry metadata alone cannot demonstrate that shortcut targets work.

**Task limit**

Windows x64 NSIS, branding, and the same-directory 2.1 install path. Windows shell pin databases and alternate installer products are outside scope.

**Dependencies** None.

### T4 — Verify the installed Windows dock and upgrade · Validation

**Objective**

Verify the actual Windows x64 installer and app requested by the user.

**Files**

N/A. Runs against the built package, a separate install directory and disposable profile. Keep the previous artifact.

**Implementation**

Run `bun run check`, then `cargo clippy --all-targets -- -D warnings` and `cargo test` inside `src-tauri`. Build NSIS using `bun run tauri build --target x86_64-pc-windows-msvc --bundles nsis -- --locked`. Use the scenarios below in the installed build. Run the prior-2.1 overwrite test with isolated data and record separate observations for fresh and upgrade, including actual display work areas and scales. Run the repository review gate against the complete diff.

**Reading**

Repository quality gates in `AGENTS.md`, scripts in `package.json`, and the reproducible prior-package information in `jarvis-zck`.

**Reference snippet**

N/A. Section 12 is the acceptance procedure.

**Expected result**

Record passing checks, actual installed behavior, artifact details, and the exact reason for any unexercised display or system condition.

**Validation guidance**

Use sections 12.1–12.6 and report preflight and any cleanup of the disposable installation. Record before/after references for the test profile without exposing its secrets.

**Pitfalls**

An HWND focus or click-through test must use real native input. A tray hide differs from native minimize. Running a dev server or the debug binary cannot verify NSIS identity, and reusing the original installer path risks overwriting the comparison artifact.

**Task limit**

Test/report work. Keep production edits in the owning implementation task if fixes are needed.

**Dependencies** T1, T2, T3.

### TH — Summarize Windows dock install and verification · Handoff

**Objective**

Summarize the dock change, Windows install name, enablement, and the observed validation. Link the local installer artifact if retained. State any specific unexercised condition or compatibility boundary.

**Expected delivery**

- Implemented behavior and where to enable the dock.
- Installer and how the fresh and same-version installs behaved.
- Automated gates, native scenarios, and any remaining verification gaps.

**Dependencies** T4 and the branding and compatibility verification in section 15.

## 10. Beads mapping

**Epic** `jarvis-rxx`

**Plan** `docs/PLAN-FEAT-windows-bot-dock.md`

| Bead | Plan task | Type | Priority | Depends on |
| --- | --- | --- | --- | --- |
| `jarvis-rxx.1` | T1 — Windows dock host | task | P2 | None |
| `jarvis-rxx.2` | T2 — Shared renderer and settings | task | P2 | None |
| `jarvis-rxx.3` | T3 — Installer and shell branding | task | P2 | None |
| `jarvis-rxx.4` | T4 — Installed Windows validation | task | P2 | `.1`, `.2`, `.3` |
| `jarvis-rxx.5` | TH — Handoff | task | P2 | `.4`, `.6`, `.7` |
| `jarvis-rxx.6` | Section 15 — Visible product and stock bot branding | bug | P2 | None |
| `jarvis-rxx.7` | Section 16 — First-use Windows notification activation | bug | P2 | None |

### Expected delivery state

The original epic retains its claim and link to the prior Windows validation. Implementation tasks can run in parallel. Validation and handoff are blocked by their prerequisites.

## 11. Risks and rollback

| Risk | Probability | Impact | Mitigation |
| --- | --- | --- | --- |
| An invisible CEF host captures input or native activation focuses the wrong window. | Medium | High | Native rounded clip and passive styles, tested with a second app behind the dock. Verify CEF child focus independently of main-window state. |
| Display changes create a stale region or move prefs. | Medium | Medium | Refresh native work bounds and scale on display events. Save only the normalized drag or explicit setting. |
| Same-version update leaves a locked binary or obsolete shortcut. | Medium | Medium | Scope the old binary preflight and link migration to the registered directory, verify real upgrade, and preserve unrelated paths. |
| An installed test consumes the user's production or development profile. | Low | High | Use a disposable Windows profile or an unused, isolated production profile. Keep existing development and backup data out of the test path. |

**General rollback**

The dock can be disabled from settings. Revert the Windows-specific source/config changes and reinstall the prior 2.1 package if the package must be rolled back. Preserve identities and profile data during rollback.

## 12. User validation guide

| Scenario | Procedure | Expected result |
| --- | --- | --- |
| 12.1 Fresh install | Install the new NSIS package into a disposable directory. Launch from Start Menu. Inspect Apps entries, executable, shortcut target/AUMID, and a test system notification. | Mutira display name, `Mutira.exe`, correct shortcut and icon, and existing AUMID across runtime and installer. |
| 12.2 Opt-in and minimize | Enable the dock from application settings. Minimize with the main window's minimize control. Separately exercise close-to-tray, toggle off, and full exit. | Dock works while minimized and hidden to tray. Passive display leaves foreground input alone. Disable and full exit remove it. |
| 12.3 Bot and group | Pin a bot and a group, switch sides, open both conversations, type/send using an isolated test provider, and try a group mention. Use the open-main control on a known conversation. | Rail, roster, compact chat, and focus work. The main window stays minimized until explicitly opened. |
| 12.4 Input and persistence | Put another app under the dock. Click visible controls and the background around/between rail and panel, press Escape in chat, and drag the rail toward both work-area extremes. Release beyond the rail and restart. | Background receives clicks outside the clipped surfaces. The panel closes. Vertical position, side and shortcuts survive restart. |
| 12.5 Displays and scale | Enable the dock with the main window on each physical display in turn. Include the portrait display and each available scale, then change scale or display configuration while visible and restore OS settings. | Dock and panel stay in usable monitor bounds, including taskbar offsets. Rendered and hit bounds align. Drag scale stays correct and the rail is reachable after a change. |
| 12.6 Same-version reinstall | Install the preserved earlier 2.1 package, launch its legacy binary, create disposable settings and chat data, close the app, and run the new setup in place. Include the passive updater path if available. Reopen from Start Menu. | The new binary and shell metadata use Mutira. Owned stale Jarvis links and `jarvis.exe` are removed, and user data and AUMID survive. |

## 13. Open issues and blockers

No product decision is pending. The implementation uses the main window's display at dock creation and preserves the existing opt-in. The validation task records which native mixed-DPI and upgrade modes were exercised.

## 14. Sources

### Project and reference implementations

- `src-tauri/src/companion.rs`, `src-tauri/src/companion/dock.rs`, `src-tauri/src/desktop.rs`, and `src/components/companion/Companion.tsx` establish the current end-to-end dock contract.
- `src-tauri/vendor/tauri-runtime-cef/src/platform/windows/monitor.rs` and `src-tauri/vendor/tauri-runtime-cef/src/window.rs` establish the CEF monitor, work-area, and focus behavior actually shipped by this app.
- `src-tauri/tauri.windows.conf.json`, `src-tauri/windows/installer-hooks.nsh`, `src-tauri/src/system/notifications/windows/shortcut.rs`, and the pinned Tauri Windows template establish Windows current-user registration and link migration. [Pinned installer](https://github.com/tauri-apps/tauri/blob/9d1a5b176e337c8395362a4e7c99bac99b36a1d1/crates/tauri-bundler/src/bundle/windows/nsis/installer.nsi)
- The pinned OpenCode desktop code uses Electron, with product and explicit AppUserModelID separated. This supports preserving AUMID separately from display and executable names. The Codex and OMP pinned CLI trees provide app handoff or CLI packaging context. The desktop HWND and Tauri behavior have a closer match in Mutira's existing companion and the Coucou Windows reference. [OpenCode desktop main](https://github.com/anomalyco/opencode/blob/108b988a08227df45417f27905a4d6b27ad49b6d/packages/desktop/src/main/index.ts), [OpenCode packaging](https://github.com/anomalyco/opencode/blob/108b988a08227df45417f27905a4d6b27ad49b6d/packages/desktop/electron-builder.config.ts), [Codex](https://github.com/openai/codex/blob/434f7df89a138309c4bc5f4a33f5c4bd5cd23aec/README.md), [OMP](https://github.com/can1357/oh-my-pi/blob/4be05b88a9af1bfb4161ddfeb2cedd32bdec4df0/README.md), [Coucou Windows island](https://github.com/Louis-CFM/coucou/blob/835421c7fff260f0f0be48927591b96bfad81cad/windows/src-tauri/src/island.rs)

### Context7

- `/tauri-apps/tauri-docs` and `/tauri-apps/tauri` for platform config and NSIS behavior, interpreted against pinned source.
- `/websites/learn_microsoft_en-us_windows_win32_api` for native work-area coordinates, activation, and region semantics. [CombineRgn](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/nf-wingdi-combinergn), [WM_SETTINGCHANGE](https://learn.microsoft.com/en-us/windows/win32/winmsg/wm-settingchange)

## 15. Finish visible Mutira and Muti branding · `jarvis-rxx.6`

### Scope and source of each name

| Surface | Existing behavior and source | Required behavior |
| --- | --- | --- |
| Windows notification-area icon | `src-tauri/src/windows_tray.rs::tray_image` embeds `public/v2/png/mark-32.png`, the legacy J. The tooltip and Open action already say Mutira. | Embed `src-tauri/icons/32x32.png`, the existing Mutira tile, in the Windows branch. The macOS branch keeps its monochrome template. The branded installer ICO and the live tray icon have distinct sources. |
| Product copy and accessibility | `src/core/bootstrap.ts`, `src/components/chat/`, `src/components/settings/`, `src/components/dashboard/`, `src/components/core/`, `src/components/http/`, `src/components/layout/` and `src/components/remote/` still contain product copy. Rust error descriptions reach those views through IPC in `src-tauri/src/library.rs`, `src-tauri/src/auxiliary_windows.rs`, `src-tauri/src/system.rs`, `src-tauri/src/diagnostics.rs`, and the related runtime modules. | Use Mutira in app-owned text, titles, accessible names, dialog filters, and suggested filenames. For generic replies or progress, use the contextual agent name when available and a neutral label when it is unknown. Preserve archive format tags and import compatibility. |
| Built-in features, executors and providers | `src/components/chat/FlowPicker.tsx`, `src/remote/RemoteChatSelectors.tsx`, `src/components/chat/SkillInput.tsx`, and `src/components/settings/SkillsSettings.tsx` display built-in flow, agent, or skill-origin labels. `src-tauri/src/agent/workflow/catalog.rs`, `src-tauri/src/agent/provider_links.rs`, and `src-tauri/src/system.rs` return related errors. `src/core/executors.ts` and `src-tauri/src/claude.rs` use `jarvis` as the serialized in-app executor. Model groups use provider display names. | Label the app-owned categories “Fluxos do Mutira”, “Agentes do Mutira”, and “Mutira” where a skill origin or the in-app executor is shown. Keep built-in flow and agent IDs, account display names, settings keys, and the `jarvis` executor value. Claude Code and Muse Code retain their product names. |
| Companion and paired mobile UI | `src/components/companion/Companion.tsx`, `src/components/bots/ConversationIdentity.tsx`, and `src/hooks/use-bot-workspace.ts` draw the current bot profile name. `src/remote/RemoteApp.tsx`, `PendingForms.tsx`, `RemoteComposer.tsx`, and `src-tauri/src/remote.rs` still have literals or defaults. `RemoteApp.tsx` imports the old inset mark. | Sidebar, dock, and bot controls continue to use `BotProfile.name`. Use Mutira for paired app chrome and errors, and use the existing `src/components/MutiraLogo.tsx` mark. Use Muti only for the seeded bot or its pre-profile fallback. |
| Bundled browser extension | `browser-extension/manifest.json`, `manifest.firefox.json`, `options.html`, and `options.tsx` present old text. `vite.extension.config.ts` already bundles Mutira icons. | Match the desktop settings copy to the extension's Mutira name and update its visible title, description, and alternative text. Preserve permissions, Gecko ID, bridge names, connection codes, and protocol keys. |

Inventory the remaining case-insensitive matches in `src`, `src-tauri/src`, and `browser-extension`. Review values in context, including generated exports and errors shown to the user. User content, historical transcript attribution, paths rendered for diagnosis, real filenames used by the runtime, and compatibility tokens retain their recorded values. Keep the audit in first-party presentation and the stock bot's self-introduction. Packaged notification delivery and activation belong to their Windows shell work.

### Compatibility contract

- `src-tauri/src/bots/migration.rs::populate` already seeds the display name `Muti`. Keep `PRIMARY_BOT_ID = "jarvito"`, the reserved global conversation ID, group membership, pinned targets, workspace paths, permissions, and model settings. `update_primary_identity` currently accepts legacy default names `Jarvito` and `Jarvinho`. Limit the rename to the reserved bot and known stock name spellings. Preserve other names and user-edited fields, including appearance. Only match the exact old bundled description and instructions when updating that copy. Keep a user-owned global `Muti` on a name collision using the same name scope as `bots.rs::require_available_name`.
- `src-tauri/src/library.rs::rename_conversation_record` already writes `display_title`. Use that field for the reserved chat's presented title, with the stock name or existing custom primary bot alias as the initial label and any explicit chat title taking precedence. Its `conversations.title` must equal the first JSONL header's `title`, as enforced by `read_conversation`. Remove the old pre-v38 write to the immutable column. Keep the existing reserved header title for new creation and interrupted reattachment in `src-tauri/src/library/companion.rs`, and initialize/backfill only a missing `display_title`. `windows_tray.rs::read_chats` and the library already use `COALESCE(display_title, title)`.
- Repair the known prior v38 mismatch on first profile connection in `src-tauri/src/persistence.rs::AppState::with_connection`, before publishing the connection for normal readers. Place the repair logic with the reserved-chat code. In the existing SQLite transaction pattern, inspect only the reserved conversation in its valid project when the indexed title is `Muti`. Reuse the bounded regular-file header reader and verify kind, version, conversation ID, journal project ID, and creation time. If the header matches the old stock title, restore that original value in SQLite and set `display_title` only when missing. A missing or different header stays on the existing invalid-session path. The repair is idempotent and keeps the JSONL bytes, history, and all custom display titles intact. No new column, index, table, or dependency is needed.
- `src-tauri/src/agent/companion_chat.rs::global_prompt` has a separate pre-profile identity. Update its self-introduction and user-facing errors to Muti or to a neutral bot label as context requires. Preserve `jarvito_*` contracts and existing tool policies. Normal bot prompts continue to use the actual profile identity in `src-tauri/src/agent/bot_runtime.rs`.

The React views continue to consume the existing local IPC and paired payloads through the current authorization and update paths. The Windows tray reuses the pinned Tauri 2.11.5 builder at `9d1a5b176e337c8395362a4e7c99bac99b36a1d1` and the `image` 0.25.10 decoder. The source and lockfile establish the required API behavior.

React and browser-extension copy can proceed alongside the Rust tray, identity, and storage work. Both use the existing `BotProfile.name` and conversation title contract. Verify the two paths together against the rebuilt Windows installer before handoff.

### Acceptance and rollback

| Scenario | Expected result |
| --- | --- |
| Isolated fresh profile and built-in labels | Sidebar, dock, bot editor and new global chat show Muti. Flow categories, skill origin, settings, empty states, accessible labels and remote pairing show Mutira. Choosing the native model still sends `jarvis`. |
| Prior installation with untouched bot and pinned chat | Upgrade shows Muti under the same bot and conversation IDs. The same conversations open after restart, including a v38 fixture with mismatched title. The original journal bytes, model, appearance, memberships, and pins are preserved. |
| Customized names and case variants | The primary bot's custom name, another bot named `Jarvito`, an explicit chat title, and any existing global `Muti` retain their values. An unrelated journal or a mismatched reserved header still fails normal validation. |
| Actual Windows tray | In the final installed build, the notification area and its overflow show the existing Mutira M tile. Hover says Mutira, and the left-click and context-menu actions behave as before. |

Use colocalized renderer tests for static labels, accessible names, and supplied names. Use temporary SQLite and journal fixtures for retry, history, explicit titles, and name collisions. Check the installed tray independently of the NSIS, taskbar, and toast icons. The change can be reverted with the shared profile schema intact. A customized field already overwritten by the earlier v38 release requires a known saved value to recover.

Codex patches thread metadata by thread ID. OMP prioritizes explicit names via title-change entries. OpenCode separates display name, AUMID, and storage path. Mutira uses its existing SQLite `display_title` contract. [Codex thread manager](https://github.com/openai/codex/blob/434f7df89a138309c4bc5f4a33f5c4bd5cd23aec/codex-rs/core/src/thread_manager.rs#L1335), [OMP session manager](https://github.com/can1357/oh-my-pi/blob/4be05b88a9af1bfb4161ddfeb2cedd32bdec4df0/packages/coding-agent/src/session/session-manager.ts#L3654), [OpenCode desktop startup](https://github.com/anomalyco/opencode/blob/108b988a08227df45417f27905a4d6b27ad49b6d/packages/desktop/src/main/index.ts#L117)

## 16. Installed Windows verification

- The Windows x64 NSIS setup passed a fresh install and an in-place upgrade from the earlier 2.1 build. The in-place upgrade kept the registered location, profile and notification identity, and replaced the old shortcuts with Mutira shortcuts. The installed executable matched the final build after accounting for the NSIS marker.
- In the installed dock, Muti replied with the main window minimized. The group pin, compact conversation, side switch and main window reopening worked. A drag released outside the handle moved the dock, and the new position survived a restart. Manual tests used the available desktop configuration. Native unit tests covered additional scales and work areas.
- The installed app and default bot displayed Mutira and Muti. A native regression test verified the exact M image passed to the Windows notification-area builder. The icon check used that test because the Windows taskbar was unavailable to the desktop inspection tool.
- On Windows before the first toast, WinRT returned `0x80070490` for the app's notification setting. The fix allows first use for this specific response and uses the same application identity to check and send. Enabling notifications and sending a test from the installed app placed a Mutira notice in Windows notification history. Notifications were still enabled after the final update.
- Lint, type checking, the release build and Clippy passed. Frontend tests recorded 2,035 passes and 4 skips. Rust tests recorded 1,999 passes and 33 ignored.
