# PLAN-FEAT-beads-import

> - **Created on** 2026-12-06
> - **Type** FEAT
> - **Status** IMPLEMENTED AND INSTALLED ON WINDOWS X64
> - **Complexity** L
> - **Beads epic** jarvis-1hf
> - **Tasks** 6, including verification and handoff

---

## 1. Objective

Let a Mutira group owner bring a checkout's existing Beads issues into the group's durable task board from Options → Conhecimento. The import retains the task graph and status history fields, leaves pre-existing Mutira tasks intact, and makes retries safe. After the tasks are verified, the operation preserves the original tracker under `.old-beads` and queues one group request to update the active project instructions.

## 2. Current state

| Evidence | Location | Implication |
|---|---|---|
| Group Options pass the group project to the shared knowledge editor. Ordinary project dashboards reuse that editor. | `src/components/layout/Home.tsx:316`, `src/components/dashboard/ProjectOptions.tsx:40`, `src/components/dashboard/ProjectKnowledgeSettings.tsx:38` | Pass the group presentation flag to the leaf. Native commands independently verify group ownership. |
| Knowledge commands use the registered canonical project path. Scoped rules may be linked and have an essential-rules field. | `src-tauri/src/agent/knowledge.rs:771`, `src-tauri/src/library.rs:577` | The checkout root comes from the project record. The cleanup request covers the root rules, any affected scoped rules, and their essential text. |
| Checkout-owned Beads reads use a private CLI package with isolated environment and structured arguments. The Tessara example has metadata `dolt_mode=embedded`, a local `embeddeddolt/tessara/.dolt` database and both gate files. | `src-tauri/src/core/beads/project.rs:115`, `src-tauri/src/core/beads/process.rs:63`; confirmed Tessara directory shape and `.local_version` | Export the authoritative local store. Gate and open it with read-only, offline semantics. |
| The group's durable Kanban and agent tools share one private embedded Dolt database per project. Issue reads and mutations validate the native project ID prefix. Conversation `update_tasks` is an independent progress checklist. | `src-tauri/src/core/beads.rs:57`, `src-tauri/src/core/beads/dashboard.rs:143`, `src-tauri/src/core/beads/tools.rs:78`, `src-tauri/src/agent/tasks.rs:7` | Import under the same lock using native IDs. Emit the existing board invalidation event. |
| SQLite links a group to its conversation lazily. Group admission resolves the group's administrator by default and ordinary sends can steer a running turn or begin one. The queue is journaled, and a scheduled item keeps its ID as the turn ID. | `src-tauri/src/bots.rs:512`, `src-tauri/src/bots.rs:957`, `src-tauri/src/agent.rs:983`, `src-tauri/src/agent.rs:2372`, `src-tauri/src/agent/queue.rs:344`, `src-tauri/src/agent/journal.rs:1062` | Use the canonical group route and a queue-only append with a stable request ID. |

## 3. Desired state

In a group whose registered local root contains a real `.beads` directory, the Conhecimento card offers **Importar tarefas do Beads**. Confirmation describes the additive import, the archive path, and the queued cleanup request. The group Kanban reflects migrated issues after the data milestone. The success message distinguishes tasks newly imported from tasks already imported on a previous attempt. If archive succeeds and queueing fails, the panel offers a retry for queueing.

## 4. Scope

### Includes

- User-initiated migration from a local embedded Dolt Beads directory, with a portable `issues.jsonl` option for a JSONL-only tracker.
- Durable issues, native task statuses, in-tracker relations and parent-child relationships, descriptive fields and original issue identity.
- A byte-for-byte backup of a regular root `AGENTS.md` when present, an exact `.old-beads` directory archive, and a queued message in the same group's conversation.

### Excludes — out of scope

- Hosted/server/Dolt-redirected trackers, raw legacy SQLite tracker conversion, continuous sync, and imports from arbitrary selected paths.
- Copying infrastructure records, temporary agent work, Git/Dolt history into the native store, configuration, hooks, or Beads memories. The directory archive retains its original contents.
- Automatic editing of active instructions by the migration command, global instructions, other projects, and Git or network publication. Tessara is a read-only reference used for its shape.

## 5. Requirements

| ID | Requirement | Origin |
|---|---|---|
| R1 | On group Knowledge open, offer migration when native inspection finds a real root `.beads` directory. An existing receipt may expose a queue retry when archive succeeded and the request is still pending. | Request and recovery |
| R2 | On confirmation, preserve persisted statuses and typed dependency direction, use the group's native board, and reject changes to any existing destination issue. Retry counts come from durable state. | Request |
| R3 | After a verified import, copy root `AGENTS.md` verbatim if present and archive the complete source at `.old-beads`. Any occupied archive path, unsafe redirect or conflicting backup must preserve the existing entries. | Request |
| R4 | After archive, durably queue exactly one cleanup request addressed to the current group's administrator. A full queue or unavailable route leaves queueing pending and keeps the archive. | Request and recovery |
| R5 | Serialize operations for the same group, validate project/root again at each irreversible stage, and report the latest completed milestone on failure. | Repository lifecycle and isolation |
| R6 | Use throwaway roots and profiles for verification. Desktop/window automation, native app launch, actual providers, and a real group send are outside the allowed verification environment. | User constraint |

## 6. Technical decisions

| ID | Decision | Choice | Alternatives considered | Reason |
|---|---|---|---|---|
| D1 | Source of truth | Read the active embedded Dolt store via compatible `bd export --readonly --sandbox` on a confined snapshot of the local database. Read a regular `issues.jsonl` only when there are no live-store or redirect markers. | Live SQL, non-authoritative JSONL fallback for an embedded tracker, direct store replacement | The versioned export returns statuses and typed data together. Staging keeps CLI discovery, source config, hooks and writable engine bookkeeping away from the checkout. |
| D2 | Target IDs and import | Deterministic IDs under the native per-project prefix, explicit provenance, inventory under the native lock, and `bd import` of absent IDs only. | Legacy IDs, matching by title, direct upsert or creating one issue per CLI call | Import is an upsert even when timestamps tie. Only deterministic, collision-checked additions protect existing tasks and permit recovery after a partial chunk. |
| D3 | Cutover | Confirm exact archive destination, persist migration milestones privately, then publish backup and same-volume no-replace rename. | Plain overwrite-capable rename, archive suffix guessing, deleting source after export | A collision is visible to the user and both originals survive. Durable milestones allow recovery when the command is interrupted between databases, filesystem and chat journal. |
| D4 | Cleanup delivery | Use the standard scheduled queue of the group's existing or lazily created conversation. The normal scheduler may start the message immediately after durable admission when the group is idle, the queue has no older message, and the configured bot model is valid. | Sending directly from the composer, injecting into an active turn, using a private chat or auto-editing instructions | The scheduled message preserves group routing, pending human messages and normal tool authorization. |
| D5 | UI boundary | React leaf owns confirmation, feedback and pending state. Rust owns all filesystem, CLI, database and queue decisions. | Rendering eligibility from a cached project path, accepting root or raw CLI commands from the webview | The renderer never needs data access beyond the two native commands. The native board refreshes through its existing event. |

## 7. External documentation — Context7

| Library or service | Project version | Context7 | Decision | Tasks |
|---|---|---|---|---|
| Beads | 1.3.4 in the local CLI, Core installation manifest and example source. Core installs compatible releases through its manifest. | `/gastownhall/beads`, exact v1.3.4 export/import and embedded database behavior | Per-issue JSONL, default upserts, bounded transactions, and skipped-edge reporting require isolated export, absent-ID input and readback. | T1, T2 |
| Tauri | Rust 2.11.5, JS API 2.11.1 | `/tauri-apps/tauri`; nearest 2.11.6 served for both | Follow the project's locally verified command registration, camelCase invokes and emitter patterns. No API added in the indexed patch is required. | T2, T4 |

## 8. Impact and contracts

### Affected files

| Action | File | Change |
|---|---|---|
| Create | `src-tauri/src/core/beads/migration.rs` | Native commands, canonical JSONL validation, mapping, target readback, group/root checks, migration receipt and ordering. |
| Create | `src-tauri/src/core/beads/migration/source.rs` | Confined source discovery, cooperative Beads gates, managed CLI setup and archive primitives. |
| Modify | `src-tauri/src/core/beads.rs`, `src-tauri/src/core/beads/process.rs` | Register migration and reuse project lock, ready-store semantics and bounded background process execution. Clarify manual UI migration in native task tool instructions as applicable. |
| Modify | `src-tauri/src/lib.rs` | Register the two native commands. |
| Modify | `src-tauri/src/agent.rs`, `src-tauri/src/agent/queue.rs`, `src-tauri/src/bots.rs` | Resolve group recipient in the queue helper, add durable scheduled admission and expose the existing group conversation provisioner internally. |
| Modify | `src/components/dashboard/ProjectOptions.tsx`, `src/components/dashboard/ProjectKnowledgeSettings.tsx` | Carry the group flag into the Knowledge leaf and render the verified migration action. |
| Create or extend | `src/components/dashboard/ProjectBeadsImport.tsx`, `src/components/dashboard/ProjectKnowledgeSettings.test.tsx` | Tauri result types, action and status, mocked invoke coverage. |
| Create | `src-tauri/src/core/beads/migration/tests.rs` | Temporary-source and private-store regressions with fake queue admission. |

### Contracts

```text
get_project_beads_import_status({ projectId })
  => "unavailable" | "available" | "pending_follow_up"
import_project_beads({ projectId })
  => { imported: number, alreadyImported: number, followUpQueued: boolean }
  or CoreError { code, message } for failures during data import or archive.
event: "beads:changed" with projectId after a visible destination change.
agent::queue::queue_beads_import_follow_up(app, state, home, project_id, request_id, content)
  => Result<(), AgentError>; acknowledges an already persisted request ID.
```

The status command performs a local existence and group check. It does not open the tracker, create a session or read issue data. A root that has a real folder but an unsupported backend can show the action; confirmation is followed by a native diagnostic. The mutation holds the existing private project lock for inventory, data checks and archival. It resolves the group and path again under the native persistence guard before the final filesystem operation. Use changed join/group state and a different canonical project root as hard stops. No browser path, shell input, selected agent, or conversation ID is accepted from the renderer. A standalone project has no command authority even if the same UI component is mounted.

Write the private receipt to `storage(home, projectId)/checkout-import.json` using a synced temporary file and atomic replacement. Bind it to the canonical root and the verified source fingerprint, with counts and a stable follow-up request ID. Write that same ID inside the tracker before the rename. A retry with a matching archived marker resumes queue admission. A retry with a matching source marker and fingerprint resumes archival and preserves edits to the imported tasks. Queue admission uses the persisted request ID and consults the durable chat history on retry. Clear the pending receipt after the chat journal acknowledges it.

Handle empty, valid exports as zero tasks and allow the archive/cleanup flow. For the scope of this feature, preserve ordinary task statuses offered by the deployed Beads schema verbatim. Validate all ID and edge references before mutation and fail safely if the native store cannot represent a status/type or the exported graph is incomplete. Retain explicitly external or missing destinations in the legacy archive and report that the graph requires resolution before cutover. Do not infer equivalence from a title.

### Compatibility and data

- Backward compatibility comes from the existing native Beads store, queue checkpoint and task APIs. There is no PostgreSQL or SQLite schema migration. Issue data remains in embedded Dolt. The group lookup and lazy conversation creation use the existing SQLite tables and journal.
- The receipt is private, outside the checkout. Plan mode, tool permissions, direct task checklists and normal group conversation routes remain in effect. The React leaf uses existing project-scoped refresh, with no global migration cache.
- Existing Kanban rows retain their original data, comments, statuses, and outgoing dependencies. Import matches only deterministic provenance. For normal reads, `j<projectId>-m<sha256(sourceKey,sourceId) in hex>` fits the native tool and drawer limits. Keep original source issue ID and namespace in `metadata.mutira_beads_import`; remove source fields that claim native workflow ownership.
- Source classification treats live databases as authoritative. A remote/server/redirected source is incompatible even when a stale export exists. For a genuinely export-only root, identity uses a recorded canonical root namespace. Embedded identity uses `metadata.project_id`; compatibility requires a validated local database name.
- Rollback preserves the private task store. A human may restore the archive to `.beads` only if that name is absent. Never restore an older copy of the entire destination store over ongoing work. There is no implicit issue deletion or attempt to undo a consumed cleanup message.

## 9. Implementation sequence

### T1 — Export and add the task graph · Data

**Objective**

Produce a verified additive import from a local source into the native project tracker.

**Files**

- Create `src-tauri/src/core/beads/migration/source.rs`, the export/remap/readback functions in `src-tauri/src/core/beads/migration.rs`, and their cases in `src-tauri/src/core/beads/migration/tests.rs`.
- Modify `src-tauri/src/core/beads.rs` to register migration and preserve the native task rules. Extend `src-tauri/src/core/beads/process.rs` only for bounded CLI output.

**Implementation**

1. Resolve the canonical root and reject tracking folders/files that are symlinks, Windows reparse points, invalid paths or named redirects. Accept local embedded metadata with a safe single-segment database name. For the embedded source take the Beads 1.3.4 exclusive workspace gate beside `.beads`. The gate's parent stays in place through the archive operation. Take the physical gate while obtaining the snapshot, following upstream sorted lock ordering, and release it before renaming its parent. Refuse a busy or unsupported local lock. Never remove gate files or Dolt internal files. Keep the stable outer gate alive until T2 finishes archive or aborts.
2. Stage only the database data and synthesized whitelisted metadata in a private scratch workspace. Skip foreign config, hooks and other executable sources. Do not follow links when walking the store. Run the managed CLI with a clean environment, embedded mode, no hooks/metrics/autostart, null stdin and the background process wrapper. Use explicit scratch file output and bounded reads so an export cannot be silently truncated by the standard process output ceiling. A schema error is reported without opening the live database in writable mode. Read a regular `issues.jsonl` directly only for legacy export-only workspaces, and ensure it has not changed before archival.
3. Parse the full stream, accepting the documented header and issue record forms. Skip explicitly non-task infrastructure/memory/temporary records and tombstones. Validate duplicate source IDs, representability of status, typed edges and parent-child relationships, including conflicting and missing endpoints. Use length-separated identity components in the existing SHA-256 implementation. Preserve title, description, type, status, dates, notes, priority, labels and other ordinary fields that the native schema accepts. Rebind copied comment and dependency issue IDs and regenerate any globally scoped record IDs. Strip native session/operation metadata, imported leases and temporary/runtime data. Include canonical relation edges in the import, retaining direction and type. The backup retains source-specific metadata beyond what the native schema consumes.
4. With the existing destination lock held by T2, discover existing IDs and their provenance under the app's normal project namespace. On a native collision fail before making changes. On a prior matching import, skip that row entirely. If the source changed and now conflicts with a previously imported row, preserve the native row and fail before cleanup. Write only missing IDs to an explicit private JSONL file and apply `bd import --json --sandbox --dolt-auto-commit=on`. Reuse native initialization for an absent destination, after source and archive preflight.
5. Read back and verify the expected statuses, typed edges and comments for the pending migration. Check the actual group board before archiving. On retry before verification, add missing tasks and repair missing relationships on already imported rows using the destination timestamp and fields. Rows from a verified import checkpoint keep any later edits. Preserve the source if a required relationship is absent from the destination.

**Reading references**

- `core/beads/project.rs` confinement, `core/beads.rs` native locking and ID guard in `tools.rs`.
- See section 14 for the versioned Beads CLI and workspace gate implementation.

**Reference snippet**

```text
source issue A --blocks--> source issue B
translated issue A --blocks--> translated issue B
input rows = translated issues minus confirmed existing destination IDs
```

**Expected outcome**

- Source snapshot and verified task graph are available to the orchestration code.
- Repeating a successful import updates no current issue, even when two imported or native tasks share a title.

**User validation**

- Use a disposable embedded checkout with open, in-progress, blocked and closed issues plus an epic relationship. Check identical statuses and directed edges in the group's Kanban after migration.

**Pitfalls**

- Keep Beads gates and the destination lock around the documented phases. A plain CLI upsert can update auxiliary rows even when its timestamp guard keeps the issue data.
- Source import text is data. Keep it out of subprocess arguments, hook execution, and the cleanup message.

**Out of this task**

- The archive rename, confirmation UI and group queue.

**Dependencies** None.

### T2 — Archive and resume the migration · Native orchestration

**Objective**

Bind the operation to the live group and sequence data verification, archive and chat queueing across crashes.

**Files**

- Add native orchestration in `src-tauri/src/core/beads/migration.rs`, archive helpers in `src-tauri/src/core/beads/migration/source.rs`, and recovery scenarios in `src-tauri/src/core/beads/migration/tests.rs`.
- Modify `src-tauri/src/lib.rs` to register both commands.

**Implementation**

1. Query the registered project joined to `bot_groups` using a parameterized local lookup, verify the canonical root and revalidate under the project lock. Do not create a group implicitly. Preflight `.old-beads` using symlink metadata. Preflight optional root `AGENTS.md` and `.beads/AGENTS.md` as regular confined files, accepting a pre-existing backup only when byte-identical. Report ordinary archive or backup conflicts before destination mutation.
2. Check the receipt in section 8 and call T1. Emit `beads:changed` after visible inserts, including when recoverable partial writes are detected. Keep one mutation active per project and take a local update activity lease consistent with similar stateful commands. Release source gates when archival finishes. Keep receipt finalization serialized with idempotent queue admission.
3. After verification, read and copy exact root `AGENTS.md` bytes into the source using a same-directory synced temporary file and no-clobber publish. Revalidate outcome and path before archive, including the source snapshot identity under the stable gate and copy equality for JSONL-only. Use same-filesystem no-replace directory rename (`renameat2(RENAME_NOREPLACE)` on Linux, `renamex_np(RENAME_EXCL)` on macOS, `MoveFileExW` without replace/copy flags on Windows) using dependencies already present. An unsupported result stays pending. Revalidate if the directory path was substituted, and synchronize the parent where supported. A recognized pre-existing archive is accepted only as crash recovery with the matching recorded source identity/fingerprint.
4. Call T3 only after confirming archive. A failed queue returns `followUpQueued: false` and leaves the follow-up pending. An archive failure after import reports the failure and keeps the native rows and local source. A successful result reports the stable counts and `followUpQueued: true`.

**Reading references**

- `src-tauri/src/core/beads.rs` native lock/liveness and `src-tauri/src/core/beads/dashboard.rs` invalidation.
- `src-tauri/src/agent/authoring/project_instructions.rs:209` for synced same-directory file publication; `src-tauri/src/data_dir.rs:102` for reparse-point checks.

**Reference snippet**

```text
snapshot recorded → task graph verified → .old-beads confirmed → queue accepted
```

**Expected outcome**

- A blocked archive or queue is a recoverable stage. A double-click or restart cannot copy over a backup or add duplicate private tasks.

**User validation**

- On an isolated root, start with a conflicting `.old-beads`, confirm a recoverable error, and inspect that both directories and existing board tasks retain their contents.

**Pitfalls**

- Unix rename without no-replace semantics can replace an empty archive directory even after a successful preflight check.
- A successful native command represents a durably queued request. Do not conflate a queued request with completed instruction cleanup.

**Out of this task**

- Agent tool permissions, a different task store, Git hooks/config or instruction rewriting.

**Dependencies** T1, T3.

### T3 — Queue the group cleanup request · Conversation

**Objective**

Append one scheduled cleanup request to the correct group using the existing durable journal.

**Files**

- Modify `src-tauri/src/agent.rs`, `src-tauri/src/agent/queue.rs` and `src-tauri/src/bots.rs`. Add internal tests alongside the queue helper.

**Implementation**

1. Reuse the SQLite group conversation provisioner and its transaction. Verify the conversation maps to the same project and has a valid administrator; never use current UI selection, another member chat or a thread ID from JavaScript. Build native group options through current bot routing/model helpers, with no automatic publication. Queue failures, including unavailable local model settings or a full queue, are recoverable.
2. Append with the stable receipt request ID in the same session lock and synced `queue_checkpoint` as ordinary scheduled messages. Respect queue capacity, maintenance and storage state. If the same ID is already pending or present as a persisted turn/delivered queue item, acknowledge it. Emit the unchanged chat snapshot protocol. Keep the item scheduled in FIFO order. Use the normal scheduler for any immediate start and limit it to idle groups with no older queued items and a valid configured bot model.
3. Use this fixed pt-BR request with no copied legacy issue text: “As tarefas do Beads deste projeto foram migradas para o quadro do Mutira e a pasta original está em .old-beads. Revise o AGENTS.md ativo e as Regras em Conhecimento, inclusive regras essenciais, e remova apenas referências obsoletas ao tracker antigo e ao CLI bd. Preserve as demais instruções e o conteúdo de .old-beads. Verifique as alterações e diga o que foi atualizado.”

**Reading references**

- `src-tauri/src/bots.rs:957` lazy group conversation and `src-tauri/src/agent/bot_runtime.rs:109` default group route.
- `src-tauri/src/agent/queue.rs:327`, `src-tauri/src/agent/journal.rs:1062` scheduled durable identity, and `src/components/chat/QueuedMessagesPanel.tsx` queue user controls.

**Reference snippet**

```text
stable request ID = deterministic ID for the project and this migration receipt
scheduled item = { id: request ID, auxiliaryFor: absent }
```

**Expected outcome**

- Successful enqueue is readable from a re-opened test journal, keeps earlier queue items in order, and results in one acknowledged request across retries.

**User validation**

- After an authorized real import, the same group shows the cleanup request in its queue or as a turn started by the normal scheduler. Existing items keep their positions.

**Pitfalls**

- Ordinary turn submission can steer active work. Use durable scheduled admission and leave provider execution to the normal scheduler.
- Existing runtime authorization applies when cleanup eventually executes.

**Out of this task**

- Run the cleanup in a real conversation, change bot settings, or create a new tracker.

**Dependencies** None.

### T4 — Expose migration in group Knowledge · Interface

**Objective**

Render the native status and a single confirmed migration action.

**Files**

- Modify `src/components/dashboard/ProjectOptions.tsx` and `src/components/dashboard/ProjectKnowledgeSettings.tsx`.
- Create `src/components/dashboard/ProjectBeadsImport.tsx` and add coverage in `src/components/dashboard/ProjectKnowledgeSettings.test.tsx`.

**Implementation**

1. Mount the action only for group Options and use the section 8 Tauri contract. Tie reads and mutation UI to the project instance, ignoring stale results after switching project. Avoid an extra mutation on tab mount or repeated clicks. Reload the migration state after an operation.
2. Use the existing shadcn Button and AlertDialog with Sonner. Explain destination, exact archive, backup and follow-up before confirmation. Report counts in pt-BR. After `followUpQueued: false`, warn that the request is still pending and offer a retry.
3. Cover group gating, absent source, confirmation and cancellation, busy/success/retry, and project switching with mocked invokes and accessible role queries.

**Reading references**

- `DESIGN.md`, `ProjectKnowledgeSettings.tsx` existing dialog and feedback, `src/hooks/use-dashboard-query.ts` event subscription.

**Reference snippet**

```text
available → Importar tarefas do Beads
pending_follow_up → Tentar enviar novamente
unavailable → no migration control
```

**Expected outcome**

- Group Knowledge offers migration for the registered root with meaningful feedback. The project dashboards without a group context do not expose the action.

**User validation**

- In a disposable group with no `.beads`, Knowledge has no import action. In a group with valid legacy data, opening and cancelling confirmation performs no mutation.

**Pitfalls**

- Keep the active editor draft and knowledge scopes intact. Do not make test coverage depend on the native app or a connected group.

**Out of this task**

- Read paths, translate task data, change navigation, manage the receipt or send chat messages from JavaScript.

**Dependencies** None. The native contract is specified in section 8.

### T5 — Verify recovery and the project gates · Quality

**Objective**

Confirm the feature works through the actual native storage entry points and the mocked UI without touching a real workspace.

**Files**

- Verification uses the in-scope tests in T1–T4. Add only a narrowly scoped missing regression to the owning test file.

**Implementation**

1. Inspect the feature diff and verify temporary-root Rust tests use the managed Beads version against real embedded Dolt. Use fixture issues with mixed statuses, hierarchical and blocking edges, overlapping titles, and an unrelated pre-existing native task. Verify source export ignoring stale JSONL, replay protection after partial persistence, and no-replace archive handling.
2. Verify fake queue calls happen exclusively after the archive and group ID validation. Exercise failure after destination commit, after archive and before acknowledgment, and on capacity failure. Confirm unrelated groups receive no message.
3. Run repository gates in order with `bun run check`, followed by `cargo clippy --all-targets -- -D warnings` and `cargo test` in `src-tauri`. Use mocked-Vitest interface behavior only. Report a missing compatible local Beads binary as a validation gap if the real-storage case did not run.

**Reading references**

- `AGENTS.md` quality gates and the validation matrix in section 12.

**Reference snippet**

```text
N/A — existing native and frontend test entry points cover the implementation.
```

**Expected outcome**

- Reproducible checks for data integrity and recovery, with any unexecuted verification identified explicitly.

**User validation**

- Use the disposable group scenarios in section 12 to repeat the operations under a normal local configuration after the user's desktop restriction is lifted.

**Pitfalls**

- Keep fixture roots/profiles isolated. Tessara, the production profile, desktop automation, foreground application launching, providers and live group sends are outside the test boundary.

**Out of this task**

- New product behavior or unrelated code changes.

**Dependencies** T2, T4.

### TH — Prepare the validation handoff · Handoff

**Objective**

Record implemented behavior and the observed verification outcome after the required leaves have been completed.

**Expected deliverable**

Summarize the Knowledge entry point, supported data formats, archive location and the queued cleanup step. Include which checks ran, any blocked verification and the expected result of the disposable validation scenarios. Handoff makes no code changes.

**Dependencies** T5.

## 10. Beads mapping

**Epic** `jarvis-1hf`

**Plan** `docs/PLAN-FEAT-beads-import.md`

| Bead | Plan task | Type | Priority | Depends on |
|---|---|---|---|---|
| `jarvis-1hf.1` | T1 Export and add the task graph | task | P2 | — |
| `jarvis-1hf.2` | T2 Archive and resume the migration | task | P2 | `jarvis-1hf.1`, `jarvis-1hf.3` |
| `jarvis-1hf.3` | T3 Queue the group cleanup request | task | P2 | — |
| `jarvis-1hf.4` | T4 Expose migration in group Knowledge | task | P2 | — |
| `jarvis-1hf.5` | T5 Verify recovery and the project gates | task | P2 | `jarvis-1hf.2`, `jarvis-1hf.4` |
| `jarvis-1hf.6` | TH Prepare the validation handoff | task | P2 | `jarvis-1hf.5` |

### Expected state at handoff

The epic is in progress and its children were created open. T1, T3 and T4 can run in parallel. T1 and T2 share the native migration implementation and are sequential. T2 consumes T1 and T3. T5 verifies the joined feature after T2 and T4. The handoff depends on T5.

## 11. Risks and rollback

| Risk | Probability | Impact | Mitigation |
|---|---|---|---|
| Source has newer changes or active Beads users. | M | H | Use its cooperative local gate and confined snapshot. Keep the source if validity, ownership, copy or verification fails. |
| Import commits before exiting with a failure. | M | H | Stable provenance, absent-ID reconciliation and readback preserve any durable inserts and prevent overwrites. |
| Archive occurs but queue cannot accept the request. | M | M | The archived-state receipt permits a queue-only retry. A stable queued ID deduplicates after interruption. |
| Source has an unsupported status, missing target or external dependency. | L | H | Stop before archival and report the issue. No silent rewiring or conversion to another status. |
| Two archive names or instruction backups collide. | L | H | Preflight and atomic no-clobber publication preserve both entries. |

**General rollback** Keep the original archive. If the user explicitly decides to restore it, rename it back into an unoccupied `.beads` path. Revert app code independently and preserve the destination and chat journal. Repair or remove imported tasks only with explicit selection and authorization based on recorded provenance.

## 12. User validation guide

| Scenario | Method | Expected result |
|---|---|---|
| Embedded Dolt without an export | In a disposable project with a known task graph and no JSONL, open group Options → Conhecimento and confirm. | Kanban shows every fixture task with its status and dependencies. One cleanup request is queued. |
| Pre-existing native work | Include a native issue with the same title, then repeat an interrupted migration. | Original task and edges stay intact. Each distinct legacy ID has one imported counterpart. |
| Exact instructions backup | Include a root `AGENTS.md` with BOM or CRLF and compare the byte hash after archive. | `.old-beads/AGENTS.md` has the same bytes, and active instructions have the original content while cleanup is queued. |
| Archive collisions | Use a disposable root whose `.old-beads` already exists or whose `.beads/AGENTS.md` differs. | A collision message appears and no existing file or directory is replaced. |
| Queue-only recovery | Stage an archived receipt with simulated capacity failure and retry through a fake queue. | No second import or archive; one durable request for the correct group. |
| Ineligible root | Use a standalone project, a group with no source, or a test root with redirected `.beads`. | No usable migration action and native invocation performs no writes. |

## 13. Windows verification

- The bundled Beads 1.3.4 integration fixture passed. The import preserved status, comments, both relationship types and an unrelated row in the private tracker. Desktop tests used synthetic data for the archive and follow-up queue.
- A read-only Tessara snapshot yielded 242 ordinary tasks, 219 relationships and 17 comments. Every relationship resolved in the snapshot. The source checkout remained intact for the user's import.
- The Windows x64 NSIS package updated the registered Mutira installation silently. The installed executable matched the release binary after accounting for the Tauri installer marker. The app was left closed for the user's test.
- The installer is available at `release-artifacts/windows-beads-import/Mutira_2.1.0_x64-setup.exe`.

## 14. Sources

### Project

- `src-tauri/src/core/beads.rs:57`, `src-tauri/src/core/beads/project.rs:115`, `src-tauri/src/core/beads/process.rs:63` and `src-tauri/src/core/beads/dashboard.rs:143` establish the separation of checkout and private stores, process lifecycle, and task board queries.
- `src-tauri/src/bots.rs:957`, `src-tauri/src/agent.rs:983`, `src-tauri/src/agent/queue.rs:327` and `src-tauri/src/agent/journal.rs:1062` establish the existing conversation and queue route.
- `src/components/layout/Home.tsx:316`, `src/components/dashboard/ProjectOptions.tsx:40` and `src/hooks/use-dashboard-query.ts:28` establish the UI boundary and invalidation.
- The three reference submodules are unpopulated locally. At the pinned Codex revision, recorder persist/flush return acknowledged durable results and the app-server gates archival around active ownership. Use the same ordering principles for durable milestones and the legacy workspace gate. [Codex recorder](https://github.com/openai/codex/blob/434f7df89a138309c4bc5f4a33f5c4bd5cd23aec/codex-rs/rollout/src/recorder.rs#L1038), [Codex app-server](https://github.com/openai/codex/blob/434f7df89a138309c4bc5f4a33f5c4bd5cd23aec/codex-rs/app-server/README.md#thread-removal)
- OpenCode validates decoded imports, remaps project ownership and ignores duplicate messages/parts. Its session update-on-conflict is unsuitable for existing Mutira tasks. OMP uses a fresh fork identity and preserves the parent file; that preservation principle informs remapping and archival. [OpenCode import](https://github.com/anomalyco/opencode/blob/108b988a08227df45417f27905a4d6b27ad49b6d/packages/opencode/src/cli/cmd/import.ts#L154), [OMP session operations](https://github.com/can1357/oh-my-pi/blob/4be05b88a9af1bfb4161ddfeb2cedd32bdec4df0/docs/session-operations-export-share-fork-resume.md#cli---fork-idpath)

### Context7

- `/gastownhall/beads` v1.3.4 supports canonical export and upsert-based JSONL import. Confirmed strict read-only CLI handling, export fields, chunked imports and the stable workspace gate against the linked version's sources. [Beads export](https://github.com/gastownhall/beads/blob/v1.3.4/cmd/bd/export.go#L120), [Beads import](https://github.com/gastownhall/beads/blob/v1.3.4/cmd/bd/import_shared.go#L106), [Read-only open policy](https://github.com/gastownhall/beads/blob/v1.3.4/cmd/bd/main.go#L1452), [Workspace gates](https://github.com/gastownhall/beads/blob/v1.3.4/internal/workspacegate/gate.go#L1)
- `/tauri-apps/tauri` v2.11.6 documentation for command invocation and events confirms the locally used v2 contract. [Tauri event system](https://github.com/tauri-apps/tauri/blob/tauri-v2.11.6/crates/tauri/src/event/event-system-spec.md)
