# PLAN-FEAT-chat-message-receipts

> - **Created** 2026-12-06
> - **Type** FEAT
> - **Status** Implemented and verified with automated checks on Windows
> - **Complexity** XL
> - **Beads epic** `jarvis-cs0`
> - **Tasks** 9, including handoff

## 1. Objetivo

Show the forwarding and seen state of human and Bot messages in Mutira’s direct Bot chats and groups. A person can open a message’s status to see the addressed participant and the confirmed readers, including during an active run. In General settings, the owner can choose whether new human messages wait in the queue or reach the addressed Bot at its next safe input boundary.

## 2. Estado atual

| Evidence | Location | Consequence |
|---|---|---|
| Normal desktop and companion sends ultimately use `start_agent_turn` and `start_agent_turn_admitted`. The remote `message` RPC calls the same command. `address` resolves the direct Bot, a group mention or the coordinator. | `src-tauri/src/agent.rs:2332`, `src-tauri/src/agent/remote.rs:931`, `src-tauri/src/agent/bot_runtime.rs:109`, `src/hooks/use-chat.ts` | Resolve the destination and read the host preference once in Rust. |
| During an active run, direct chat uses the durable queue. Human group admission already attempts `steer_active_bot` and `dispatch_addressed_bot` before queueing. `promote_queued` is the explicit Enviar agora path and expects the same root speaker. | `src-tauri/src/agent.rs:2446`, `src-tauri/src/agent/queue.rs:317`, `src-tauri/src/agent/queue.rs:554`, `src-tauri/src/agent/workflow/bots.rs:862`, `src-tauri/src/agent/workflow/bots.rs:1086` | Queued mode must gate the automatic group shortcuts too. The manual path reports acceptance by the mailbox. |
| A queued ID is reused on reservation. `snapshot_data` projects pending auxiliaries into the active turn before injection. Group worker corrections and direct addresses also have an early root mirror. `inject_auxiliary` commits `_jarvis_queue_id` before the queue checkpoint. | `src-tauri/src/agent/queue.rs:54`, `src-tauri/src/agent/queue.rs:144`, `src-tauri/src/agent/queue.rs:408`, `src-tauri/src/agent/queue.rs:620`, `src-tauri/src/agent.rs:1213` | A bubble, root preview or queue removal confirms admission only. Keep the stable message ID through all paths. |
| Jarvis applies guidance before preparing the next inference. Claude stages it on a timer and writes it through a tool response or a continuation after a result. Muse uses the bridge for tool results and a `turn/start` continuation after `turn/completed`. | `src-tauri/src/agent.rs:4052`, `src-tauri/src/agent.rs:4400`, `src-tauri/src/agent/claude_executor/mod.rs:251`, `src-tauri/src/agent/claude_executor/mod.rs:679`, `src-tauri/src/agent/muse_executor.rs:318`, `src-tauri/src/agent/muse_executor.rs:412` | Observations must bind to the exact request or tool result and its destination. |
| `bot_message` creates a real `GroupMessage` plus a targeted hub inbox entry or a peer reply job. Delegation and returned summaries also publish public rows. `Hub::drain` currently persists removal before `Execution::inbox` writes the wire. Job IDs identify runs. `Speaker.id` identifies a person or Bot. | `src-tauri/src/agent/workflow/bots.rs:233`, `src-tauri/src/agent/workflow/bots.rs:741`, `src-tauri/src/agent/workflow/bots.rs:819`, `src-tauri/src/agent/workflow.rs:402`, `src-tauri/src/agent/workflow.rs:1298`, `src-tauri/src/agent/workflow/storage.rs:632` | Propagate the public target into the assigned runtime. For receipt-bearing inbox entries, persist the destination copy before retiring the source entry. |
| `group_messages_seen` is a cursor advanced while building bounded reference strings. References can omit rows, truncate text or appear before a successful request. `bot_group_history` can return a targeted page or excerpt. | `src-tauri/src/agent/bot_runtime.rs:237`, `src-tauri/src/agent/bot_runtime.rs:439`, `src-tauri/src/agent/bot_runtime/group.rs:185`, `src-tauri/src/agent/bot_runtime/group.rs:301`, `src-tauri/src/agent/bot_runtime/group.rs:393` | These cursors and previews supply no message receipt. |
| Reactions validate a `(turnId, kind, messageId)` against the public message, use a local SQLite side table and broadcast one conversation ID. Main and companion share the compact `Transcript`. Remote has a separate transcript and polls the host. Unread uses window focus and a 350 ms dwell at conversation level. | `src-tauri/src/agent/reactions.rs:33`, `src-tauri/src/agent/reactions.rs:189`, `src-tauri/src/persistence.rs:861`, `src/components/chat/Transcript.tsx:120`, `src/components/companion/Companion.tsx:159`, `src/remote/RemoteApp.tsx:192`, `src/hooks/use-unread-conversations.ts:15` | Reuse public message identities and the sidecar pattern. Observe actual message exposure in each chat transcript. |
| General settings loads `systemSnapshotSchema` and uses the existing native preference store and `system:changed` event. | `src/core/system-preferences.ts:45`, `src/components/settings/SystemSettings.tsx:45`, `src-tauri/src/system.rs:213`, `src-tauri/src/system.rs:1055` | The setting belongs in General › Conversas. Its default also covers legacy profiles. |

## 3. Estado desejado

- An accepted message can be `Na fila` in the composer, `Aguardando destinatário` in the transcript, `Entregue` when the destination runtime accepts its actual input, or `Visto` when the recipient supplies observable evidence. A definitive failure before delivery displays `Não entregue`. Opening the indicator shows the intended recipient and the participants with confirmed delivery or exposure. The icon and summary follow the addressed recipient even if a human observer has already seen a Bot-to-Bot post.
- A Bot supplies seen evidence when a model response or completed provider tool call from the correlated input starts processing. Product copy can explain `O bot começou a processar esta mensagem.` The profile owner supplies seen evidence when a committed Bot message becomes visible in the focused chat transcript. A public Bot post in a group is available to the owner even when addressed to another Bot.
- An idle destination starts normally in either mode. `Em fila` is the default and waits behind the active conversation turn, including human mentions during group work. `Instantâneo` uses the next safe input boundary and existing group slots. A destination without an eligible handoff keeps the message in the durable queue. Confirmed history stays available after navigating, reopening or reconnecting.

## 4. Escopo

### Inclui

- Human openings, queued follow-ups and live corrections. Actual Bot group posts, public assignments and replies, committed Bot question cards and public final replies. Direct Bot chats, Bot project chats and Bot groups returned by `bots::conversation_route`.
- Main window, opened companion chat and paired browser chat. The remote presentation needs public Bot group rows as well as existing human/auxiliary/final rows to expose the same stable targets.
- Global host preference for interactive human sends in these Bot conversations, native receipt storage and participant-level presentation. Existing real Bot routing also produces receipts when the human preference is queued.

### Exclui — não fazer

- Historic acknowledgment backfill, presence-based inference, unread counts as message confirmations, synthetic welcome or fallback question rows, streaming drafts, internal tool cards, artifacts and reactions as separate delivery events.
- Forced cancellation, mid-generation provider injection, new Bot actions, cross-conversation forwarding, new identities for paired devices, changing staffing limits or starting an idle Bot for a post whose `requestReply` is false.
- Expanding the preference to raw project agent chats, `submit_live_routed`, automatic publication, Beads import follow-ups or system-generated runs. Routine transcript previews and archive-only lookups do not mint Bot receipts in this scope.

## 5. Requisitos

| ID | Requirement | Origin |
|---|---|---|
| R1 | A pending send SHALL preserve its ID, recipient and routing options across reservation, edit, promotion, retry and the normal process restart path. Removing to draft or deleting cancels the pending send. | Queue contract, request |
| R2 | Queued mode SHALL bypass automatic live correction and parallel mention dispatch for new human sends in a working group. Instant mode SHALL claim only a compatible open mailbox or existing eligible sibling slot. Neither mode changes a previously admitted message. | Request, queue contract |
| R3 | Deliveries and seen evidence SHALL be established separately, idempotently per exact participant and message. Missing, cancelled, failed and uncertain attempts SHALL preserve confirmed facts. A definitive failure before acceptance can close waiting, while an actual retry can reopen it. | Request, recovery rules |
| R4 | The status control SHALL be usable by keyboard and touch and show the actual participant names, confirmation state and local timestamps. It SHALL remain visible without hover on supported transcript rows. | Request, `DESIGN.md` |
| R5 | The owner SHALL be marked seen only for eligible committed Bot messages at the viewport boundary in the selected, focused and unobstructed chat. Hidden windows, sidebar activity and overscan SHALL leave receipts unchanged. | Request, existing focus semantics |
| R6 | Desktop, dock and authenticated remote SHALL read current receipts using the same root conversation IDs. Only Rust SHALL assign Bot identity, stage or timestamps. A paired device represents the same `human` participant. | Existing shared host and identity model |
| R7 | Older profiles SHALL default to queued and older messages without evidence remain neutral. Receipt I/O failure SHALL leave the authoritative journal, queued work and access rules usable. | Compatibility, durability |

## 6. Decisões técnicas

| ID | Decision | Choice | Alternatives rejected | Rationale |
|---|---|---|---|---|
| D1 | Send policy | Read `ChatSendMode` once at native interactive admission. Retain global FIFO for scheduled work and FIFO for live inserts to the same Bot. An older scheduled intent for the same Bot prevents auto-promotion of a newer one. Other Bots use existing independent capacity. Enviar agora is an explicit override on its currently supported root path. | Immediate stop/restart, frontend policy, bulk promotion after a settings change | Existing routing knows the actual recipient and current run. Queue and draft semantics remain observable. |
| D2 | Proof boundary | Delivered means the complete message or its normal attachment/skill encoding has entered the exact recipient’s executable input at a validated send boundary. Seen is the first attributable model output event. The owner is delivered at durable public publication and seen after qualified exposure of the message in the active transcript. | Presence or running state, journal mirror, queue promotion, generic stream activity or receipt guessed from a reply | Source and confirmation evidence can be audited per message, without pretending to observe comprehension. |
| D3 | Identity | Use the existing `Speaker` IDs, including `human`. Use the existing reaction addressing for public rows and stable human message ID across queue transitions. Root conversation and turn IDs remain public. Worker run and tool IDs serve only as correlation. | Deriving participant identity from display names, current roster, worker ID or device name | Renames, retries and concurrent workers can preserve attribution. |
| D4 | Storage and read model | Use an additive SQLite sidecar initialized alongside `chat_reactions`. JSONL remains authoritative for message text, order, queue and recoverability. The sidecar holds only native tracking and evidence, queried by visible root turn IDs. Broadcast a scoped invalidation after a committed change. | Extending every streamed snapshot, rescanning the whole journal, global read cursor, or new storage service | Follows the existing bounded message annotation model. Receipt updates can arrive independently of stream revisions. |
| D5 | Group evidence | Track directed runtime delivery, plus actual owner exposure of public rows. Leave ordinary group reference strings and `bot_group_history` outside the receipt path. An explicit history read could qualify if an exact full result were correlated with accepted model input, including all paged chunks and tool-output truncation. A successful archive call alone supplies insufficient evidence. | Roster fan-out or inferring an exact read from `group_messages_seen` and tool metadata | Prioritizes real communication already present in the chat. Extend only if the product requires audit of on-demand history readers. |
| D6 | Peer commit ordering | Stamp the native public key on actual message/assignment/reply payloads. For directed inbox messages, commit to the destination wire with this key before consuming the corresponding hub entry. Recover and deduplicate by that same key. | Treating `posted:true`, a manifest update, or the root bubble as delivery | `Hub::drain` before `Session::persist_turn` currently leaves a cross-file failure window. Change only receipt-bearing deliveries. |
| D7 | Presentation ownership | Rust owns storage, scope and all provider facts. React controls display, the preference row and observation of exposed items. Both React surfaces share receipt rendering and the visibility hook. | New server framework, new client-side store, deriving proof in UI | Mutira uses React/Vite and Tauri with local SQLite. Next.js, Postgres, HTTP caching and Server Components are inapplicable. |

## 7. Documentação externa — Context7

N/A — decisions reuse the project’s existing Tauri command and event wrappers, SQLite transaction pattern, Zod schema and generated IPC conventions, existing Shadcn Popover/Select and standard DOM visibility APIs. No dependency or version-sensitive framework API is introduced. `package.json`, `bun.lock` and `src-tauri/Cargo.lock` resolve React 19.2.8, Vite 7.3.6, TypeScript 5.8.3, Tailwind CSS 4.3.3, Shadcn 4.21.0 with Base UI 1.8.0, Zod 4.3.6, Tauri JS 2.11.1, Rust Tauri 2.11.5, rusqlite 0.40.2 and ts-rs 11.1.0.

## 8. Impacto e contratos

### Arquivos afetados

| Action | Files | Change |
|---|---|---|
| Modify | `src-tauri/src/system.rs`, `src/core/system-preferences.ts`, `src/core/system-preferences.test.ts`, `src/components/settings/SystemSettings.tsx`, `src/components/settings/SystemSettings.test.tsx`, `src/components/settings/TerminalSettings.test.tsx`, `src/components/chat/TerminalWorkspace.test.tsx` | Native and UI definitions of the persisted setting, including typed snapshots in shared test fixtures. |
| Create / modify | `src-tauri/src/agent/message_receipts.rs`, `src-tauri/src/agent/message_receipts.sql`, `src-tauri/src/persistence.rs`, `src-tauri/src/agent.rs`, `src-tauri/src/agent/reactions.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/companion/dock.rs`, `src-tauri/src/agent/companion_chat.rs` | Native receipt store, scoped commands and cleanup. |
| Modify | `src-tauri/src/agent.rs`, `src-tauri/src/agent/queue.rs`, `src-tauri/src/agent/turn_state.rs`, `src-tauri/src/agent/tests.rs`, `src-tauri/src/agent/history.rs`, `src-tauri/src/agent/provider/conformance.rs`, `src-tauri/src/agent/workflow/bots.rs`, `src-tauri/src/agent/workflow.rs`, `src-tauri/src/agent/workflow/storage.rs`, `src-tauri/src/agent/workflow/dispatch.rs`, `src-tauri/src/agent/workflow/guidance.rs`, `src-tauri/src/agent/workflow/tests.rs`, `src-tauri/src/agent/bot_runtime/group.rs` | Admission policy, original message attribution and durable receipt-bearing inbox routing. |
| Modify | `src-tauri/src/agent.rs`, `src-tauri/src/agent/context_manager.rs`, `src-tauri/src/agent/provider.rs`, `src-tauri/src/agent/provider/conformance.rs`, `src-tauri/src/agent/claude_executor/mod.rs`, `src-tauri/src/agent/claude_executor/bridge.rs`, `src-tauri/src/agent/muse_executor.rs` | Correlate actual native and provider input/progress with receipt candidates. |
| Create / modify | `src/core/chat-message-receipts.ts`, `src/hooks/use-chat-message-receipts.ts`, `src/hooks/use-visible-chat-messages.ts`, `src/hooks/use-visible-chat-messages.test.tsx`, `src/components/chat/MessageReceipt.tsx`, `src/components/chat/MessageReceipt.test.tsx`, `src/components/chat/Transcript.tsx`, `src/components/chat/Transcript.test.tsx`, `src/components/chat/BotConversationTurn.tsx`, `src/components/chat/BotQuestionMessage.tsx`, `src/components/chat/UserMessageBubble.tsx`, `src/components/chat/QueuedMessagesPanel.tsx`, `src/components/chat/ChatArea.tsx` | Shared receipt contract consumer, desktop and dock transcript exposure, visible state in queue and bubbles. |
| Modify | `src-tauri/src/remote.rs`, `src-tauri/src/agent/remote.rs`, `src/remote/client.ts`, `src/remote/RemoteApp.tsx`, `src/remote/RemoteApp.test.tsx` | Authenticated remote observation and read acknowledgement for public Bot messages. |

### Contratos

```ts
type ChatSendMode = "queued" | "instant";
// SystemPreferences.chatSendMode defaults to "queued" on both boundaries.

type ChatMessageTarget = {
  turnId: string;
  kind: "user" | "correction" | "group" | "response";
  messageId: string;
};
type ChatMessageParticipantReceipt = {
  participant: BotSpeaker; // { id, name }, including id="human"
  deliveredAt: number | null;
  seenAt: number | null;
  unavailableAt: number | null;
};
type ChatMessageReceipt = {
  target: ChatMessageTarget;
  sender: BotSpeaker;
  recipient: BotSpeaker;
  participants: ChatMessageParticipantReceipt[];
};

// Native commands / app event
list_chat_message_receipts({ conversationId, turnIds }): ChatMessageReceipt[]
mark_chat_messages_seen({ conversationId, targets }): void
"chat:message-receipts-changed": conversationId

// Remote API
RPC "chat": existing result plus optional messageReceipts: ChatMessageReceipt[]
RPC "history": existing page plus optional messageReceipts: ChatMessageReceipt[]
RPC "messages_seen" mutation: { conversationId, targets }, using existing requestId
```

**Mapping.** The reaction target stays the public key with both the opening (`user`) and reply (`response`) distinguished even when both use the turn ID. A human send retains its `messageId` whether it is waiting, displayed as a `correction` or admitted as a new `user` turn. The storage identity is `(conversation_id, origin, message_id)` with origin `human`, `group` or `response`. `turn_id` and public `kind` anchor a receipt to the appropriate page. Tracking may rebind an unconfirmed human send if restored from active guidance to a later scheduled turn. The original stable ID and destination are preserved. A queued card can display `Na fila` directly from durable `queuedMessages` before a public target exists.

**Positive evidence.** A participant row includes the intended destination from the moment the tracked message has a durable public target, even when both evidence timestamps are null. Native observations fill the first delivery/seen timestamp once, using server time in Unix milliseconds. The API sorts the intended recipient first, followed by confirmed participants. `seenAt` requires an explicit delivery and cannot precede it. A failure time applies only while an attempt is definitively undelivered and is cleared on a real retry. Confirmed facts survive subsequent errors. The human observer exists on committed Bot-authored group rows, while the addressed Bot remains the summary recipient. Track names at publication/evidence time and match current avatars by ID when available.

**Executor correlation.** Use native-only `_jarvis_receipt_targets` metadata on the exact JSONL wire item, or carry the equivalent typed sidecar to the request after shaping. Initial human opens map to `user`; an active correction maps to the actual sender's root `correction`, and an assignment or peer post maps to its public `group` row. An empty or shortened item, a bounded public preview, a coordinator mirror and a worker’s inherited opening prompt must not claim another recipient’s message. For Jarvis, collect IDs from the actual kept inference input after context reduction, `provider_input` sanitation and attachment/skill processing. Record delivered at handoff of that validated request to the transport, and seen at its first non-empty model delta or fully formed tool call. A replacement request carries only the IDs it actually sends. For Claude, delivery requires a successful `send_user` write or the successful `respond` write of the correlated tool response carrying the guidance. Seen requires a new matching top-level assistant/model or tool-use event after the applicable input boundary, with old buffered chunks and child events excluded. For Muse, certify initial/continuation acceptance using the matching `turn/start` acknowledgement. For tool-result delivery use the actual bridge response write and correlate ensuing meaningful progress of that same native session/turn. Where the tool bridge only confirms a local oneshot and no write or subsequent processing can be correlated, wait for the nearest provable boundary. A first proved processing event can establish both timestamps when the adapter combines its input acceptance and processing signal. Idle/online state, status-only events, timer ticks, resets, retries and command result previews supply no proof by themselves.

**Permissions and loading.** Validate root conversation access and `bots::conversation_route` in the native commands. Bound distinct turn IDs and seen targets to 64 per batch and identifiers to 256 bytes. Resolve eligible exact targets from the active real turn or indexed journal the way reactions do. Human marks update only pre-existing, delivered `human` rows for committed incoming Bot messages. Accept target IDs only. Repeated valid marks are no-ops, and stale targets from a page change add no records. Verify Bot membership and exact input binding at dispatch. Later confirmations use that proof, and historical queries can show a recorded participant after roster removal. Publish scoped invalidation after writes. Register the commands for the main and companion chat surfaces. The remote calls use the authenticated same-origin RPC and authorization/rate/idempotency path in `src-tauri/src/remote.rs`. The remote read loop consumes only the selected room’s authorized result. No background transcript or receipt prefetch writes seen.

**Presentation.** Status precedence for the intended participant is `Visto` → `Entregue` → `Não entregue` → `Aguardando destinatário`. Ordinary scheduled rows use `Na fila` and keep the existing controls. The popover lists the intended participant and any others with proof, with named state, local time and avatar fallback. In a desktop or dock Bot bubble or question card, the human-observation anchor is the rendered receipt footer in the transcript viewport. Require full intersection of that bounded footer for 350 ms, foreground window focus, selected conversation and no occluding chat overlay. Cancel dwell on blur, page change, unmount, virtualized recycling, modal opening or scrolling off. Ignore outgoing sends, placeholders and any row with no tracked, delivered owner entry. Reuse this observer in the remote transcript with document focus/visibility. The receipt reader refreshes the loaded page after invalidation, refocus and an acknowledged seen mutation. A stale response for a different page, a hidden preview or a stream revision must not replace fresher receipts.

### Compatibilidade e dados

- Use two local SQLite tables in `agent/message_receipts.sql`. `chat_message_targets` stores `conversation_id`, `origin`, `message_id`, `turn_id`, `kind`, `sender_id`, `sender_name`, `recipient_id`, `recipient_name`. Primary key `(conversation_id, origin, message_id)`, unique public key `(conversation_id, turn_id, kind, message_id)` and a foreign key to `conversations(id) ON DELETE CASCADE`. The unique public index covers page lookup by conversation and turn. Restrict origin and public kind pairs to the three mapped cases. `chat_message_receipts` has that composite foreign key with cascade, `participant_id`, `participant_name`, nullable integer `delivered_at`, `seen_at` and `unavailable_at`, and primary key `(conversation_id, origin, message_id, participant_id)`. Check nonnegative times, `seen_at >= delivered_at` when seen, and no unavailable time once delivered. Require nonblank checked IDs and apply the ID length bound in the DAO.
- Create the empty tables and indexes in the existing `initialize_database` transaction beside `agent/reactions.sql`, like other additive auxiliary tables. There is no rewrite or backfill of existing rows or version gate change. SQLite takes its ordinary schema/write lock during startup initialization. Direct chat clear deletes scoped receipt metadata with reactions after the journal is cleared. The existing journal remains the authority even if sidecar cleanup fails, so message checks and projection prevent orphan metadata surfacing. Old messages without coverage stay unannotated and cannot be marked by a client.
- Persist authoritative queue, turn or manifest state first. Receipt writes are best effort, monotonic and repeatable using confirmed native IDs. Retry only the idempotent evidence write, never provider work for the sake of a receipt. A crash before positive evidence can leave the status at its last proved phase. A crash after destination wire commit deduplicates the next drain by public key. SQL updates and events never occur in the streaming projection loop for every token. Keep groups of proved changes batched at the input/start and first progress boundaries.
- On rollback, save `Em fila` while the new binary is active. Serialize the queued default by omitting `chatSendMode`, because the earlier `Preferences` parser rejects unknown fields. An earlier binary can leave the two side tables unused. Keep existing journals and the user’s other preferences intact. Tagged journal records are additive and use the existing `_jarvis_*` metadata sanitization.

## 9. Sequência de implementação

### T1 — Persist the native Bot send preference · system

**Objetivo**

Add a typed, host-owned setting that defaults to queued and can round-trip without breaking old profile data.

**Arquivos**

- Modify `src-tauri/src/system.rs` only, including its existing test module. `Preferences` already owns the Settings snapshot, validation and durable write.

**Implementação**

1. Add lowercase `ChatSendMode::{Queued, Instant}` and `Preferences.chat_send_mode`. Use default queued and omit the default field when serializing the disk file while returning a usable default through the UI schema.
2. Continue through `get_system_preferences`, `save_system_preferences` and `system:changed`. Keep current settings locking and full-preferences update.
3. Test legacy input without the field, valid save/reopen for `Instant`, default serialization and rejection of unrelated values.

**Referências de leitura**

- `src-tauri/src/system.rs:196`, `src-tauri/src/system.rs:1055` — existing enum/default/store pattern.

**Snippet de referência**

`chatSendMode: "queued" | "instant"` with omitted `queued` on disk.

**Resultado esperado da implementação**

- Old configuration loads with default queued. Saving survives restart without replacing other preferences.

**Orientação de validação do usuário**

- Open General › Conversas on an existing profile in a disposable environment, select Instantâneo, reopen Settings after restart and verify that Instantâneo remains selected.

**Armadilhas**

- The former `deny_unknown_fields` parser makes omitting the default significant for rollback.

**Não fazer nesta task**

- Queue routing, receipt storage or React changes.

**Dependências** None.

### T2 — Expose the send mode in General settings · interface

**Objetivo**

Let a user select `Em fila` or `Instantâneo` under General › Conversas.

**Arquivos**

- Modify `src/core/system-preferences.ts`, `src/core/system-preferences.test.ts`, `src/components/settings/SystemSettings.tsx` and `src/components/settings/SystemSettings.test.tsx`. The schema currently has no send preference and the panel already renders labeled Shadcn Select settings and saves through `save_system_preferences`. Update the typed snapshot fixtures in `src/components/settings/TerminalSettings.test.tsx` and `src/components/chat/TerminalWorkspace.test.tsx`.

**Implementação**

1. Default the schema field to `queued` and use the same saved setting path and loading/error states as the language selector.
2. Label the row `Envio de mensagens`. Use native settings layout, keyboard/touch-accessible controls and an explanatory sentence for each mode. For instant, explain that a working Bot gets the message at its next available input boundary.
3. Test missing field, correct setting selection and payload preservation.

**Referências de leitura**

- `DESIGN.md:401`, `src/components/settings/SystemSettings.tsx:166`, `src/core/system-preferences.ts:45` — settings layout and save pattern.

**Snippet de referência**

`void save({ chatSendMode: value })` through the existing typed `save` helper.

**Resultado esperado da implementação**

- The Settings control reads legacy and current snapshots and sends the agreed values.

**Orientação de validação do usuário**

- Change the option by keyboard, reopen Settings and confirm the label and current value.

**Armadilhas**

- Describe forwarding during work as the next available input point. Changing the setting applies to future messages.

**Não fazer nesta task**

- New setting windows, per-chat overrides or Rust changes. The UI tests can use the recorded Settings contract before T1 is merged.

**Dependências** None.

### T3 — Add scoped storage and the receipt IPC contract · storage/API

**Objetivo**

Persist and expose per-message delivery/read facts while keeping the application journal authoritative.

**Arquivos**

- Create `src-tauri/src/agent/message_receipts.rs` and `src-tauri/src/agent/message_receipts.sql`.
- Modify `src-tauri/src/persistence.rs`, `src-tauri/src/agent.rs`, `src-tauri/src/agent/reactions.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/companion/dock.rs` and `src-tauri/src/agent/companion_chat.rs`. The existing reaction DAO demonstrates native scope, ID validation, indexed history checks and clear behavior.

**Implementação**

1. Apply the additive schema above and implement scoped, idempotent track/deliver/see/fail/clear operations. Keep observation times immutable after confirmation. Table access should use the existing serialized `AppState::with_connection`.
2. Wire `list_chat_message_receipts`, `mark_chat_messages_seen` and the scoped invalidation. Reuse the `reactions::MessageTarget` validation pattern and implement the stricter actor and committed row checks. Keep relay identity implicit. Add tests for target isolation, same-turn user/response separation, delete and clear, rate/batch limits, duplicates and reopening an old DB with no rows fabricated.
3. Declare and serialize the separate command DTOs in `message_receipts.rs`, following the reactions pattern. The chat protocol stays at version 6 with its existing generated stream types. `agent.rs` ownership in this task is the `mod message_receipts` registration, with runtime hooks added by the dependent tasks.

**Referências de leitura**

- `src-tauri/src/agent/reactions.rs:189`, `src-tauri/src/agent/history.rs:1180`, `src-tauri/src/agent/companion_chat.rs:931`, `src-tauri/src/persistence.rs:861`, `src-tauri/src/lib.rs:153`.

**Snippet de referência**

The foreign key can match the existing reaction table’s `REFERENCES conversations(id) ON DELETE CASCADE` pattern.

**Resultado esperado da implementação**

- A receipt survives database reopen and cannot be read or written through the wrong conversation or actor. Clearing the conversation removes that scope only.

**Orientação de validação do usuário**

- In a disposable profile, clear one idle direct Bot chat after message activity and confirm that other chats still show their own receipts.

**Armadilhas**

- The same native turn ID can name two messages. Respect historical IDs after roster changes and validate the requester’s current conversation scope separately.

**Não fazer nesta task**

- No changes to model or worker dispatch, no historical backfill, no global Bot event catalog mutation.

**Dependências** None.

### T4 — Route interactive Bot sends and carry stable message keys · native runtime

**Objetivo**

Apply the setting at admission and carry routing facts from public messages into the exact recipient’s runtime.

**Arquivos**

- Modify `src-tauri/src/agent.rs`, `src-tauri/src/agent/queue.rs`, `src-tauri/src/agent/turn_state.rs`, `src-tauri/src/agent/tests.rs`, `src-tauri/src/agent/history.rs`, `src-tauri/src/agent/provider/conformance.rs`, `src-tauri/src/agent/workflow/bots.rs`, `src-tauri/src/agent/workflow.rs`, `src-tauri/src/agent/workflow/storage.rs`, `src-tauri/src/agent/workflow/dispatch.rs`, `src-tauri/src/agent/workflow/guidance.rs`, `src-tauri/src/agent/workflow/tests.rs` and `src-tauri/src/agent/bot_runtime/group.rs`. The group entry points currently run before ordinary queue reservation and can mirror input before the child consumes it. `provider/conformance.rs` changes only its session fixture here, and `workflow/guidance.rs` supplies no receipt key in its generic message constructors.

**Implementação**

1. Thread the mode into `start_agent_turn_admitted`. For queued, skip automatic live group steering/dispatch. For instant, try the same-recipient mailbox, then the group’s existing eligible addressed dispatch, then the scheduled queue. For a direct Bot, use the same eligible correction queue as for addressed active groups. Require the exact active turn and speaker at commit. Accept phases `Reserved`, `Preparing`, `Sampling`, `ExecutingTools` and `WaitingForAgents` only with `accepts_auxiliary` and `accepts_interaction`. A pending human or approval gate defers automatic forwarding. Keep the existing group wait wakeup, inherited model selection, queue order and attachment/skill validation.
2. Preserve `queue_checkpoint` and `_jarvis_queue_id` recovery. Foreground sends with an older same-destination scheduled item fall back intact to scheduled. Explicit `send_queued_message_now` retains its `delivered` wire alias for compatibility. Its Boolean only confirms promotion and never records participant delivery. Protect window races around `continue_for_auxiliary`, cancellation and pending questions. A destination that can no longer take an accepted correction returns it through existing recovery paths with the same ID, or records an undelivered terminal state if the existing run is definitively gone. Keep older messages and the owner’s draft intact.
3. Attach a receipt context to the root session using the existing state/home/app emitter at construction, and pass the same context to group workers with their actual destination bindings. Test-only session constructors use a fixture store or no receipt side effects. Track after durable publication at opening, auxiliary admission, group public row commit and a public successful response after suppression of reaction-only/redundant replies. `Session::record_group_message` covers real questions from `questions.rs` without annotating synthetic UI fallback. Human delivery starts with actual public publication. Bot rows remain waiting until T5 confirms dispatch. Detach payload collection from sidecar writes and emit outside root/worker/hub locks. Receipt storage errors cannot fail an already accepted chat send.
4. Tag the exact destination wire items in `reserve_routed_locked`, `inject_auxiliary`, `workflow::storage::worker_at`, `Execution::inbox` and settlement reply routing. For an assignment, link the public row via `.assignment_id` and the authoritative full prompt. For a worker replying to a peer, attach the public `reply:<jobId>` target only to the confirmed handoff inbox payload addressed to that exact Bot. Human replies use the public room row. Add an optional public key to native receipt-bearing hub messages, written alongside `posted_bot_messages`. Copy and commit each tracked inbox payload into the recipient wire, retire only that committed ID from the manifest, and deduplicate on re-entry or reopen. Use existing hub ordering and lock order. Legacy/unrelated hub traffic retains its current path.
5. Add tests for queued and instant direct/group with an active recipient, a waiting worker, an idle group member with/without a free slot, an older same-recipient scheduled item, cancel/finish races, accepted/recovered ID, mirror before commit and fail-before-retire. Test `bot_message` to a live peer, idle peer with `requestReply`, returned peer reply, direct question and real public response.

**Referências de leitura**

- `queue.rs:280`, `queue.rs:620`, `turn_state.rs:220`, `workflow/bots.rs:233`, `workflow/bots.rs:1086`, `workflow.rs:402`, `workflow/storage.rs:632` under `src-tauri/src/agent/`.

**Snippet de referência**

The queue already uses `auxiliary_for = Some(active.id.clone())` and `_jarvis_queue_id` to bind accepted guidance and recover the same message ID.

**Resultado esperado da implementação**

- Busy Bots receive instant messages only through a valid existing input boundary. Queued sends stay scheduled. A peer message uses one public key and one native destination item even after a failed commit.

**Orientação de validação do usuário**

- Send to an active Bot and to an idle group member in both modes. Verify that the selected destination receives the request once, the current work remains available, and fallback stays visible.

**Armadilhas**

- `snapshot_data`, `record_bot_correction` and the root’s `_jarvis_bot_handoff` preview publish before consumption. A worker’s inherited copy of the opening belongs to the coordinator’s context. Neither earns a Bot receipt.

**Não fazer nesta task**

- No new tool, no interruption on send, no use of presence or activity as positive evidence.

**Dependências** T1, T3.

### T5 — Confirm recipient delivery and processing at executor boundaries · native runtime

**Objetivo**

Record separate observable milestones from the exact input sent through Jarvis, Claude and Muse.

**Arquivos**

- Modify `src-tauri/src/agent.rs`, `src-tauri/src/agent/context_manager.rs`, `src-tauri/src/agent/provider.rs`, `src-tauri/src/agent/provider/conformance.rs`, `src-tauri/src/agent/claude_executor/mod.rs`, `src-tauri/src/agent/claude_executor/bridge.rs` and `src-tauri/src/agent/muse_executor.rs`. Existing bridge `pending_input` extracts text and advances an index, which loses message attribution.

**Implementação**

1. Carry native receipt candidates alongside the exact prepared wire entries and bridge response content. Preserve identity associations through formatting, sanitation and retry, and drop candidates for items removed, shortened to preview, replaced or left behind. Strip transport-only metadata from all provider payloads.
2. At the executor-specific boundaries in section 8, commit delivered once and seen at the first correlated model progress. Use local per-request state to prevent token-by-token writes. A failed or cancelled retry must never send receipt evidence about the wrong request or from an old CLI stream. Emit the scoped visibility event without tying it to the chat revision.
3. Extend replay/conformance tests with request payload captured, provider error before valid dispatch, successful dispatch before processing, accepted text/tool, cancellation, compaction/omission, CLI worker child or stale events, group reply and idempotent milestones following restart. Claude and Muse tests must exercise the tool-response and post-result continuation paths.

**Referências de leitura**

- `src-tauri/src/agent.rs:4326`, `src-tauri/src/agent.rs:4423`, `src-tauri/src/agent/provider.rs:243`, `src-tauri/src/agent/provider/retry.rs:41`, `src-tauri/src/agent/claude_executor/mod.rs:411`, `src-tauri/src/agent/muse_executor.rs:463`.

**Snippet de referência**

Use request-scoped candidates and existing `Delta::Text`, `Delta::Summary` or `Delta::ToolReady` evidence after the validated transport handoff. Use the native adapters’ correlated equivalent.

**Resultado esperado da implementação**

- A receipt becomes observable independently of turn completion once the respective boundary proves it. If the transport cannot establish processing after a known dispatch, the row remains `Entregue`.

**Orientação de validação do usuário**

- During a multi-step Bot request, send a correction in Instantâneo and observe the receipt move when the intended Bot reaches its next valid input and output events.

**Armadilhas**

- Cursor advance, `oneshot::send` without a write result, generation counters, a server handshake and prior buffered stream fragments cannot certify the next prompt.

**Não fazer nesta task**

- No new provider steering protocol, no speculative work replay and no new public telemetry of message content.

**Dependências** T4.

### T6 — Show per-message receipts and report actual viewport exposure · interface

**Objetivo**

Expose delivery details in the desktop and opened dock chat and provide shared presentation and observation for the web surface.

**Arquivos**

- Create `src/core/chat-message-receipts.ts`, `src/hooks/use-chat-message-receipts.ts`, `src/hooks/use-visible-chat-messages.ts`, `src/hooks/use-visible-chat-messages.test.tsx`, `src/components/chat/MessageReceipt.tsx` and `src/components/chat/MessageReceipt.test.tsx`.
- Modify `src/components/chat/Transcript.tsx`, `src/components/chat/Transcript.test.tsx`, `src/components/chat/BotConversationTurn.tsx`, `src/components/chat/BotQuestionMessage.tsx`, `src/components/chat/UserMessageBubble.tsx`, `src/components/chat/QueuedMessagesPanel.tsx` and `src/components/chat/ChatArea.tsx`. `BotConversationTurn` already attaches reactions to the true public targets and `Transcript` receives its actual viewport.

**Implementação**

1. Parse and key page receipts from the section 8 JSON contract with Zod, as `src/core/chat-reactions.ts` does. Use that contract for frontend fixtures and keep the implementation independent of Rust type generation. Read the page on selected Bot chat, event and refocus. Use stable request identity, remove subscriptions on cleanup, and recover invalidation without taking over native revision handling.
2. Add shared `MessageReceipt` using the installed Shadcn Button and Popover. Apply the labels/precedence above. Reuse `BotAvatar`, semantic colors and current compact layout. Preserve existing reactions and per-message execution actions. Label queue rows `Na fila` without creating a duplicate transcript row.
3. Mount one visibility observer at the transcript scope. `MessageReceipt` accepts a ref for an eligible incoming Bot row. Register only visible primary surfaces, use the actual scroll-area viewport and native window focus on desktop/dock, and guard dwell and deduplicated writes by exact target and batch. Use `outsideChat` and overlay state to skip file/browser/board/detail views. Keep placeholder, streaming and old untracked rows neutral.
4. Test keyboard details, names and statuses, legacy neutral rendering, switching tabs with in-flight results, hidden/out-of-view/overscan rows, focus loss during dwell, single write after actual exposure and stable rendering with reactions.

**Referências de leitura**

- `src/components/chat/BotConversationTurn.tsx:166`, `src/components/chat/Transcript.tsx:120`, `src/components/chat/use-transcript-virtualization.ts:7`, `src/components/chat/MessageReactions.tsx`, `src/hooks/use-unread-conversations.ts` and `DESIGN.md`.

**Snippet de referência**

Use the same target-key tuple as `reactionKey` and the existing Popover trigger rendered with a Shadcn Button.

**Resultado esperado da implementação**

- Every tracked public Bot-chat bubble has a readable status and details, and only incoming committed exposed Bot rows are acknowledged as seen by the owner.

**Orientação de validação do usuário**

- Keep a Bot response outside the viewport, then scroll to its footer and keep the chat focused. Verify that the receipt adds `Você` after exposure. Navigate by keyboard into the receipt and back.

**Armadilhas**

- A mounted virtual row or a global unread cursor is insufficient. Treat a hidden settings or execution-drawer layer as obstruction. The shared observer must also support paired browser focus without a Tauri dependency.

**Não fazer nesta task**

- No receipt synthesis from a setter response, model status, logical unread state or native presence.

**Dependências** None. Native integration is verified after T3 and runtime producers land.

### T7 — Attach receipts to authenticated remote chat and history · remote transport

**Objetivo**

Return the selected Bot transcript page’s receipts and accept owner viewport acknowledgements through the existing RPC.

**Arquivos**

- Modify `src-tauri/src/remote.rs` and `src-tauri/src/agent/remote.rs`, including their test modules. Remote `chat_result` already identifies Bot conversations and remote `message` shares `start_agent_turn`.

**Implementação**

1. Add optional `messageReceipts` to `chat_result` and to the bounded `history` result for actual Bot routes, using the same receipt DAO and conversation scope as T3.
2. Register `messages_seen` in the mutation allowlist and dispatch to the same scoped human mark function. Check authentication and request-id handling through existing RPC. Preserve the `queue_send_now` wire alias and shared native preference policy.
3. Test legacy/no-React-client compatibility, same `human` across devices, ack replay, bad batch/foreign IDs and absence of leaked output.

**Referências de leitura**

- `src-tauri/src/remote.rs:730`, `src-tauri/src/agent/remote.rs:330`, `src-tauri/src/agent/remote.rs:877`, `src-tauri/src/agent/remote.rs:931`.

**Snippet de referência**

`chat_result` already returns `chat`, `workflow`, `options` and `botManaged` together.

**Resultado esperado da implementação**

- Remote snapshots and page reads contain receipt facts for their scope. A paired client cannot fabricate Bot acknowledgement or address another room’s messages.

**Orientação de validação do usuário**

- In a paired browser on a disposable session, compare the selected room’s receipt times with desktop and revisit an older page.

**Armadilhas**

- Receipt changes can arrive at an unchanged chat revision. Keep native authentication, rate/batch bounds and idempotency wrapper.

**Não fazer nesta task**

- No new external listener, identity system or alternate send endpoint.

**Dependências** T3.

### T8 — Surface and acknowledge receipts in paired browser chat · interface

**Objetivo**

Support the same receipt semantics when a person opens a Bot chat from the remote browser.

**Arquivos**

- Modify `src/remote/client.ts`, `src/remote/RemoteApp.tsx` and `src/remote/RemoteApp.test.tsx`. Today the remote transcript displays human openings/corrections and projected step text, without rendering public Bot-to-Bot rows.

**Implementação**

1. Parse optional receipt extensions for current and older pages. Only the active conversation’s authenticated poll can update its receipts. Keep existing abortion, tab-visibility, history and reconnect logic. Apply receipt updates even with same chat revision and refetch older-page receipts when a foreground mark affects them.
2. For Bot-managed rooms, render actual public group message rows and their sender/recipient identity with the existing compact remote structure and shared `MessageReceipt`. Reuse the chronological source ordering of opening, corrections, real group rows and final response. Do not attach receipts to stream steps and synthetic question placeholders. An actual public question can acknowledge exposure only where the authored question content is rendered. Preserve the existing actions and pending forms.
3. Use the shared visibility observer with the correct viewport, bound mutations, and update after subsequent authenticated data. Test remote Bot-to-Bot rows, same chat revision plus receipt change, hidden/disconnected/expired clients, exposure/navigation and independent chat scope.

**Referências de leitura**

- `src/remote/client.ts:21`, `src/remote/RemoteApp.tsx:127`, `src/remote/RemoteApp.tsx:192`, `src/remote/RemoteApp.tsx:412` and the components from T6.

**Snippet de referência**

Use the selected room’s existing polling cadence, `RemoteClient.mutate` and the shared receipt-popover contract.

**Resultado esperado da implementação**

- A paired browser shows the same facts including real group posts and records an exposed message once for the existing owner identity.

**Orientação de validação do usuário**

- Open a group in a paired browser. Compare a live Bot-to-Bot post with desktop, then view an incoming Bot message on the phone and verify `Você` on both surfaces.

**Armadilhas**

- Step text can be internal or transient. A poll from the prior conversation or a background tab must not mark, replace, or invent receipts.

**Não fazer nesta task**

- No new remote settings page or remote copy of advanced desktop execution details.

**Dependências** T6, T7.

### TH — Prepare the user validation handoff · handoff

**Objetivo**

Consolidate the final behavior, test results actually available and verified limitations after all implementation tasks. No code changes.

**Entrega esperada**

- Summarize the implemented modes and who can generate receipts. Run lint, typecheck and the frontend suite, then verify the native code with strict Clippy and the Rust tests in `src-tauri`. Report actual results and any verification that remains pending. The user requested that app builds and installed-app testing wait for the next build request.

**Dependências** T2, T5, T8.

## 10. Mapeamento Beads

**Epic** `jarvis-cs0`

**Plan** `docs/PLAN-FEAT-chat-message-receipts.md`

| Bead | Plan task | Type | Priority | Depends on |
|---|---|---|---|---|
| `jarvis-cs0.1` | T1 — Persist native preference | task | P2 | None |
| `jarvis-cs0.2` | T2 — Expose mode settings | task | P2 | None |
| `jarvis-cs0.3` | T3 — Add receipt storage and IPC | task | P2 | None |
| `jarvis-cs0.4` | T4 — Route sends and carry keys | task | P2 | `jarvis-cs0.1`, `jarvis-cs0.3` |
| `jarvis-cs0.5` | T5 — Confirm executor receipts | task | P2 | `jarvis-cs0.4` |
| `jarvis-cs0.6` | T6 — Show desktop receipts | task | P2 | None |
| `jarvis-cs0.7` | T7 — Attach remote receipts | task | P2 | `jarvis-cs0.3` |
| `jarvis-cs0.8` | T8 — Show paired browser receipts | task | P2 | `jarvis-cs0.6`, `jarvis-cs0.7` |
| `jarvis-cs0.9` | TH — Handoff | task | P2 | `jarvis-cs0.2`, `jarvis-cs0.5`, `jarvis-cs0.8` |

### Estado esperado no momento da entrega

- The epic and all implementation tasks start open and unassigned.
- T1, T2, T3 and T6 can start independently. After T3, the remote API can progress alongside native admission when T1 is done. The handoff waits for T2, T5 and T8.

## 11. Riscos e rollback

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Marking a mirror or a truncated transcript excerpt as delivered/seen | M | H | Bind evidence to exact input, request and participant. Test old/child output, suppression and omitted items. |
| Direct auxiliary or peer inbox races with drain, cancellation, retry or crash | M | H | Check exact target at commit. Use the existing durable queue and copy-before-retire protocol for peer rows with stable deduplication keys. Keep positive facts monotonic. |
| DB sidecar is unavailable between accepted chat action and observation | L | M | Preserve the authoritative action and keep the last proved scope. Reconcile only idempotent receipt writes with evidence still present. |
| Hidden, prefetched or virtualized rows appear read | M | H | Observe a focused selected transcript’s actual footer region. Cancel dwell on blur, obstruction, scroll and scope changes. |
| Web client receives old-room or stale poll results | M | M | Bound responses by current scope and request sequence. Use idempotent owner marks and refresh through the existing poll. |

**Rollback geral** Save the queued default and revert the feature code. Empty or populated additive SQLite tables can remain. No message journal or queue rewrite is needed. Make a normal profile backup before any release-level restoration of pre-feature settings.

## 12. Guia de validação do usuário

| What to test | How | Expected behavior |
|---|---|---|
| Default and individual delivery | On a legacy-shaped disposable profile, open General › Conversas, start work with a Bot, then send two follow-ups. | Em fila is selected. Follow-ups stay in insertion order and show real delivery/seen only after their respective admission and processing. |
| Safe instant guidance | Choose Instantâneo. Send during a multi-step Bot run and during a phase without a safe immediate input. Use the same scenarios with native, Claude and Muse executors. | Existing work remains intact. The eligible message advances at the first safe boundary and shows receipt evidence before final completion when available. Pending and failed attempts never show a guessed check. |
| Group routing and named readers | While a group is working, mention the coordinator and an active or idle worker in both modes. Trigger a real Bot-to-Bot post and use the receipt control. | Only real recipients get Bot evidence. Actual directed delivery can arrive while other Bots are still working. A fallback remains queued. The roster, presence and reference previews do not supply receipt facts. |
| Own visibility | Keep a committed Bot message above or below the viewport, switch chats or open a covering panel. Return to its footer and focus the chat. | No receipt from overscan or background. `Você` appears after foreground exposure of the actual incoming bubble. |
| Recovery and scope | Queue a message, stop before delivery, reopen the app and resume using the normal controls. Browse backwards and switch between chats. | Durable fields and stable identity survive applicable recovery. Previously confirmed receipts persist with no legacy backfill or cross-chat leakage. |
| Paired browser | View a real Bot-to-Bot message and an incoming human-addressed reply from a paired device. Observe its receipt on desktop and background the phone. | Both surfaces identify the same participant and statuses. Background polling does not claim a seen receipt. |

## 13. Pendências e bloqueios

- No material product decision remains. Per-message seen covers directed consumption and actual owner exposure. Archive-only reader auditing would need a different explicit product requirement.
- The tests and user scenarios belong to implementation and acceptance. No automated or native application checks were run for this plan.

## 14. Fontes

### Projeto

- `src-tauri/src/agent.rs:983`, `:1213`, `:2332`, `:2446`, `:4052`, `:4326`, `:4423`, `:5704` — reservation, projection, native admission, inference and terminal persistence.
- `src-tauri/src/agent/queue.rs:317`, `:408`, `:554`, `:620`, `:706`, `:727`; `src-tauri/src/agent/turn_state.rs:220` — scheduling, promotion, durable injection and mailbox transitions.
- `src-tauri/src/agent/workflow/bots.rs:233`, `:741`, `:819`, `:862`, `:1086`; `src-tauri/src/agent/workflow.rs:402`, `:1298`; `src-tauri/src/agent/workflow/storage.rs:632`; `src-tauri/src/agent/bot_runtime/group.rs:84`, `:301`, `:393` — Bot-to-Bot routing, worker inputs and public history limits.
- `src-tauri/src/agent/claude_executor/mod.rs:251`, `:303`, `:411`, `:679`; `src-tauri/src/agent/muse_executor.rs:318`, `:412`, `:463` — real native handoff/progress signals.
- `src-tauri/src/agent/reactions.rs:33`, `:189`, `:236`; `src-tauri/src/persistence.rs:802`, `:861`; `src-tauri/src/agent/history.rs:1180`; `src-tauri/src/remote.rs:730`; `src-tauri/src/agent/remote.rs:330`, `:931` — SQLite sidecar, message identity, scope and paired RPC.
- `src/core/system-preferences.ts:45`, `src/components/settings/SystemSettings.tsx:166`, `src/hooks/use-chat-reactions.ts`, `src/hooks/use-unread-conversations.ts`, `src/components/chat/BotConversationTurn.tsx:166`, `src/components/chat/Transcript.tsx:120`, `src/remote/RemoteApp.tsx:192`, `DESIGN.md:401`, `package.json`, `bun.lock`, `src-tauri/Cargo.lock` — host preferences, UI, versions and quality gates.

### Referências de arquitetura

- Codex checks the expected active turn before steering and handles mailbox delivery independently of activity state. The separate thread receipt demonstrates durable evidence with scoped revisions. Mutira adopts exact-run checks and independent evidence, with per-message participant facts. [Steering integration tests](https://github.com/openai/codex/blob/434f7df89a138309c4bc5f4a33f5c4bd5cd23aec/codex-rs/app-server/tests/suite/v2/turn_steer.rs#L258), [Rust input queue](https://github.com/openai/codex/blob/434f7df89a138309c4bc5f4a33f5c4bd5cd23aec/codex-rs/core/src/session/input_queue.rs#L522), [Thread read state](https://github.com/openai/codex/blob/434f7df89a138309c4bc5f4a33f5c4bd5cd23aec/codex-rs/app-server/README.md#thread-read-state-experimental).
- OpenCode persists a prompt then uses a single existing session runner that re-reads the latest input. Mutira keeps its current queued intent and active mailbox distinction while adopting boundary-based consumption. [Prompt admission and loop](https://github.com/anomalyco/opencode/blob/108b988a08227df45417f27905a4d6b27ad49b6d/packages/opencode/src/session/prompt.ts#L1054), [Session run state](https://github.com/anomalyco/opencode/blob/108b988a08227df45417f27905a4d6b27ad49b6d/packages/opencode/src/session/run-state.ts).
- OMP separates steering from follow-ups, drains steering after tool batches and preserves queued steering on external abort. It also supports one explicit provider-accepted live-steering protocol with fallback to queued delivery. Mutira can use its existing adapters’ verified boundaries without introducing that transport. [Agent loop](https://github.com/can1357/oh-my-pi/blob/4be05b88a9af1bfb4161ddfeb2cedd32bdec4df0/packages/agent/src/agent-loop.ts#L1950), [Live steering channel](https://github.com/can1357/oh-my-pi/blob/4be05b88a9af1bfb4161ddfeb2cedd32bdec4df0/packages/agent/src/live-steering.ts), [Queue preparation tests](https://github.com/can1357/oh-my-pi/blob/4be05b88a9af1bfb4161ddfeb2cedd32bdec4df0/packages/agent/test/queued-message-preparation.test.ts).

### Context7

- N/A — the plan adds no dependency and uses the named repository conventions.
