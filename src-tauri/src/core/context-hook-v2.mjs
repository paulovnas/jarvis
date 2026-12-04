// Translate Jarvis memory events to the public Context-mode 2 hook interface.
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";

const storage = process.env.CONTEXT_MODE_DIR;
if (!storage) throw new Error("Jarvis context storage is required");
const data = join(storage, "v2");
mkdirSync(data, { recursive: true, mode: 0o700 });
const checkpoint = join(data, "jarvis-resume.txt");
const hook = fileURLToPath(new URL("./node_modules/context-mode/hook.mjs", import.meta.url));
let raw = "";
for await (const chunk of process.stdin) {
  raw += chunk;
  if (Buffer.byteLength(raw) > 1024 * 1024) throw new Error("Hook input too large");
}
const input = JSON.parse(raw);

function invoke(event, fields) {
  const result = spawnSync(process.execPath, ["--no-warnings", hook, "--agent", "claude-code"], {
    input: JSON.stringify({ hook_event_name: event, session_id: input.session_id, cwd: input.cwd, ...fields }),
    encoding: "utf8",
    timeout: 8000,
    maxBuffer: 65536,
    env: { ...process.env, CONTEXT_MODE_DATA_DIR: data, CLAUDE_CODE_SESSION_ID: input.session_id },
  });
  if (result.error || result.status !== 0 || result.stderr?.trim()) throw new Error("Context-mode hook failed");
  if (!result.stdout.trim()) return "";
  return (JSON.parse(result.stdout).hookSpecificOutput?.additionalContext ?? "")
    .replaceAll("mcp__plugin_context-mode_context-mode__ctx_search", "ctx_search");
}

function save(text) {
  const temporary = `${checkpoint}.${process.pid}.tmp`;
  writeFileSync(temporary, text.slice(0, 16000), { mode: 0o600 });
  renameSync(temporary, checkpoint);
}

function read() {
  return existsSync(checkpoint) ? readFileSync(checkpoint, "utf8").slice(0, 16000) : "";
}

function legacyResume() {
  const sessions = join(storage, "sessions");
  if (!existsSync(sessions)) return "";
  for (const file of readdirSync(sessions, { withFileTypes: true }).filter(entry => entry.isFile() && /^[a-f0-9]+\.db$/.test(entry.name)).slice(0, 32)) {
    let db;
    try {
      db = new DatabaseSync(join(sessions, file.name), { readOnly: true });
      const row = db.prepare("SELECT substr(snapshot, 1, 16000) AS snapshot FROM session_resume WHERE session_id = ?").get(input.session_id);
      if (row?.snapshot) return row.snapshot;
    } catch {
      // An older database without a saved resume remains untouched.
    } finally {
      db?.close();
    }
  }
  return "";
}

let context = "";
switch (input.event) {
  case "session_start":
    invoke("SessionStart", { source: "resume" });
    context = read() || legacyResume();
    break;
  case "user_prompt":
    invoke("UserPromptSubmit", { prompt: input.text.slice(0, 16000) });
    break;
  case "post_tool": {
    const names = { bash: "Bash", read: "Read", write: "Write", edit: "Edit", list: "Glob", search: "Grep" };
    const name = names[input.name] ?? input.name;
    const args = { ...input.args, file_path: input.args?.path };
    invoke(input.failed ? "PostToolUseFailure" : "PostToolUse", {
      tool_name: name, tool_input: args, tool_use_id: input.call_id,
      ...(input.failed ? { error: input.output.slice(0, 4000) } : { tool_response: input.output.slice(0, 16000) }),
    });
    break;
  }
  case "pre_compact":
    context = invoke("SessionStart", { source: "compact" }) || read() || legacyResume();
    if (context) save(context);
    break;
  case "post_compact":
    if (input.text) save(`Jarvis compaction summary\n${input.text.slice(0, 8000)}\n${read()}`);
    break;
  case "turn_end":
    // Jarvis persists the assistant response in its conversation journal.
    break;
  default:
    throw new Error("Unknown internal hook");
}
process.stdout.write(JSON.stringify({ context: context.slice(0, 16000) }));
