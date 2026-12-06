-- Keep a durable list of known Keychain aliases until their secrets are removed.
CREATE TABLE retired_antigravity_credentials (alias TEXT PRIMARY KEY NOT NULL);
CREATE TEMP TABLE retired_provider_aliases AS
    SELECT alias FROM provider_accounts WHERE provider_kind = 'antigravity';
INSERT INTO retired_antigravity_credentials
    SELECT alias FROM retired_provider_aliases WHERE alias LIKE 'antigravity-%';

UPDATE web_search_config SET account_alias = NULL, model = NULL
WHERE account_alias LIKE 'antigravity-%' OR account_alias IN (SELECT alias FROM retired_provider_aliases);
UPDATE vision_config SET account_alias = NULL, model = NULL
WHERE account_alias LIKE 'antigravity-%' OR account_alias IN (SELECT alias FROM retired_provider_aliases);
UPDATE image_generation_config
SET account_alias = (SELECT alias FROM provider_accounts
                     WHERE provider_kind = 'openai-codex' AND enabled = 1 ORDER BY created_at, alias LIMIT 1)
WHERE account_alias IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM provider_accounts WHERE alias = image_generation_config.account_alias AND provider_kind = 'openai-codex'
);
UPDATE image_generation_config SET model = CASE WHEN account_alias IS NULL THEN NULL ELSE 'gpt-image-2' END;
DELETE FROM provider_model_bindings
WHERE json_valid(target) AND (json_extract(target, '$.account') LIKE 'antigravity-%'
    OR json_extract(target, '$.account') IN (SELECT alias FROM retired_provider_aliases));

DELETE FROM provider_accounts WHERE provider_kind = 'antigravity';
DROP TABLE retired_provider_aliases;

-- Preserve related settings for remaining accounts while removing the retired provider.
CREATE TEMP TABLE remaining_provider_custom AS SELECT * FROM custom_provider_configs;
CREATE TEMP TABLE remaining_provider_alerts AS SELECT * FROM provider_usage_alert_deliveries;
CREATE TEMP TABLE remaining_provider_models AS SELECT * FROM provider_model_exclusions;
CREATE TEMP TABLE remaining_provider_transport AS SELECT * FROM provider_transport_preferences;
CREATE TEMP TABLE remaining_provider_go_catalogs AS SELECT * FROM opencode_go_catalogs;
CREATE TABLE provider_accounts_next (
  alias TEXT PRIMARY KEY NOT NULL,
  provider_kind TEXT NOT NULL CHECK (provider_kind IN ('openai-codex', 'custom', 'opencode-go', 'charm-hyper', 'openrouter')),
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
INSERT INTO custom_provider_configs SELECT * FROM remaining_provider_custom;
INSERT INTO provider_usage_alert_deliveries SELECT * FROM remaining_provider_alerts;
INSERT INTO provider_model_exclusions SELECT * FROM remaining_provider_models;
INSERT INTO provider_transport_preferences SELECT * FROM remaining_provider_transport;
INSERT INTO opencode_go_catalogs SELECT * FROM remaining_provider_go_catalogs;
DROP TABLE remaining_provider_custom;
DROP TABLE remaining_provider_alerts;
DROP TABLE remaining_provider_models;
DROP TABLE remaining_provider_transport;
DROP TABLE remaining_provider_go_catalogs;

-- Projects and journals keep their identifiers. The reserved internal Jarvito project stays separate.
CREATE TEMP TABLE single_workspace AS
    SELECT id FROM workspaces WHERE id <> '00000000000000000000000000000001'
    ORDER BY COALESCE(id = (SELECT workspace_id FROM navigation_selection WHERE id = 1), 0) DESC,
             created_at, rowid LIMIT 1;
UPDATE projects SET workspace_id = (SELECT id FROM single_workspace)
WHERE workspace_id <> '00000000000000000000000000000001'
  AND workspace_id <> (SELECT id FROM single_workspace);
UPDATE navigation_selection SET workspace_id = (SELECT id FROM single_workspace)
WHERE workspace_id <> '00000000000000000000000000000001'
  AND workspace_id <> (SELECT id FROM single_workspace);
DELETE FROM workspaces WHERE id <> '00000000000000000000000000000001'
  AND id <> (SELECT id FROM single_workspace);
DROP TABLE single_workspace;

ALTER TABLE app_config ADD COLUMN initial_bot_model TEXT;
