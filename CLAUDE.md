# Project Instructions for AI Agents

This file provides instructions and context for AI coding agents working on this project.

## Contextual AI harness skills

The installed skills under `~/.skills-manager/skills` are a contextual reference set, not a prompt bundle. Load only what the current work needs:

- Tool routing and schemas: `ai-patterns-tool-use-patterns`, `prompt-agents-and-tools`
- Multi-agent roles and handoffs: `agent-architect`
- Context, compaction, and prompt caching: `context-engineering`
- Prompt construction and contracts: `prompt-engineering`, `prompt-clarity-and-structure`, `prompt-reasoning-and-chaining`
- Grounding and evaluations: `prompt-grounding-and-rag`, `prompt-evaluation`
- Security and production hardening: `prompt-security-and-production`
- Provider adapters: `ai-provider-openai-sdk`, `ai-provider-anthropic-sdk`, `ai-provider-google-gemini-sdk`
- Audio only: `ai-provider-openai-whisper`

For harness changes, preserve explicit user intent, expose the smallest relevant tool catalog, validate tool arguments, return structured errors, avoid replaying uncertain effects, and keep static prompt content before dynamic state for cache reuse. Record real production failures as regression fixtures.

<!-- BEGIN BEADS INTEGRATION v:1 profile:minimal hash:1105d646 -->
## Beads Issue Tracker

This project uses **bd (beads)** for issue tracking. Run `bd prime` to see full workflow context and commands.

### Quick Reference

```bash
bd ready              # Find available work
bd show <id>          # View issue details
bd update <id> --claim  # Claim work
bd close <id>         # Complete work
```

### Rules

- Use `bd` for ALL task tracking — do NOT use TodoWrite, TaskCreate, or markdown TODO lists
- Run `bd prime` for detailed command reference and session close protocol
- Use `bd remember` for persistent knowledge — do NOT use MEMORY.md files

**Architecture in one line:** issues live in a local Dolt DB; sync uses `refs/dolt/data` on your git remote; `.beads/issues.jsonl` is a passive export. See https://github.com/gastownhall/beads/blob/main/docs/core-concepts/sync-concepts.md for details and anti-patterns.

## Agent Context Profiles

The managed Beads block is task-tracking guidance, not permission to override repository, user, or orchestrator instructions.

- **Conservative (default)**: Use `bd` for task tracking. Do not run git commits, git pushes, or Dolt remote sync unless explicitly asked. At handoff, report changed files, validation, and suggested next commands.
- **Minimal**: Keep tool instruction files as pointers to `bd prime`; use the same conservative git policy unless active instructions say otherwise.
- **Team-maintainer**: Only when the repository explicitly opts in, agents may close beads, run quality gates, commit, and push as part of session close. A current "do not commit" or "do not push" instruction still wins.

## Session Completion

This protocol applies when ending a Beads implementation workflow. It is subordinate to explicit user, repository, and orchestrator instructions.

1. **File issues for remaining work** - Create beads for anything that needs follow-up
2. **Run quality gates** (if code changed) - Tests, linters, builds
3. **Update issue status** - Close finished work, update in-progress items
4. **Handle git/sync by active profile**:
   ```bash
   # Conservative/minimal/default: report status and proposed commands; wait for approval.
   git status

   # Team-maintainer opt-in only, unless current instructions forbid it:
   git pull --rebase
   git push
   git status
   ```
5. **Hand off** - Summarize changes, validation, issue status, and any blocked sync/commit/push step

**Critical rules:**
- Explicit user or orchestrator instructions override this Beads block.
- Do not commit or push without clear authority from the active profile or the current user request.
- If a required sync or push is blocked, stop and report the exact command and error.
<!-- END BEADS INTEGRATION -->



## Build & Test

Quality gates are MANDATORY after every implementation (see AGENTS.md). Package manager: **bun**.

```bash
bun install
bun run check   # lint + typecheck + test + build — must end with zero errors and zero warnings
bun run dev     # vite dev server
bun run tauri dev
```

### Rust build artifact maintenance

- Periodically measure `src-tauri/target` with `du -sh src-tauri/target`, especially after large Rust development cycles or before gates/releases when disk space is constrained.
- If `src-tauri/target` reaches **30 GiB** or the volume has less than **15% free space**, run `cargo clean` inside `src-tauri`. This directory has previously exceeded 120 GiB in this project.
- Never clean while Jarvis, `cargo`, `rustc`, or `tauri dev` is using the target directory. The next Rust build will be a full rebuild.

## Architecture Overview

Jarvis is a coding agent GUI: **Tauri v2 (Rust backend in `src-tauri`) + React 19/TypeScript frontend**. Heavy logic (agent loop, tools, providers) belongs in Rust commands; the frontend stays thin. `docs/codex` is the primary reference for the Rust harness, tools, approvals, commands, context, streaming, recovery and coordination; `docs/opencode` and `docs/omp` are complementary mandatory references. Study the relevant contracts and tests, compare trade-offs, and treat all three trees as read-only.

Verify autonomy through behavior: action volume or the absence of writes does not prove stagnation. Runtime-required recovery tools must remain available to every role. Preserve confirmed results and current user intent; recoverable errors should guide the next action instead of terminating the chat.

## Conventions & Patterns

The normative rules live in **AGENTS.md** ("Jarvis" section) — follow them exactly. Highlights: everything is a shadcn/ui component (install via `bunx shadcn@latest add`, never hand-roll), `cursor-pointer` on every interactive element, unit tests are mandatory, and `@/` aliases `src/`.
