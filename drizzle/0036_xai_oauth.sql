-- Rebuild the provider kind check without losing cascading settings or tool bindings.
CREATE TEMP TABLE xai_saved_custom AS SELECT * FROM custom_provider_configs;
CREATE TEMP TABLE xai_saved_alerts AS SELECT * FROM provider_usage_alert_deliveries;
CREATE TEMP TABLE xai_saved_models AS SELECT * FROM provider_model_exclusions;
CREATE TEMP TABLE xai_saved_transport AS SELECT * FROM provider_transport_preferences;
CREATE TEMP TABLE xai_saved_go_catalogs AS SELECT * FROM opencode_go_catalogs;
CREATE TEMP TABLE xai_saved_tool_accounts AS
  SELECT 'search' AS tool, id, account_alias FROM web_search_config
  UNION ALL SELECT 'vision', id, account_alias FROM vision_config
  UNION ALL SELECT 'image', id, account_alias FROM image_generation_config;

CREATE TABLE provider_accounts_next (
  alias TEXT PRIMARY KEY NOT NULL,
  provider_kind TEXT NOT NULL CHECK (provider_kind IN ('openai-codex', 'custom', 'opencode-go', 'charm-hyper', 'openrouter', 'xai-oauth')),
  account_id TEXT NOT NULL,
  created_at INTEGER NOT NULL DEFAULT (unixepoch()),
  enabled INTEGER NOT NULL DEFAULT 1,
  show_usage INTEGER NOT NULL DEFAULT 1,
  show_third_party_usage INTEGER NOT NULL DEFAULT 0,
  usage_alert_window TEXT CHECK (usage_alert_window IS NULL OR usage_alert_window IN ('five_hour', 'weekly')),
  usage_alert_threshold INTEGER CHECK (usage_alert_threshold IS NULL OR usage_alert_threshold BETWEEN 1 AND 100),
  show_five_hour_usage INTEGER NOT NULL DEFAULT 1 CHECK (show_five_hour_usage IN (0, 1)),
  show_weekly_usage INTEGER NOT NULL DEFAULT 1 CHECK (show_weekly_usage IN (0, 1)),
  display_name TEXT CHECK (display_name IS NULL OR length(trim(display_name)) BETWEEN 1 AND 18)
);
INSERT INTO provider_accounts_next
  (alias, provider_kind, account_id, created_at, enabled, show_usage, show_third_party_usage,
   usage_alert_window, usage_alert_threshold, show_five_hour_usage, show_weekly_usage, display_name)
SELECT alias, provider_kind, account_id, created_at, enabled, show_usage, show_third_party_usage,
       usage_alert_window, usage_alert_threshold, show_five_hour_usage, show_weekly_usage, display_name
FROM provider_accounts;
DROP TABLE provider_accounts;
ALTER TABLE provider_accounts_next RENAME TO provider_accounts;
CREATE UNIQUE INDEX provider_accounts_account_id_unique ON provider_accounts(account_id);

INSERT INTO custom_provider_configs SELECT * FROM xai_saved_custom;
INSERT INTO provider_usage_alert_deliveries SELECT * FROM xai_saved_alerts;
INSERT INTO provider_model_exclusions SELECT * FROM xai_saved_models;
INSERT INTO provider_transport_preferences SELECT * FROM xai_saved_transport;
INSERT INTO opencode_go_catalogs SELECT * FROM xai_saved_go_catalogs;
UPDATE web_search_config SET account_alias = (SELECT saved.account_alias FROM xai_saved_tool_accounts saved WHERE saved.tool = 'search' AND saved.id = web_search_config.id);
UPDATE vision_config SET account_alias = (SELECT saved.account_alias FROM xai_saved_tool_accounts saved WHERE saved.tool = 'vision' AND saved.id = vision_config.id);
UPDATE image_generation_config SET account_alias = (SELECT saved.account_alias FROM xai_saved_tool_accounts saved WHERE saved.tool = 'image' AND saved.id = image_generation_config.id);

DROP TABLE xai_saved_custom;
DROP TABLE xai_saved_alerts;
DROP TABLE xai_saved_models;
DROP TABLE xai_saved_transport;
DROP TABLE xai_saved_go_catalogs;
DROP TABLE xai_saved_tool_accounts;
