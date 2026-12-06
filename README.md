<p align="center">
  <img src="public/mutira.png" width="96" height="96" alt="Mutira app icon" />
</p>

<h1 align="center">Mutira</h1>

<p align="center">A desktop workspace for chatting with AI bots and collaborating on software projects.</p>

<p align="center">
  <a href="https://github.com/paulovnas/mutira/releases">Releases</a> ·
  <a href="#getting-started">Getting started</a> ·
  <a href="#development">Development</a>
</p>

Mutira is the next version of Jarvis. Chat with Muti, the principal bot, or put together a team for a project. Bring your own model accounts and choose how each bot works. The app interface is in Brazilian Portuguese.

## Getting started

The macOS build targets **Apple Silicon on macOS 13 or later**. Open the DMG from [Releases](https://github.com/paulovnas/mutira/releases) and drag the app to **Applications**. Older releases may use the Jarvis name.

1. Follow the setup to install the Core components, connect a provider, and choose your first model. Git and GitHub CLI are optional during setup. Git enables version control, and GitHub CLI enables pull request operations.
2. Open **Configurações** and set **Seu nome** so bots can address you in group conversations. Use the search field to find settings by name or topic.
3. Start with Muti in the sidebar, or choose **Criar grupo** and select the project's root folder. The first message from the group admin explains how to set up repositories, project knowledge, and learnings.

## Bots and project groups

| Scope | Where the bot works |
| --- | --- |
| **Global** | Has a direct chat in the sidebar and can join any group. Each global bot has a managed working folder, including a folder for artifacts, under `~/.jarvis/bots/`. |
| **Project group** | Belongs to one group and uses that project's root folder. Use **Importar de outro grupo** to create an independent copy of the configuration in a different group. The imported bot starts with its own memory and conversations. |

Change **Escopo do bot** in its profile to move it into a project. Existing groups retain local copies of its prior configuration and keep their chats. When a global bot becomes project-owned, its former global chat is kept for use if the bot returns to global scope. Within the sidebar, drag bots and projects into sections. Right-click a section to rename it. Expanded and collapsed sections are remembered.

In a group, type `@` to find and mention a bot. Bots can send each other messages while work is in progress, and the shared chat carries the context between turns. The project planner can record epics, tasks, and dependencies in Beads. The conversation's progress panel shows the shorter list of tasks for the current work. **Kanban** sits beside **Chat**, terminals open from the composer, and **Detalhes** gives access to group options.

Use **Abrir chat individual** to talk to one bot in a separate tab with its own history and the project's tools. The picker includes bots owned by the project and global bots. **Continuar no grupo** lets you review the context to bring back to the group chat. Closing an individual tab deletes that session after confirmation.

Muti's global chat can manage bot profiles, groups, and sidebar sections at your request. In a group, administration applies to that group's roster and profiles. Bots can react to messages and use an emoji alone when it conveys the response. Click a reaction to see who reacted. Questions appear in the conversation, and the selected or typed answer remains in the history.

### Models and temporary subagents

Set the main model and reasoning level per bot. The direct composer can update the bot's main model. An optional reserve model can handle a run when the main one is unavailable. The next run starts by trying the main model again.

Enable **Subagentes** in a bot's profile, add the models and reasoning levels it can use, and set how many can run in parallel. The bot can use the same model for several assignments. The badge beside its activity shows the temporary runs and opens their details. Subagents return their work to the parent bot for review.

## Desktop

The bot dock pins bots and groups for quick access. Drag it vertically or use its settings to choose a screen edge. It shows active work, questions, reactions, and unread replies. Opening a conversation in the app clears its unread indicator once the latest messages are visible. The dock chat offers a compact view with a shortcut to open the full conversation.

Enable **Dock na área de trabalho** under **Configurações → Geral** to keep it available while Mutira is minimized. In **Aparência**, choose **Cor de destaque** for the top-bar logo and interface controls. The default is pear green. The status bar shows app and resource updates, the clock, and provider usage when the account exposes it.

The Mutira mark in the macOS menu bar gives you shortcuts to open the app, settings, and running or recent chats.

## Providers and tools

| Provider | Connection |
| --- | --- |
| **OpenAI Codex** | Connect a ChatGPT account in the browser. |
| **xAI OAuth** | Connect a Grok account. The usage display shows the weekly window when available to the account. |
| **OpenCode Go** | Connect with an OpenCode Go key. |
| **Custom** | Set a base URL, API key, and OpenAI Chat Completions, OpenAI Responses, or Anthropic Messages protocol. |
| **Claude Code / Muse Code** | Connect the local installation through its settings in Mutira. |

- **Images and artifacts.** Choose an active ChatGPT account in **Configurações → Provedores → Ferramentas → Gerar imagens** to use GPT Image 2. The image account is configured separately from the chat model. Generated images appear as attachments and can be reused in versioned artifacts from the same conversation. Open **Artefatos** to view or download them.
- **MCPs and extensions.** Manage servers, skills, plugins, and hooks in Settings. Enabled global MCPs are available to eligible direct bot chats. Project chats can use their project's tools and configured integrations.
- **Computer use.** Enable **Uso do computador** for the individual bot. On macOS, review the driver and system permissions under **Configurações → Ferramentas → Uso do computador**. An enabled bot can inspect permitted windows and interact with the mouse and keyboard in direct and group chats.
- **Project tools.** Project chats can work with files, Git, the integrated terminal, browser, and Core tools. The Core manages Beads for persistent planning, Graft and Context Mode for navigating and retrieving code, language servers, and ComfyUI for local image processing. Context7 is optional. The integrated browser uses the bundled Chromium Embedded Framework. You can also connect a selected tab from your own browser. [Browser extension setup](docs/CHROMIUM-EXTENSION.md)

## Local data and updates

Settings and conversation data live under `~/.jarvis`. Provider credentials use the operating system's secure storage. Prompts, attachments, and relevant tool content are sent to the providers or services used for the conversation.

**Configurações → Geral → Backup e restauração** exports a settings ZIP. Projects, conversations, and provider accounts remain in their local installation. Keep project folders with their knowledge documents, and use the separate project export for learnings. Deleting a project preserves the files in the selected root folder. Deleting a global bot after removing its group memberships deletes its managed folder and direct chat.

The status bar surfaces app and resource updates. App updates are signature-checked. Core packages and skills update separately.

## Development

Mutira uses Tauri v2 and Rust for the desktop runtime, and React 19, TypeScript, Tailwind CSS v4, and shadcn/ui for the interface. On macOS, install Bun, Rust, Git, CMake, Ninja, and the Xcode Command Line Tools.

```bash
git clone https://github.com/paulovnas/mutira.git
cd mutira
bun install
bun run tauri dev
```

Use `bun run tauri` to build the app with the pinned CEF runtime and bundled helper processes. The first run prepares the corresponding CLI and bundler. Use `bun run dev` for the UI alone at `http://localhost:1420`.

Build a local Apple Silicon app bundle with the project launcher.

```bash
bun run tauri build --target aarch64-apple-darwin --bundles app
```

A local build without updater artifacts can use an additional Tauri configuration with `{"bundle":{"createUpdaterArtifacts":false}}`. A consistent macOS signing identity preserves access to the Keychain across local builds. If several Apple Development certificates are installed, set `APPLE_SIGNING_IDENTITY` to the appropriate identity.

### Windows x64 build

Install Bun, Git, Rust with the `x86_64-pc-windows-msvc` toolchain, Visual Studio Build Tools with the Desktop development with C++ workload and a Windows SDK, CMake, and Ninja. Run these commands from the repository root.

```powershell
bun install --frozen-lockfile
bun run tauri build --bundles nsis -- --locked
```

The local installer is generated in `src-tauri/target/release/bundle/nsis/` and includes Chromium. The standalone bot dock is available on Windows and macOS. Native computer use is available on macOS.

### Verification

```bash
bun run check
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --locked
```

For release preparation, signing, notarization, and updater artifacts, see [the release guide](docs/RELEASING.md).

## Author

Created by [Paulo Vitor Nascimento](https://github.com/paulovnas). Report bugs or suggest features in [Issues](https://github.com/paulovnas/mutira/issues).
