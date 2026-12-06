import { check, index, integer, primaryKey, sqliteTable, text, uniqueIndex } from "drizzle-orm/sqlite-core";
import { sql } from "drizzle-orm";

export const appConfig = sqliteTable(
  "app_config",
  {
    id: integer("id").primaryKey(),
    onboardingCompleted: integer("onboarding_completed", {
      mode: "boolean",
    })
      .notNull()
      .default(false),
    initialBotModel: text("initial_bot_model"),
  },
  (table) => [check("app_config_singleton_check", sql`${table.id} = 1`)],
);

export const providerAccounts = sqliteTable(
  "provider_accounts",
  {
    alias: text("alias").primaryKey(),
    displayName: text("display_name"),
    providerKind: text("provider_kind").notNull(),
    accountId: text("account_id").notNull().unique(),
    enabled: integer("enabled", { mode: "boolean" }).notNull().default(true),
    showUsage: integer("show_usage", { mode: "boolean" }).notNull().default(true),
    showFiveHourUsage: integer("show_five_hour_usage", { mode: "boolean" }).notNull().default(true),
    showWeeklyUsage: integer("show_weekly_usage", { mode: "boolean" }).notNull().default(true),
    showThirdPartyUsage: integer("show_third_party_usage", { mode: "boolean" }).notNull().default(false),
    usageAlertWindow: text("usage_alert_window"),
    usageAlertThreshold: integer("usage_alert_threshold"),
    createdAt: integer("created_at").notNull().default(sql`(unixepoch())`),
  },
  (table) => [
    check("provider_accounts_display_name_check", sql`${table.displayName} IS NULL OR length(trim(${table.displayName})) BETWEEN 1 AND 18`),
    check(
      "provider_accounts_provider_kind_check",
      sql`${table.providerKind} IN ('openai-codex', 'custom', 'opencode-go', 'charm-hyper', 'openrouter', 'xai-oauth')`,
    ),
    check(
      "provider_accounts_usage_alert_window_check",
      sql`${table.usageAlertWindow} IS NULL OR ${table.usageAlertWindow} IN ('five_hour', 'weekly')`,
    ),
    check(
      "provider_accounts_usage_alert_threshold_check",
      sql`${table.usageAlertThreshold} IS NULL OR ${table.usageAlertThreshold} BETWEEN 1 AND 100`,
    ),
  ],
);

export const customProviderConfigs = sqliteTable("custom_provider_configs", {
  alias: text("alias").primaryKey().references(() => providerAccounts.alias, { onDelete: "cascade" }),
  config: text("config").notNull(),
});

export const opencodeGoCatalogs = sqliteTable("opencode_go_catalogs", {
  alias: text("alias").primaryKey().references(() => providerAccounts.alias, { onDelete: "cascade" }),
  catalog: text("catalog").notNull(),
});

// Legacy storage retained for migration compatibility; transport now follows the protocol.
export const providerTransportPreferences = sqliteTable("provider_transport_preferences", {
  accountAlias: text("account_alias").primaryKey().references(() => providerAccounts.alias, { onDelete: "cascade" }),
  incrementalResponses: integer("incremental_responses", { mode: "boolean" }).notNull().default(false),
}, (table) => [check("provider_transport_incremental_check", sql`${table.incrementalResponses} IN (0, 1)`)]);

export const providerUsageAlertDeliveries = sqliteTable("provider_usage_alert_deliveries", {
  alias: text("alias").notNull().references(() => providerAccounts.alias, { onDelete: "cascade" }),
  windowId: text("window_id").notNull(),
  resetsAt: integer("resets_at").notNull(),
  threshold: integer("threshold").notNull(),
}, (table) => [primaryKey({ columns: [table.alias, table.windowId] })]);

export const mcpServers = sqliteTable("mcp_servers", {
  id: text("id").primaryKey(),
  name: text("name").notNull().unique(),
  kind: text("kind").notNull(),
  enabled: integer("enabled", { mode: "boolean" }).notNull().default(true),
  configured: integer("configured", { mode: "boolean" }).notNull().default(false),
  revision: integer("revision").notNull().default(0),
  lastCheck: text("last_check"),
  createdAt: integer("created_at").notNull().default(sql`(unixepoch())`),
}, (table) => [check("mcp_servers_kind", sql`${table.kind} IN ('local', 'remote')`)]);

export const webSearchConfig = sqliteTable("web_search_config", {
  id: integer("id").primaryKey(),
  executor: text("executor", { enum: ["jarvis", "muse"] }).notNull().default("jarvis"),
  inheritChat: integer("inherit_chat", { mode: "boolean" }).notNull().default(true),
  model: text("model").default("gpt-5.6-luna"),
  accountAlias: text("account_alias"),
}, (table) => [check("web_search_config_singleton", sql`${table.id} = 1`)]);

export const visionConfig = sqliteTable("vision_config", {
  id: integer("id").primaryKey(),
  inheritChat: integer("inherit_chat", { mode: "boolean" }).notNull().default(true),
  accountAlias: text("account_alias"),
  model: text("model"),
}, (table) => [check("vision_config_singleton", sql`${table.id} = 1`)]);

export const imageGenerationConfig = sqliteTable("image_generation_config", {
  id: integer("id").primaryKey(),
  accountAlias: text("account_alias"),
  model: text("model"),
}, (table) => [check("image_generation_config_singleton", sql`${table.id} = 1`)]);

export const retiredAntigravityCredentials = sqliteTable("retired_antigravity_credentials", {
  alias: text("alias").primaryKey().notNull(),
});

export const providerModelBindings = sqliteTable("provider_model_bindings", {
  itemKey: text("item_key").notNull(),
  source: text("source").notNull(),
  target: text("target").notNull(),
}, (table) => [primaryKey({ columns: [table.itemKey, table.source] }), check("provider_binding_source_json", sql`json_valid(${table.source})`), check("provider_binding_target_json", sql`json_valid(${table.target})`)]);

export const providerBindingsRevision = sqliteTable("provider_bindings_revision", {
  id: integer("id").primaryKey(),
  revision: integer("revision").notNull().default(0),
}, (table) => [check("provider_bindings_singleton", sql`${table.id} = 1`), check("provider_bindings_revision_positive", sql`${table.revision} >= 0`)]);

export const workspaces = sqliteTable("workspaces", {
  id: text("id").primaryKey(),
  name: text("name").notNull().unique(),
  createdAt: integer("created_at").notNull().default(sql`(unixepoch())`),
});

export const projects = sqliteTable("projects", {
  id: text("id").primaryKey(),
  workspaceId: text("workspace_id").notNull().references(() => workspaces.id),
  name: text("name").notNull(),
  path: text("path").notNull().unique(),
  icon: text("icon", { enum: ["bot", "workflow", "route", "brain", "search", "code", "palette", "shield", "terminal", "wrench", "book", "sparkles", "target", "pen", "lightbulb", "rocket", "folder", "folder-code", "package", "database", "globe", "app-window"] }).notNull().default("folder"),
  color: text("color", { enum: ["blue", "green", "cyan", "yellow", "red", "purple", "neutral"] }).notNull().default("cyan"),
  createdAt: integer("created_at").notNull().default(sql`(unixepoch())`),
}, (table) => [
  index("projects_workspace_idx").on(table.workspaceId),
  check("projects_icon_check", sql`${table.icon} IN ('bot','workflow','route','brain','search','code','palette','shield','terminal','wrench','book','sparkles','target','pen','lightbulb','rocket','folder','folder-code','package','database','globe','app-window')`),
  check("projects_color_check", sql`${table.color} IN ('blue','green','cyan','yellow','red','purple','neutral')`),
]);

export const projectPublicationSettings = sqliteTable("project_publication_settings", {
  projectId: text("project_id").primaryKey().references(() => projects.id, { onDelete: "cascade" }),
  publishPrompt: text("publish_prompt").notNull(),
  prMode: text("pr_mode", { enum: ["disabled", "ask_pr", "ask_pr_merge"] }).notNull().default("disabled"),
  prPrompt: text("pr_prompt").notNull(),
  updatedAt: integer("updated_at").notNull().default(sql`(unixepoch())`),
}, (table) => [check("project_publication_pr_mode", sql`${table.prMode} IN ('disabled', 'ask_pr', 'ask_pr_merge')`)]);

export const projectLearning = sqliteTable("project_learning", {
  projectId: text("project_id").primaryKey().references(() => projects.id, { onDelete: "cascade" }),
  data: text("data").notNull(),
}, (table) => [check("project_learning_json", sql`json_valid(${table.data})`)]);

export const projectRepositories = sqliteTable("project_repositories", {
  id: text("id").primaryKey(),
  projectId: text("project_id").notNull().references(() => projects.id, { onDelete: "cascade" }),
  path: text("path").notNull(),
  name: text("name").notNull(),
  description: text("description").notNull().default(""),
  referenceBranch: text("reference_branch"),
  createdAt: integer("created_at").notNull().default(sql`(unixepoch())`),
  updatedAt: integer("updated_at").notNull().default(sql`(unixepoch())`),
}, (table) => [
  uniqueIndex("project_repositories_project_path_unique").on(table.projectId, table.path),
  index("project_repositories_project_idx").on(table.projectId),
]);

export const conversations = sqliteTable("conversations", {
  id: text("id").primaryKey(),
  projectId: text("project_id").notNull().references(() => projects.id),
  title: text("title").notNull(),
  journalProjectId: text("journal_project_id"),
  displayTitle: text("display_title"),
  titleSource: text("title_source").notNull().default("manual"),
  lastActivityAt: integer("last_activity_at"),
  createdAt: integer("created_at").notNull().default(sql`(unixepoch())`),
}, (table) => [
  index("conversations_project_idx").on(table.projectId),
  check("conversations_title_source", sql`${table.titleSource} IN ('default', 'manual', 'generated')`),
]);

export const globalPreferences = sqliteTable("global_preferences", {
  id: integer("id").primaryKey(),
  directory: text("directory").notNull(),
}, (table) => [check("global_preferences_singleton", sql`${table.id} = 1`)]);

export const conversationUnread = sqliteTable("conversation_unread", {
  conversationId: text("conversation_id").primaryKey().references(() => conversations.id, { onDelete: "cascade" }),
  eventKey: text("event_key").notNull(),
  unread: integer("unread", { mode: "boolean" }).notNull().default(true),
}, (table) => [check("conversation_unread_flag", sql`${table.unread} IN (0, 1)`)]);

export const navigationSelection = sqliteTable("navigation_selection", {
  id: integer("id").primaryKey(),
  workspaceId: text("workspace_id").references(() => workspaces.id),
  projectId: text("project_id").references(() => projects.id),
  conversationId: text("conversation_id").references(() => conversations.id),
}, (table) => [
  check("navigation_selection_singleton", sql`${table.id} = 1`),
  check("navigation_selection_hierarchy", sql`${table.projectId} IS NULL OR ${table.workspaceId} IS NOT NULL`),
]);

export const httpSettings = sqliteTable("http_settings", {
  projectId: text("project_id").primaryKey().references(() => projects.id, { onDelete: "cascade" }),
  payload: text("payload").notNull(),
});
export const httpRequests = sqliteTable("http_requests", {
  id: text("id").primaryKey(),
  projectId: text("project_id").notNull().references(() => projects.id, { onDelete: "cascade" }),
  payload: text("payload").notNull(),
}, table => [index("http_requests_project").on(table.projectId)]);
export const httpDrafts = sqliteTable("http_drafts", {
  id: text("id").primaryKey(),
  conversationId: text("conversation_id").notNull().references(() => conversations.id, { onDelete: "cascade" }),
  payload: text("payload").notNull(),
}, table => [index("http_drafts_conversation").on(table.conversationId)]);
export const httpRuns = sqliteTable("http_runs", {
  id: text("id").primaryKey(),
  conversationId: text("conversation_id").notNull().references(() => conversations.id, { onDelete: "cascade" }),
  createdAt: integer("created_at").notNull(),
  payload: text("payload").notNull(),
}, table => [index("http_runs_conversation").on(table.conversationId, table.createdAt)]);
