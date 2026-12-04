// Retain the Jarvis tool names and approval routes when the managed server speaks v2.
import { spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";

const storage = process.env.CONTEXT_MODE_DIR;
if (!storage) throw new Error("Jarvis context storage is required");
const legacyContent = join(storage, "content");
const child = spawn(process.execPath, [
  "--no-warnings", fileURLToPath(new URL("./server.mjs", import.meta.url)), "--agent", "claude-code",
], {
  env: { ...process.env, CONTEXT_MODE_DATA_DIR: join(storage, "v2"), CLAUDE_CODE_SESSION_ID: process.env.CLAUDE_SESSION_ID ?? "" },
  stdio: ["pipe", "pipe", "inherit"],
});

const aliases = {
  ctx_execute_file: "ctx_execute",
  ctx_batch_execute: "ctx_batch",
  ctx_fetch_and_index: "ctx_index",
};

function schema(properties, required = []) {
  return { type: "object", properties, required, additionalProperties: false };
}

function projectTools(tools) {
  const named = new Map(tools.map(tool => [tool.name, tool]));
  const tool = (name, description, inputSchema) => ({ name, description, inputSchema });
  const execute = named.get("ctx_execute")?.inputSchema?.properties;
  const batch = named.get("ctx_batch")?.inputSchema?.properties;
  const index = named.get("ctx_index")?.inputSchema?.properties;
  const search = named.get("ctx_search")?.inputSchema?.properties;
  if (!execute || !batch || !index || !search || !named.has("ctx_stats")) {
    throw new Error("The managed Context-mode server is missing required tools");
  }
  const { language, code, intent, timeoutMs: timeout } = execute;
  return [
    tool("ctx_execute", named.get("ctx_execute").description, schema({ language, code, intent, timeout }, ["language", "code"])),
    tool("ctx_execute_file", "Analyze a project file by path. Read via the CTX_FILE environment variable in the code. Return only the relevant output.", schema({ path: execute.file, language, code, timeout, intent }, ["path", "language", "code"])),
    tool("ctx_batch_execute", "Run project commands in sequence and search the indexed results using the supplied queries.", schema({
      commands: { type: "array", minItems: 1, items: schema({ label: { type: "string" }, command: { type: "string" } }, ["label", "command"]) },
      queries: batch.queries,
    }, ["commands", "queries"])),
    tool("ctx_index", named.get("ctx_index").description, schema({ path: index.path, content: index.content, source: index.source })),
    tool("ctx_fetch_and_index", "Fetch and index one public URL under an optional source label.", schema({ url: index.url, source: index.source }, ["url"])),
    tool("ctx_search", named.get("ctx_search").description, schema({
      ...search,
      limit: { type: "integer", minimum: 1, description: "Accepted for compatibility. Context-mode 2 controls the page size." },
    }, ["queries"])),
    named.get("ctx_stats"),
  ];
}

const legacyFilePrelude = {
  javascript: 'const FILE_CONTENT = (await import("node:fs")).readFileSync(process.env.CTX_FILE, "utf8");\n',
  typescript: 'const FILE_CONTENT = (await import("node:fs")).readFileSync(process.env.CTX_FILE, "utf8");\n',
  python: 'import os as _jarvis_os\nwith open(_jarvis_os.environ["CTX_FILE"], encoding="utf-8") as _jarvis_file:\n    FILE_CONTENT = _jarvis_file.read()\n',
  shell: 'FILE_CONTENT=$(cat -- "$CTX_FILE")\n',
};

function call(name, args) {
  if (name === "ctx_execute" || name === "ctx_execute_file") {
    const { path, timeout, language, code, intent } = args;
    if (typeof code !== "string" || !code || (name === "ctx_execute_file" && (typeof path !== "string" || !path))) {
      throw new Error("Provide code and, for file analysis, a project-relative path.");
    }
    const useLegacyFile = name === "ctx_execute_file" && /\bFILE_CONTENT\b/.test(code);
    const prelude = useLegacyFile ? legacyFilePrelude[language] : "";
    if (useLegacyFile && typeof prelude !== "string") throw new Error("Read the file using CTX_FILE in this language.");
    return { language, code: (prelude ?? "") + code, intent, timeoutMs: timeout, file: name === "ctx_execute_file" ? path : undefined };
  }
  if (name === "ctx_batch_execute") {
    if (args.cwd || args.timeout != null || (args.concurrency != null && args.concurrency !== 1) ||
        (args.query_scope && args.query_scope !== "batch")) {
      throw new Error("Context-mode 2 runs batches sequentially in the active project. Use ctx_execute for a custom timeout.");
    }
    return { commands: args.commands.map(item => item.command), queries: args.queries };
  }
  if (name === "ctx_fetch_and_index") {
    if (args.requests || args.force || args.ttl != null) throw new Error("Context-mode 2 accepts one URL per call.");
    return { url: args.url, source: args.source };
  }
  if (name === "ctx_search") {
    const { limit: _legacyLimit, contentType, ...rest } = args;
    if (contentType) throw new Error("Context-mode 2 searches all indexed content types.");
    return rest;
  }
  if (name === "ctx_index") return { path: args.path, content: args.content, source: args.source };
  if (name === "ctx_stats") return args;
  throw new Error("This operation is not available through Jarvis.");
}

async function send(stream, packet) {
  if (!stream.write(JSON.stringify(packet) + "\n")) await once(stream, "drain");
}

// Legacy databases remain read-only and belong to this conversation's private storage.
function searchLegacy(args) {
  const words = (args.queries ?? []).slice(0, 12).join(" ").slice(0, 1200).match(/[\p{L}\p{N}_]+/gu) ?? [];
  const terms = [...new Set(words)].slice(0, 24).map(word => JSON.stringify(word)).join(" OR ");
  if (!terms || !existsSync(legacyContent)) return null;
  const lines = [];
  let databases;
  try {
    databases = readdirSync(legacyContent, { withFileTypes: true })
      .filter(file => file.isFile() && /^[a-f0-9]+\.db$/.test(file.name)).slice(0, 16);
  } catch {
    return null;
  }
  for (const file of databases) {
    let db;
    try {
      db = new DatabaseSync(join(legacyContent, file.name), { readOnly: true });
      const rows = db.prepare(`
        SELECT substr(sources.label, 1, 160) AS label, substr(chunks.content, 1, 900) AS text
        FROM chunks JOIN sources ON sources.id = chunks.source_id
        WHERE chunks MATCH ? AND instr(lower(sources.label), lower(?)) > 0
        ORDER BY bm25(chunks) LIMIT ?
      `).all(terms, typeof args.source === "string" ? args.source : "", 4 - lines.length);
      lines.push(...rows.map(row => `[${row.label}]\n${row.text}`));
    } catch {
      // A malformed historical index does not prevent a v2 search.
    } finally {
      db?.close();
    }
    if (lines.length === 4) break;
  }
  return lines.length ? `Archived Context-mode 1 index\n${lines.join("\n\n")}` : null;
}

const pendingSearches = new Map();
const requests = createInterface({ input: process.stdin, crlfDelay: Infinity });
const replies = createInterface({ input: child.stdout, crlfDelay: Infinity });
const closed = once(child, "close");
process.once("SIGTERM", () => child.kill());
process.once("SIGINT", () => child.kill("SIGINT"));

try {
  const forward = Promise.all([
    (async () => {
      for await (const line of requests) {
        const packet = JSON.parse(line);
        if (packet.method === "notifications/cancelled") pendingSearches.delete(packet.params?.requestId);
        if (packet.method === "tools/call") {
          const { name, arguments: args = {} } = packet.params;
          try {
            packet.params.arguments = call(name, args);
            packet.params.name = aliases[name] ?? name;
            if (name === "ctx_search" && existsSync(legacyContent) && pendingSearches.size < 128) {
              pendingSearches.set(packet.id, args);
            }
          } catch (error) {
            await send(process.stdout, { jsonrpc: "2.0", id: packet.id, result: {
              isError: true, content: [{ type: "text", text: error.message }],
            } });
            continue;
          }
        }
        await send(child.stdin, packet);
      }
      child.stdin.end();
    })(),
    (async () => {
      for await (const line of replies) {
        const packet = JSON.parse(line);
        if (Array.isArray(packet.result?.tools)) packet.result.tools = projectTools(packet.result.tools);
        const search = pendingSearches.get(packet.id);
        pendingSearches.delete(packet.id);
        if (search && packet.result?.content?.[0]?.text?.startsWith("No hits in scope ")) {
          const historical = searchLegacy(search);
          if (historical) packet.result = { content: [{ type: "text", text: historical }], isError: false };
        }
        await send(process.stdout, packet);
      }
    })(),
  ]);
  await Promise.race([forward, closed]);
} finally {
  requests.close();
  process.stdin.pause();
  replies.close();
  child.kill();
}
