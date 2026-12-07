use std::{
    fmt, fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crate::agent::workflow::settings::{self, ModelChoice};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

const DATABASE_BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const QUICK_CHECK_ERROR_LIMIT: usize = 20;

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        sql: include_str!("../../drizzle/0000_heavy_tomas.sql"),
    },
    Migration {
        version: 2,
        sql: include_str!("../../drizzle/0001_nervous_nighthawk.sql"),
    },
    Migration {
        version: 3,
        sql: include_str!("../../drizzle/0002_silky_meltdown.sql"),
    },
    Migration {
        version: 4,
        sql: include_str!("../../drizzle/0003_amazing_sasquatch.sql"),
    },
    Migration {
        version: 5,
        sql: include_str!("../../drizzle/0004_web_search.sql"),
    },
    Migration {
        version: 6,
        sql: include_str!("../../drizzle/0005_nostalgic_shockwave.sql"),
    },
    Migration {
        version: 7,
        sql: include_str!("../../drizzle/0006_mcp_discovery.sql"),
    },
    Migration {
        version: 8,
        sql: include_str!("../../drizzle/0007_antigravity_provider.sql"),
    },
    Migration {
        version: 9,
        sql: include_str!("../../drizzle/0008_slim_sabra.sql"),
    },
    Migration {
        version: 10,
        sql: include_str!("../../drizzle/0009_provider_usage.sql"),
    },
    Migration {
        version: 11,
        sql: include_str!("../../drizzle/0010_tool_models.sql"),
    },
    Migration {
        version: 12,
        sql: include_str!("../../drizzle/0011_tricky_spiral.sql"),
    },
    Migration {
        version: 13,
        sql: include_str!("../../drizzle/0012_sudden_nehzno.sql"),
    },
    Migration {
        version: 14,
        sql: include_str!("../../drizzle/0013_context7_core.sql"),
    },
    Migration {
        version: 15,
        sql: include_str!("../../drizzle/0014_image_generation.sql"),
    },
    Migration {
        version: 16,
        sql: include_str!("../../drizzle/0015_unread_conversations.sql"),
    },
    Migration {
        version: 17,
        sql: include_str!("../../drizzle/0016_provider_model_bindings.sql"),
    },
    Migration {
        version: 18,
        sql: include_str!("../../drizzle/0017_provider_usage_alerts.sql"),
    },
    Migration {
        version: 19,
        sql: include_str!("../../drizzle/0018_project_publication.sql"),
    },
    Migration {
        version: 20,
        sql: include_str!("../../drizzle/0019_project_repositories.sql"),
    },
    Migration {
        version: 21,
        sql: include_str!("../../drizzle/0020_project_appearance.sql"),
    },
    Migration {
        version: 22,
        sql: include_str!("../../drizzle/0021_provider_model_visibility.sql"),
    },
    Migration {
        version: 23,
        sql: include_str!("../../drizzle/0022_provider_transport.sql"),
    },
    Migration {
        version: 24,
        sql: include_str!("../../drizzle/0023_repository_reference_branch.sql"),
    },
    Migration {
        version: 25,
        sql: include_str!("../../drizzle/0024_project_learning.sql"),
    },
    Migration {
        version: 26,
        sql: include_str!("../../drizzle/0025_http_client.sql"),
    },
    Migration {
        version: 27,
        sql: include_str!("../../drizzle/0026_chat_agent_models.sql"),
    },
    Migration {
        version: 28,
        sql: include_str!("../../drizzle/0027_opencode_go.sql"),
    },
    Migration {
        version: 29,
        sql: include_str!("../../drizzle/0028_provider_usage_windows.sql"),
    },
    Migration {
        version: 30,
        sql: include_str!("../../drizzle/0029_global_conversations.sql"),
    },
    Migration {
        version: 31,
        sql: include_str!("../../drizzle/0030_provider_display_names.sql"),
    },
    Migration {
        version: 32,
        sql: include_str!("../../drizzle/0031_muse_web_search.sql"),
    },
    Migration {
        version: 33,
        sql: include_str!("../../drizzle/0032_charm_hyper.sql"),
    },
];

#[test]
fn known_v35_is_opened_without_downgrading_or_losing_rows() {
    let mut db = Connection::open_in_memory().unwrap();
    for migration in MIGRATIONS {
        let sql = if migration.version == 33 {
            migration
                .sql
                .replace("'charm-hyper'))", "'charm-hyper', 'openrouter'))")
        } else {
            migration.sql.to_owned()
        };
        db.execute_batch(&sql).unwrap();
    }
    db.execute_batch("ALTER TABLE image_generation_config ADD COLUMN model TEXT; INSERT INTO provider_accounts(alias,provider_kind,account_id) VALUES('kept','openrouter','id'); PRAGMA user_version=35;").unwrap();
    initialize_database(&mut db).unwrap();
    assert_eq!(
        db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap(),
        CURRENT_SCHEMA_VERSION
    );
    assert_eq!(
        db.query_row(
            "SELECT provider_kind FROM provider_accounts WHERE alias='kept'",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        "openrouter"
    );

    db.execute_batch("ALTER TABLE image_generation_config DROP COLUMN model;")
        .unwrap();
    assert!(initialize_database(&mut db).is_err());
    db.execute_batch("ALTER TABLE image_generation_config ADD COLUMN model TEXT;").unwrap();
    db.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION + 1).unwrap();
    assert!(initialize_database(&mut db).is_err());
}

#[test]
fn xai_migration_preserves_existing_provider_preferences_and_tool_bindings() {
    let mut db = Connection::open_in_memory().unwrap();
    db.pragma_update(None, "foreign_keys", true).unwrap();
    for migration in MIGRATIONS {
        db.execute_batch(migration.sql).unwrap();
    }
    db.execute_batch("ALTER TABLE image_generation_config ADD COLUMN model TEXT").unwrap();
    db.execute_batch(include_str!("../../drizzle/0035_retire_antigravity.sql")).unwrap();
    db.pragma_update(None, "user_version", SINGLE_WORKSPACE_SCHEMA_VERSION).unwrap();
    db.execute_batch(r#"
        INSERT INTO provider_accounts(alias,provider_kind,account_id,display_name) VALUES ('openai-codex-kept','openai-codex','kept','Existing');
        INSERT INTO provider_model_exclusions VALUES ('openai-codex-kept','hidden');
        INSERT INTO provider_transport_preferences VALUES ('openai-codex-kept',1);
        INSERT INTO provider_usage_alert_deliveries VALUES ('openai-codex-kept','weekly',100,20);
        INSERT INTO web_search_config(id,account_alias,model,inherit_chat) VALUES (1,'openai-codex-kept','search',0);
        INSERT INTO vision_config(id,account_alias,model,inherit_chat) VALUES (1,'openai-codex-kept','vision',0);
        INSERT INTO image_generation_config(id,account_alias,model) VALUES (1,'openai-codex-kept','gpt-image-2');
    "#).unwrap();
    let existing = list_provider_accounts(&db).unwrap();
    initialize_database(&mut db).unwrap();
    assert_eq!(list_provider_accounts(&db).unwrap(), existing);
    for (table, value) in [("web_search_config", "search"), ("vision_config", "vision"), ("image_generation_config", "gpt-image-2")] {
        let binding = db.query_row(&format!("SELECT account_alias, model FROM {table}"), [], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }).unwrap();
        assert_eq!(binding, ("openai-codex-kept".into(), value.into()));
    }
    for table in ["provider_model_exclusions", "provider_transport_preferences", "provider_usage_alert_deliveries"] {
        assert_eq!(db.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row.get::<_, i64>(0)).unwrap(), 1);
    }
    let xai = insert_provider_account(&db, "xai-oauth-personal", "xai-oauth:subject", Some("Grok")).unwrap();
    assert_eq!(xai.provider_kind, "xai-oauth");
    initialize_database(&mut db).unwrap();
    assert!(list_provider_accounts(&db).unwrap().iter().any(|record| record.alias == xai.alias));
    assert!(!db.prepare("PRAGMA foreign_key_check").unwrap().exists([]).unwrap());
}

#[test]
fn v35_without_expected_provider_constraint_is_rejected() {
    let mut db = Connection::open_in_memory().unwrap();
    for migration in MIGRATIONS {
        db.execute_batch(migration.sql).unwrap();
    }
    db.execute_batch(
        "ALTER TABLE image_generation_config ADD COLUMN model TEXT; PRAGMA user_version=35;",
    )
    .unwrap();
    assert!(initialize_database(&mut db).is_err());
}

#[test]
fn provider_retirement_combines_libraries_and_preserves_bot_chats_and_active_accounts() {
    let mut db = Connection::open_in_memory().unwrap();
    db.pragma_update(None, "foreign_keys", true).unwrap();
    for migration in MIGRATIONS {
        db.execute_batch(migration.sql).unwrap();
    }
    db.execute_batch(include_str!("bots/schema.sql")).unwrap();
    db.execute_batch(r#"
        PRAGMA user_version=33;
        INSERT INTO workspaces(id,name,created_at) VALUES
            ('first','Primeiro',1),('selected','Segundo',2),('00000000000000000000000000000001','Interno',0);
        INSERT INTO projects(id,workspace_id,name,path) VALUES
            ('original','first','Original','/tmp/original'),('kept','selected','Mantido','/tmp/kept'),
            ('00000000000000000000000000000002','00000000000000000000000000000001','Jarvito','/tmp/jarvito');
        INSERT INTO conversations(id,project_id,title) VALUES ('existing_chat','original','Histórico');
        INSERT INTO navigation_selection(id,workspace_id,project_id) VALUES (1,'selected','kept');
        INSERT INTO provider_accounts(alias,provider_kind,account_id) VALUES
            ('antigravity-retired','antigravity','retired'),('openai-codex-kept','openai-codex','kept');
        INSERT INTO image_generation_config(id,account_alias) VALUES (1,'antigravity-retired');
        INSERT INTO provider_model_exclusions VALUES ('openai-codex-kept','old-chat-model');
        INSERT INTO web_search_config(id,account_alias,model,inherit_chat) VALUES (1,'antigravity-retired','gemini',0);
        INSERT INTO bots(id,name,description,instructions,model,shape,color,eyes)
            VALUES ('jarvito','Jarvito','','Assist', '{"account":"antigravity-retired","model":"gemini","reasoning":null,
                     "fallback":{"account":"openai-codex-kept","model":"current","reasoning":null}}','round','blue','round');
        BEGIN;
        INSERT INTO bot_groups(project_id,admin_bot_id,conversation_id) VALUES ('original','jarvito','existing_chat');
        INSERT INTO bot_group_members VALUES ('original','jarvito',0);
        COMMIT;
        INSERT INTO bot_migration VALUES (1,'completed');
    "#).unwrap();

    initialize_database(&mut db).unwrap();
    initialize_database(&mut db).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT workspace_id FROM projects WHERE id='original'",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        "selected"
    );
    assert_eq!(
        db.query_row(
            "SELECT conversation_id FROM bot_groups WHERE project_id='original'",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        "existing_chat"
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM workspaces", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap(),
        0
    );
    assert_eq!(
        list_provider_accounts(&db)
            .unwrap()
            .into_iter()
            .map(|account| account.alias)
            .collect::<Vec<_>>(),
        ["openai-codex-kept"]
    );
    assert_eq!(
        db.query_row(
            "SELECT model FROM image_generation_config WHERE account_alias='openai-codex-kept'",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        "gpt-image-2"
    );
    assert_eq!(
        db.query_row("SELECT account_alias FROM web_search_config", [], |row| row
            .get::<_, Option<String>>(0))
            .unwrap(),
        None
    );
    assert_eq!(
        db.query_row(
            "SELECT alias FROM retired_antigravity_credentials",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        "antigravity-retired"
    );
    assert_eq!(
        db.query_row(
            "SELECT json_extract(model,'$.model') FROM bots WHERE id='jarvito'",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        "current"
    );
    assert_eq!(
        db.query_row(
            "SELECT model_id FROM provider_model_exclusions",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        "old-chat-model"
    );
}

#[test]
fn display_name_migration_preserves_long_aliases_credentials_and_model_bindings() {
    let mut db = Connection::open_in_memory().unwrap();
    for migration in MIGRATIONS.iter().take(30) {
        db.execute_batch(migration.sql).unwrap();
    }
    let alias = "openai-codex-legacy-account-with-a-long-alias";
    db.execute("INSERT INTO provider_accounts(alias,provider_kind,account_id) VALUES (?1,'openai-codex','credential-id')", [alias]).unwrap();
    db.execute(
        "INSERT INTO provider_model_exclusions(account_alias,model_id) VALUES (?1,'hidden-model')",
        [alias],
    )
    .unwrap();
    db.pragma_update(None, "user_version", 30).unwrap();
    initialize_database(&mut db).unwrap();
    let legacy = list_provider_accounts(&db).unwrap().remove(0);
    assert_eq!(legacy.alias, alias);
    assert_eq!(legacy.account_id, "credential-id");
    assert_eq!(legacy.display_name, None);
    crate::openai_codex::display_name::update(&db, alias, " Minha conta 💻 ").unwrap();
    initialize_database(&mut db).unwrap();
    let named = list_provider_accounts(&db).unwrap().remove(0);
    assert_eq!(named.alias, legacy.alias);
    assert_eq!(named.account_id, legacy.account_id);
    assert_eq!(named.display_name.as_deref(), Some("Minha conta 💻"));
    assert_eq!(
        list_provider_model_exclusions(&db, alias).unwrap(),
        ["hidden-model"]
    );
}

#[test]
fn muse_search_migration_preserves_the_existing_native_selection() {
    let mut db = Connection::open_in_memory().unwrap();
    for migration in MIGRATIONS.iter().take(31) {
        db.execute_batch(migration.sql).unwrap();
    }
    db.execute_batch("INSERT INTO provider_accounts(alias,provider_kind,account_id) VALUES('search','openai-codex','credential'); INSERT INTO web_search_config(id,account_alias,model,inherit_chat) VALUES(1,'search','selected-model',0); PRAGMA user_version=31;").unwrap();
    initialize_database(&mut db).unwrap();
    let selection: (String, String, String, bool) = db
        .query_row(
            "SELECT executor,account_alias,model,inherit_chat FROM web_search_config WHERE id=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        selection,
        (
            "jarvis".into(),
            "search".into(),
            "selected-model".into(),
            false
        )
    );
}

#[test]
fn usage_window_migration_preserves_existing_provider_visibility() {
    let mut db = Connection::open_in_memory().unwrap();
    for migration in MIGRATIONS.iter().take(28) {
        db.execute_batch(migration.sql).unwrap();
    }
    db.execute_batch(
        "INSERT INTO provider_accounts(alias,provider_kind,account_id,enabled,show_usage,show_third_party_usage)
         VALUES ('openai-codex-old','openai-codex','old',0,0,1);
         PRAGMA user_version=28;",
    )
    .unwrap();
    initialize_database(&mut db).unwrap();
    let accounts = list_provider_accounts(&db).unwrap();
    assert_eq!(accounts.len(), 1);
    assert!(!accounts[0].enabled);
    assert!(!accounts[0].show_usage);
    assert!(accounts[0].show_third_party_usage);
    assert!(accounts[0].show_five_hour_usage);
    assert!(accounts[0].show_weekly_usage);
    initialize_database(&mut db).unwrap();
    assert_eq!(list_provider_accounts(&db).unwrap(), accounts);
    for column in ["show_five_hour_usage", "show_weekly_usage"] {
        assert!(db
            .execute(&format!("UPDATE provider_accounts SET {column}=2"), [])
            .is_err());
    }
}

#[test]
fn custom_migration_preserves_oauth_accounts_and_both_tool_selections() {
    let mut db = Connection::open_in_memory().unwrap();
    for migration in MIGRATIONS.iter().take(12) {
        db.execute_batch(migration.sql).unwrap();
    }
    db.execute_batch("INSERT INTO provider_accounts(alias,provider_kind,account_id,enabled,show_usage) VALUES ('openai-codex-old','openai-codex','old',0,0); INSERT INTO web_search_config(id,account_alias,model,inherit_chat) VALUES (1,'openai-codex-old','chosen',0); INSERT INTO vision_config(id,account_alias,model,inherit_chat) VALUES (1,'openai-codex-old','vision',0); PRAGMA user_version=12;").unwrap();
    initialize_database(&mut db).unwrap();
    for table in ["web_search_config", "vision_config"] {
        assert_eq!(
            db.query_row(&format!("SELECT account_alias FROM {table}"), [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            "openai-codex-old"
        );
    }
    assert_eq!(
        db.query_row(
            "SELECT enabled + show_usage FROM provider_accounts",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r
            .get::<_, i64>(
            0
        ))
        .unwrap(),
        0
    );
}

#[test]
fn go_migration_keeps_provider_preferences_catalogs_and_tool_selections() {
    let mut db = Connection::open_in_memory().unwrap();
    db.pragma_update(None, "foreign_keys", true).unwrap();
    for migration in MIGRATIONS.iter().take(27) {
        db.execute_batch(migration.sql).unwrap();
    }
    db.execute_batch("INSERT INTO provider_accounts(alias,provider_kind,account_id,usage_alert_window,usage_alert_threshold) VALUES ('custom-old','custom','old','weekly',20); INSERT INTO custom_provider_configs VALUES ('custom-old','{}'); INSERT INTO provider_model_exclusions VALUES ('custom-old','excluded'); INSERT INTO provider_transport_preferences VALUES ('custom-old',1); INSERT INTO provider_usage_alert_deliveries VALUES ('custom-old','weekly',100,20); INSERT INTO web_search_config(id,account_alias,model,inherit_chat) VALUES (1,'custom-old','model',0); INSERT INTO vision_config(id,account_alias,model,inherit_chat) VALUES (1,'custom-old','vision',0); INSERT INTO image_generation_config(id,account_alias) VALUES (1,'custom-old'); PRAGMA user_version=27;").unwrap();
    initialize_database(&mut db).unwrap();
    for table in [
        "custom_provider_configs",
        "provider_model_exclusions",
        "provider_transport_preferences",
        "provider_usage_alert_deliveries",
    ] {
        assert_eq!(
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1,
            "{table}"
        );
    }
    for table in ["web_search_config", "vision_config"] {
        assert_eq!(
            db.query_row(&format!("SELECT account_alias FROM {table}"), [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            "custom-old",
            "{table}"
        );
    }
    assert_eq!(
        db.query_row(
            "SELECT account_alias FROM image_generation_config WHERE id=1",
            [],
            |row| row.get::<_, Option<String>>(0)
        )
        .unwrap(),
        None
    );
    assert_eq!(
        db.query_row(
            "SELECT usage_alert_threshold FROM provider_accounts",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        20
    );
    db.execute("INSERT INTO provider_accounts(alias,provider_kind,account_id) VALUES ('opencode-go-new','opencode-go','new')",[]).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r
            .get::<_, i64>(
            0
        ))
        .unwrap(),
        0
    );
    initialize_database(&mut db).unwrap();
}

#[test]
fn charm_hyper_migration_preserves_accounts_preferences_catalogs_and_tool_selections() {
    let db = Connection::open_in_memory().unwrap();
    db.pragma_update(None, "foreign_keys", true).unwrap();
    for migration in MIGRATIONS.iter().take(32) {
        db.execute_batch(migration.sql).unwrap();
    }
    db.execute_batch(
        r#"INSERT INTO provider_accounts
             (alias,provider_kind,account_id,created_at,enabled,show_usage,show_third_party_usage,
              usage_alert_window,usage_alert_threshold,show_five_hour_usage,show_weekly_usage,display_name)
           VALUES
             ('custom-old','custom','custom-id',100,0,0,1,'weekly',20,0,1,'Custom antigo'),
             ('go-old','opencode-go','go-id',200,1,1,0,'five_hour',35,1,0,'Go antigo'),
             ('codex-old','openai-codex','codex-id',300,1,1,0,NULL,NULL,1,1,NULL),
             ('google-old','antigravity','google-id',400,1,1,1,'weekly',10,0,0,'Google antigo');
           INSERT INTO custom_provider_configs VALUES ('custom-old','{"baseUrl":"https://legacy.example/v1"}');
           INSERT INTO provider_usage_alert_deliveries VALUES ('custom-old','weekly',123456,20);
           INSERT INTO provider_model_exclusions VALUES ('custom-old','excluded'),('go-old','hidden');
           INSERT INTO provider_transport_preferences VALUES ('custom-old',1);
           INSERT INTO opencode_go_catalogs VALUES ('go-old','{"models":[{"id":"catalog-model"}]}');
           INSERT INTO provider_model_bindings VALUES
             ('chat:existing','{"account":"custom-old","model":"chosen","reasoning":null}',
              '{"account":"go-old","model":"replacement","reasoning":null}');
           UPDATE provider_bindings_revision SET revision=7 WHERE id=1;
           INSERT INTO web_search_config(id,account_alias,model,inherit_chat,executor)
             VALUES (1,'custom-old','chosen',0,'muse');
           INSERT INTO vision_config(id,account_alias,model,inherit_chat)
             VALUES (1,'custom-old','vision',0);
           INSERT INTO image_generation_config(id,account_alias) VALUES (1,'go-old');
           PRAGMA user_version=32;"#,
    )
    .unwrap();
    let accounts = list_provider_accounts(&db).unwrap();
    let tables = [
        "custom_provider_configs",
        "provider_usage_alert_deliveries",
        "provider_model_exclusions",
        "provider_transport_preferences",
        "opencode_go_catalogs",
        "provider_model_bindings",
        "provider_bindings_revision",
        "web_search_config",
        "vision_config",
        "image_generation_config",
    ];
    let related_rows = |db: &Connection| {
        tables
            .iter()
            .map(|table| {
                let mut statement = db
                    .prepare(&format!("SELECT * FROM {table} ORDER BY 1,2"))
                    .unwrap();
                let columns = statement.column_count();
                let rows = statement
                    .query_map([], |row| {
                        (0..columns)
                            .map(|column| row.get::<_, rusqlite::types::Value>(column))
                            .collect::<rusqlite::Result<Vec<_>>>()
                    })
                    .unwrap()
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap();
                (*table, rows)
            })
            .collect::<Vec<_>>()
    };
    let related = related_rows(&db);
    db.execute_batch(MIGRATIONS.last().unwrap().sql).unwrap();
    assert_eq!(list_provider_accounts(&db).unwrap(), accounts);
    assert_eq!(related_rows(&db), related);
    db.execute_batch(
        r#"INSERT INTO provider_accounts(alias,provider_kind,account_id,display_name)
             VALUES ('hyper-new','charm-hyper','hyper-id','Hyper');
           INSERT INTO custom_provider_configs VALUES ('hyper-new','{"baseUrl":"https://hyper.charm.land/v1"}');"#,
    )
    .unwrap();
    assert_eq!(
        db.query_row(
            "SELECT provider_kind FROM provider_accounts JOIN custom_provider_configs USING(alias) WHERE alias='hyper-new'",
            [],
            |row| row.get::<_, String>(0),
        )
        .unwrap(),
        "charm-hyper"
    );
    for invalid in [
        "INSERT INTO custom_provider_configs VALUES ('missing','{}')",
        "INSERT INTO provider_accounts(alias,provider_kind,account_id) VALUES ('duplicate','custom','go-id')",
        "INSERT INTO provider_accounts(alias,provider_kind,account_id) VALUES ('unknown','unknown','unknown-id')",
        "UPDATE provider_accounts SET show_five_hour_usage=2 WHERE alias='hyper-new'",
        "UPDATE provider_accounts SET show_weekly_usage=2 WHERE alias='hyper-new'",
        "UPDATE provider_accounts SET display_name='this name is too long' WHERE alias='hyper-new'",
    ] {
        assert!(db.execute(invalid, []).is_err(), "{invalid}");
    }
    db.execute(
        "DELETE FROM provider_accounts WHERE alias IN ('custom-old','go-old','hyper-new')",
        [],
    )
    .unwrap();
    for table in tables.iter().take(5) {
        assert_eq!(
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap(),
            0,
            "{table}"
        );
    }
    assert_eq!(
        db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap(),
        0
    );
}

#[derive(Debug)]
struct Migration {
    version: i64,
    sql: &'static str,
}

#[derive(Clone, Default)]
pub struct AppState {
    connection: Arc<Mutex<Option<Connection>>>,
}

#[derive(Debug, Serialize, Clone, PartialEq, Eq)]
pub struct AppConfig {
    #[serde(rename = "onboardingCompleted")]
    pub onboarding_completed: bool,
}

#[derive(Debug, Serialize)]
pub struct PersistenceError {
    pub message: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseIntegrityResult {
    pub healthy: bool,
    pub message: String,
    pub details: Vec<String>,
    pub duration_ms: u64,
    pub journal_mode: String,
    pub busy_timeout_ms: i64,
}

impl PersistenceError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for PersistenceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.message.fmt(formatter)
    }
}

impl std::error::Error for PersistenceError {}

impl From<rusqlite::Error> for PersistenceError {
    fn from(error: rusqlite::Error) -> Self {
        crate::diagnostics::record_storage_failure("sqlite", None);
        Self::new(format!("SQLite error: {error}"))
    }
}

impl From<std::io::Error> for PersistenceError {
    fn from(error: std::io::Error) -> Self {
        crate::diagnostics::record_storage_failure("database_filesystem", None);
        Self::new(format!("Database filesystem error: {error}"))
    }
}

pub(crate) fn database_path(home_dir: &Path) -> PathBuf {
    crate::data_dir::root(home_dir).join("jarvis.db")
}

fn open_database(path: &Path) -> Result<Connection, PersistenceError> {
    let parent = path
        .parent()
        .ok_or_else(|| PersistenceError::new("Database path has no parent directory"))?;
    fs::create_dir_all(parent)?;
    let mut connection = Connection::open(path)?;
    initialize_database(&mut connection)?;
    Ok(connection)
}

const SINGLE_WORKSPACE_SCHEMA_VERSION: i64 = 36;
const XAI_OAUTH_SCHEMA_VERSION: i64 = 37;
pub(crate) const CURRENT_SCHEMA_VERSION: i64 = 38;

fn image_model_column(connection: &Connection) -> rusqlite::Result<bool> {
    connection.query_row(
        r#"SELECT EXISTS(SELECT 1 FROM pragma_table_info('image_generation_config') WHERE name='model' AND upper(type)='TEXT' AND "notnull"=0 AND pk=0 AND dflt_value IS NULL)"#,
        [],
        |row| row.get(0),
    )
}

fn known_v35_schema(connection: &Connection) -> Result<bool, PersistenceError> {
    let provider_sql: Option<String> = connection
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE type='table' AND name='provider_accounts'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let expected_check = "check(provider_kindin('openai-codex','antigravity','custom','opencode-go','charm-hyper','openrouter'))";
    let provider_matches = provider_sql.is_some_and(|sql| {
        let compact: String = sql
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .flat_map(char::to_lowercase)
            .collect();
        compact.contains(expected_check)
    });
    Ok(provider_matches && image_model_column(connection)?)
}

fn known_single_workspace_schema(connection: &Connection) -> rusqlite::Result<bool> {
    let cleanup_table: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='retired_antigravity_credentials')",
        [], |row| row.get(0),
    )?;
    let initial_model_column = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('app_config') WHERE name='initial_bot_model')",
        [], |row| row.get::<_, bool>(0),
    )?;
    Ok(cleanup_table && initial_model_column && image_model_column(connection)?)
}

fn known_xai_oauth_schema(connection: &Connection) -> rusqlite::Result<bool> {
    let provider_check: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='provider_accounts' AND instr(sql, '''xai-oauth''') > 0)",
        [], |row| row.get(0),
    )?;
    Ok(provider_check && known_single_workspace_schema(connection)?)
}

pub(crate) fn remove_retired_bot_models(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "UPDATE bots SET model = CASE
            WHEN json_extract(model, '$.fallback.account') NOT LIKE 'antigravity-%'
            THEN json_extract(model, '$.fallback') ELSE NULL END
         WHERE json_valid(model) AND json_extract(model, '$.account') LIKE 'antigravity-%';
         UPDATE bots SET model = json_remove(model, '$.fallback')
         WHERE json_valid(model) AND json_extract(model, '$.fallback.account') LIKE 'antigravity-%';",
    )
}

pub(crate) fn initialize_database(connection: &mut Connection) -> Result<(), PersistenceError> {
    // Install the busy handler before migrations or any other lock-taking
    // statement. It protects startup from short-lived locks held by backup,
    // antivirus and diagnostic processes without retrying uncertain writes.
    connection.busy_timeout(DATABASE_BUSY_TIMEOUT)?;
    // Keep SQLite's rollback journal while AppState owns one mutex-serialized
    // connection. WAL adds sidecar and recovery lifecycle without unlocking
    // parallel reads in this topology; revisit this if independent readers are
    // introduced.
    connection.pragma_update(None, "foreign_keys", true)?;
    let mut current_version =
        connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let last_legacy_migration = MIGRATIONS.last().map_or(0, |migration| migration.version);
    if current_version > last_legacy_migration
        && !(current_version == 35 && known_v35_schema(connection)?)
        && !(current_version == SINGLE_WORKSPACE_SCHEMA_VERSION
            && known_single_workspace_schema(connection)?)
        && !(matches!(current_version, XAI_OAUTH_SCHEMA_VERSION | CURRENT_SCHEMA_VERSION)
            && known_xai_oauth_schema(connection)?)
    {
        return Err(PersistenceError::new(format!(
            "Database schema version {current_version} is unsupported by this Mutira version"
        )));
    }

    for migration in MIGRATIONS {
        if migration.version <= current_version {
            continue;
        }
        if migration.version != current_version + 1 {
            return Err(PersistenceError::new(format!(
                "Missing database migration for version {}",
                current_version + 1
            )));
        }

        let transaction = connection.transaction()?;
        transaction.execute_batch(migration.sql)?;
        transaction.pragma_update(None, "user_version", migration.version)?;
        ensure_app_config_row(&transaction)?;
        transaction.commit()?;
        current_version = migration.version;
    }

    let transaction = connection.transaction()?;
    ensure_app_config_row(&transaction)?;
    if current_version < SINGLE_WORKSPACE_SCHEMA_VERSION {
        if !image_model_column(&transaction)? {
            transaction
                .execute_batch("ALTER TABLE image_generation_config ADD COLUMN model TEXT")?;
        }
        transaction.execute_batch(include_str!("../../drizzle/0035_retire_antigravity.sql"))?;
        if crate::bots::migration_completed(&transaction)? {
            remove_retired_bot_models(&transaction)?;
        }
    }
    if current_version < XAI_OAUTH_SCHEMA_VERSION {
        transaction.execute_batch(include_str!("../../drizzle/0036_xai_oauth.sql"))?;
    }
    transaction.execute_batch(include_str!("artifacts/schema.sql"))?;
    transaction.execute_batch(include_str!("agent/reactions.sql"))?;
    transaction.execute_batch(include_str!("agent/message_receipts.sql"))?;
    if crate::bots::migration_completed(&transaction)? {
        crate::bots::ensure_schema(&transaction)?;
        if current_version < CURRENT_SCHEMA_VERSION {
            crate::bots::update_primary_identity(&transaction)?;
        }
    }
    if current_version < CURRENT_SCHEMA_VERSION {
        transaction.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION)?;
    }
    transaction.commit()?;

    Ok(())
}

fn check_database_integrity(
    connection: &Connection,
) -> Result<DatabaseIntegrityResult, PersistenceError> {
    let started = Instant::now();
    let journal_mode =
        connection.pragma_query_value(None, "journal_mode", |row| row.get::<_, String>(0))?;
    let busy_timeout_ms =
        connection.pragma_query_value(None, "busy_timeout", |row| row.get::<_, i64>(0))?;
    let mut statement =
        connection.prepare(&format!("PRAGMA quick_check({QUICK_CHECK_ERROR_LIMIT})"))?;
    let details = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    if details.is_empty() {
        return Err(PersistenceError::new(
            "SQLite quick_check returned no result",
        ));
    }
    let healthy = details.len() == 1 && details[0].eq_ignore_ascii_case("ok");
    if !healthy {
        crate::diagnostics::record_storage_failure("sqlite_quick_check", None);
    }
    let duration_ms = started.elapsed().as_millis().try_into().unwrap_or(u64::MAX);
    Ok(DatabaseIntegrityResult {
        healthy,
        message: if healthy {
            "A estrutura do banco de dados está íntegra.".into()
        } else {
            format!(
                "O SQLite encontrou {} inconsistência(s) no banco de dados.",
                details.len()
            )
        },
        details,
        duration_ms,
        journal_mode,
        busy_timeout_ms,
    })
}

fn ensure_app_config_row(connection: &Connection) -> Result<(), PersistenceError> {
    connection.execute(
        "INSERT INTO app_config (id) VALUES (?1) ON CONFLICT(id) DO NOTHING",
        params![1_i64],
    )?;
    Ok(())
}

fn read_app_config(connection: &Connection) -> Result<AppConfig, PersistenceError> {
    connection
        .query_row(
            "SELECT onboarding_completed FROM app_config WHERE id = ?1",
            params![1_i64],
            |row| {
                Ok(AppConfig {
                    onboarding_completed: row.get(0)?,
                })
            },
        )
        .map_err(Into::into)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProviderAccountRecord {
    pub(crate) alias: String,
    pub(crate) display_name: Option<String>,
    pub(crate) provider_kind: String,
    pub(crate) account_id: String,
    pub(crate) created_at: i64,
    pub(crate) enabled: bool,
    pub(crate) show_usage: bool,
    pub(crate) show_five_hour_usage: bool,
    pub(crate) show_weekly_usage: bool,
    pub(crate) show_third_party_usage: bool,
    pub(crate) usage_alert_window: Option<String>,
    pub(crate) usage_alert_threshold: Option<i64>,
}

fn provider_account_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProviderAccountRecord> {
    Ok(ProviderAccountRecord {
        alias: row.get(0)?,
        display_name: row.get(11)?,
        provider_kind: row.get(1)?,
        account_id: row.get(2)?,
        created_at: row.get(3)?,
        enabled: row.get(4)?,
        show_usage: row.get(5)?,
        show_third_party_usage: row.get(6)?,
        usage_alert_window: row.get(7)?,
        usage_alert_threshold: row.get(8)?,
        show_five_hour_usage: row.get(9)?,
        show_weekly_usage: row.get(10)?,
    })
}

pub(crate) fn list_provider_accounts(
    connection: &Connection,
) -> Result<Vec<ProviderAccountRecord>, PersistenceError> {
    let mut statement = connection.prepare(
        "SELECT p.alias, p.provider_kind, p.account_id, p.created_at, p.enabled, p.show_usage,
                p.show_third_party_usage, p.usage_alert_window, p.usage_alert_threshold,
                p.show_five_hour_usage, p.show_weekly_usage, p.display_name,
                CASE WHEN json_valid(c.config) THEN CAST(json_extract(c.config, '$.baseUrl') AS TEXT) END
         FROM provider_accounts AS p
         LEFT JOIN custom_provider_configs AS c ON c.alias = p.alias
         WHERE p.provider_kind IN ('openai-codex', 'custom', 'opencode-go', 'openrouter', 'xai-oauth')
         ORDER BY p.created_at, p.alias",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            provider_account_from_row(row)?,
            row.get::<_, Option<String>>(12)?,
        ))
    })?;
    let mut accounts = Vec::new();
    for row in rows {
        let (mut account, endpoint) = row?;
        let endpoint = endpoint.and_then(|value| reqwest::Url::parse(&value).ok());
        if endpoint
            .as_ref()
            .is_some_and(crate::openai_codex::custom::is_retired_endpoint)
        {
            continue;
        }
        // Installations from 2.0.7 have a named OpenRouter kind. Its saved
        // configuration is compatible with the existing Custom adapter.
        if account.provider_kind == "openrouter" {
            if endpoint.as_ref().and_then(reqwest::Url::host_str) != Some("openrouter.ai") {
                continue;
            }
            account.provider_kind = "custom".into();
        }
        accounts.push(account);
    }
    Ok(accounts)
}

#[test]
fn retired_hyper_accounts_are_excluded_even_when_saved_as_custom() {
    let mut db = Connection::open_in_memory().unwrap();
    initialize_database(&mut db).unwrap();
    db.execute_batch(
        r#"INSERT INTO provider_accounts(alias, provider_kind, account_id)
           VALUES ('charm-hyper-old', 'charm-hyper', 'native'),
                  ('renamed', 'custom', 'custom-hyper'), ('kept', 'custom', 'custom-other');
           INSERT INTO custom_provider_configs(alias, config)
           VALUES ('renamed', '{"baseUrl":"https://hyper.charm.land/v1"}'),
                  ('kept', '{"baseUrl":"https://models.example.test/v1"}');"#,
    )
    .unwrap();
    let accounts = list_provider_accounts(&db).unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].alias, "kept");
}

pub(crate) fn list_provider_model_exclusions(
    connection: &Connection,
    alias: &str,
) -> Result<Vec<String>, PersistenceError> {
    let mut statement = connection.prepare(
        "SELECT model_id FROM provider_model_exclusions WHERE account_alias = ?1 ORDER BY model_id",
    )?;
    let models = statement
        .query_map([alias], |row| row.get(0))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(Into::into);
    models
}

pub(crate) fn provider_account_exists(
    connection: &Connection,
    alias: &str,
    account_id: &str,
) -> Result<bool, PersistenceError> {
    connection
        .query_row(
            "SELECT EXISTS(
                 SELECT 1
                 FROM provider_accounts
                 WHERE alias = ?1 OR account_id = ?2
             )",
            params![alias, account_id],
            |row| row.get(0),
        )
        .map_err(Into::into)
}

pub(crate) fn insert_provider_account(
    connection: &Connection,
    alias: &str,
    account_id: &str,
    display_name: Option<&str>,
) -> Result<ProviderAccountRecord, PersistenceError> {
    let provider_kind = if alias.starts_with(crate::openai_codex::XAI_OAUTH_ALIAS_PREFIX) {
        "xai-oauth"
    } else {
        "openai-codex"
    };
    connection.execute(
        "INSERT INTO provider_accounts (alias, provider_kind, account_id, display_name)
         VALUES (?1, ?2, ?3, ?4)",
        params![alias, provider_kind, account_id, display_name],
    )?;
    connection
        .query_row(
            "SELECT alias, provider_kind, account_id, created_at, enabled, show_usage, show_third_party_usage, usage_alert_window, usage_alert_threshold, show_five_hour_usage, show_weekly_usage, display_name
             FROM provider_accounts
             WHERE alias = ?1",
            params![alias],
            provider_account_from_row,
        )
        .map_err(Into::into)
}

pub(crate) fn delete_provider_account(
    connection: &Connection,
    alias: &str,
) -> Result<(), PersistenceError> {
    connection.execute(
        "DELETE FROM provider_accounts WHERE alias = ?1",
        params![alias],
    )?;
    Ok(())
}

pub(crate) fn require_enabled_account(
    state: &AppState,
    home: &Path,
    alias: &str,
) -> Result<(), crate::openai_codex::ProviderError> {
    if state
        .list_provider_accounts(home)
        .map_err(|_| {
            crate::openai_codex::ProviderError::new(
                "database_error",
                "Não foi possível verificar a conta.",
            )
        })?
        .iter()
        .any(|record| record.alias == alias && record.enabled)
    {
        Ok(())
    } else {
        Err(crate::openai_codex::ProviderError::new(
            "account_disabled",
            "A conta foi desativada ou desconectada. Ative uma conta nas configurações.",
        ))
    }
}

fn complete_app_config(
    connection: &mut Connection,
    choice: &ModelChoice,
) -> Result<AppConfig, PersistenceError> {
    let transaction = connection.transaction()?;
    let existing = read_app_config(&transaction)?;
    if existing.onboarding_completed {
        return Ok(existing);
    }
    let workspace = crate::library::ensure_workspace(&transaction)
        .map_err(|cause| PersistenceError::new(cause.message()))?;
    transaction.execute(
        "INSERT INTO navigation_selection(id,workspace_id) VALUES (1,?1)
         ON CONFLICT(id) DO UPDATE SET workspace_id=excluded.workspace_id",
        [&workspace],
    )?;
    let model =
        serde_json::to_string(choice).map_err(|cause| PersistenceError::new(cause.to_string()))?;
    transaction.execute(
        "UPDATE app_config SET onboarding_completed=1,initial_bot_model=?1 WHERE id=1",
        [&model],
    )?;
    // A backup can already contain the primary bot.
    if crate::bots::migration_completed(&transaction)? {
        transaction.execute(
            "UPDATE bots SET model=?1 WHERE id=?2",
            params![model, crate::bots::PRIMARY_BOT_ID],
        )?;
    }
    let config = read_app_config(&transaction)?;
    transaction.commit()?;
    Ok(config)
}

impl AppState {
    pub(crate) fn with_connection<T, E>(
        &self,
        home_dir: &Path,
        operation: impl FnOnce(&mut Connection) -> Result<T, E>,
    ) -> Result<T, E>
    where
        E: From<PersistenceError>,
    {
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| PersistenceError::new("Database state lock is poisoned"))?;
        if connection.is_none() {
            let mut opened = open_database(&database_path(home_dir))?;
            crate::library::companion::repair_global_title(&mut opened, home_dir)?;
            *connection = Some(opened);
        }
        let connection = connection
            .as_mut()
            .ok_or_else(|| PersistenceError::new("Database connection was not initialized"))?;
        operation(connection)
    }

    fn get_app_config(&self, home_dir: &Path) -> Result<AppConfig, PersistenceError> {
        self.with_connection(home_dir, |connection| read_app_config(connection))
    }

    pub(crate) fn list_provider_accounts(
        &self,
        home_dir: &Path,
    ) -> Result<Vec<ProviderAccountRecord>, PersistenceError> {
        self.with_connection(home_dir, |connection| list_provider_accounts(connection))
    }

    pub(crate) fn check_database_integrity(
        &self,
        home_dir: &Path,
    ) -> Result<DatabaseIntegrityResult, PersistenceError> {
        self.with_connection(home_dir, |connection| check_database_integrity(connection))
    }

    // Drop the cached SQLite handle. Tests use it before remove_dir_all so NTFS
    // releases the .db file even when detached OAuth threads still hold Arc
    // clones of this state. Production never needs it: closing a Jarvis session
    // drops the whole process.
    #[cfg(test)]
    pub(crate) fn close(&self) {
        if let Ok(mut guard) = self.connection.lock() {
            *guard = None;
        }
    }
}

#[tauri::command]
pub async fn get_app_config(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppConfig, PersistenceError> {
    let home_dir = app.path().home_dir().map_err(|error| {
        PersistenceError::new(format!("Unable to resolve home directory: {error}"))
    })?;
    let state = state.inner().clone();

    tauri::async_runtime::spawn_blocking(move || state.get_app_config(&home_dir))
        .await
        .map_err(|error| PersistenceError::new(format!("Database task failed: {error}")))?
}

#[tauri::command]
pub async fn complete_onboarding(
    app: AppHandle,
    state: State<'_, AppState>,
    choice: ModelChoice,
) -> Result<AppConfig, PersistenceError> {
    use crate::claude::Executor;
    let home = app
        .path()
        .home_dir()
        .map_err(|cause| PersistenceError::new(cause.to_string()))?;
    let state = state.inner().clone();
    let existing = state.get_app_config(&home)?;
    if existing.onboarding_completed {
        return Ok(existing);
    }
    let runtime_ready =
        match choice.executor {
            Executor::Claude => {
                let runtime = crate::claude::get_claude_runtime(app.state(), app.state())
                    .await
                    .map_err(PersistenceError::new)?;
                runtime.installed
                    && runtime.authenticated
                    && runtime.models.iter().any(|model| {
                        model.id == choice.model && runtime.preferences.allows(&model.id)
                    })
            }
            Executor::Muse => {
                let runtime = crate::muse::get_muse_runtime(app.state(), app.state())
                    .await
                    .map_err(PersistenceError::new)?;
                runtime.installed
                    && runtime.authenticated
                    && runtime.models.iter().any(|model| {
                        model.id == choice.model && runtime.preferences.allows(&model.id)
                    })
            }
            _ => true,
        };
    if !runtime_ready {
        return Err(PersistenceError::new(
            "Conecte o executor e selecione um modelo disponível.",
        ));
    }
    let oauth = app
        .state::<crate::openai_codex::OpenAiCodexState>()
        .inner()
        .clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::core::require_ready(&home).map_err(|cause| PersistenceError::new(cause.message))?;
        settings::validate_choice(&state, &oauth, &home, &choice)
            .map_err(|cause| PersistenceError::new(cause.message()))?;
        state.with_connection(&home, |db| complete_app_config(db, &choice))
    })
    .await
    .map_err(|cause| PersistenceError::new(cause.to_string()))?
}

#[cfg(test)]
mod tests {
    #[test]
    fn tool_migration_clears_retired_models_and_inherits_unconfigured_tools() {
        let mut db = Connection::open_in_memory().unwrap();
        for migration in super::MIGRATIONS.iter().take(11) {
            db.execute_batch(migration.sql).unwrap();
        }
        db.pragma_update(None, "user_version", 11).unwrap();
        db.execute(
            "INSERT INTO web_search_config (id, account_alias) VALUES (1, NULL)",
            [],
        )
        .unwrap();
        db.execute("INSERT INTO provider_accounts (alias, provider_kind, account_id) VALUES ('antigravity-personal', 'antigravity', 'account')", []).unwrap();
        db.execute("INSERT INTO vision_config (id, account_alias, model) VALUES (1, 'antigravity-personal', 'gemini-3.8-flash')", []).unwrap();
        crate::persistence::initialize_database(&mut db).unwrap();
        assert!(db
            .query_row(
                "SELECT inherit_chat FROM web_search_config WHERE id = 1",
                [],
                |row| row.get::<_, bool>(0)
            )
            .unwrap());
        let preserved: (bool, Option<String>) = db
            .query_row("SELECT inherit_chat, model FROM vision_config", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap();
        assert_eq!(preserved, (false, None));
    }

    #[test]
    fn provider_migration_preserves_codex_accounts_and_search_selection() {
        let mut connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .pragma_update(None, "foreign_keys", true)
            .unwrap();
        for migration in super::MIGRATIONS.iter().take(7) {
            connection.execute_batch(migration.sql).unwrap();
        }
        connection.pragma_update(None, "user_version", 7).unwrap();
        connection.execute("INSERT INTO provider_accounts(alias, provider_kind, account_id) VALUES ('openai-codex-old','openai-codex','account-old')", []).unwrap();
        connection
            .execute("UPDATE provider_accounts SET enabled=0", [])
            .unwrap();
        connection
            .execute(
                "INSERT INTO web_search_config (id,account_alias) VALUES (1,'openai-codex-old')",
                [],
            )
            .unwrap();
        super::initialize_database(&mut connection).unwrap();
        let accounts = super::list_provider_accounts(&connection).unwrap();
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].alias, "openai-codex-old");
        assert!(!accounts[0].enabled);
        assert_eq!(
            connection
                .query_row("SELECT account_alias FROM web_search_config", [], |row| row
                    .get::<_, String>(0))
                .unwrap(),
            "openai-codex-old"
        );
        assert!(connection.execute(
            "INSERT INTO provider_accounts(alias,provider_kind,account_id) VALUES ('antigravity-new','antigravity','retired')",
            [],
        ).is_err());
        assert_eq!(super::list_provider_accounts(&connection).unwrap().len(), 1);
        assert_eq!(
            connection
                .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap(),
            0
        );
        super::delete_provider_account(&connection, "openai-codex-old").unwrap();
        assert_eq!(
            connection
                .query_row("SELECT account_alias FROM web_search_config", [], |row| row
                    .get::<_, Option<String>>(0))
                .unwrap(),
            Some("openai-codex-old".into())
        );
    }
    use super::*;

    fn in_memory_database() -> Connection {
        let mut connection = Connection::open_in_memory().expect("in-memory SQLite");
        initialize_database(&mut connection).expect("initial migration");
        connection
    }

    #[test]
    fn resolves_the_exact_native_database_path() {
        assert_eq!(
            database_path(Path::new("/Users/example")),
            crate::data_dir::root(Path::new("/Users/example")).join("jarvis.db")
        );
    }

    #[test]
    fn initialization_configures_a_five_second_busy_timeout() {
        let mut connection = Connection::open_in_memory().expect("in-memory SQLite");
        connection
            .busy_timeout(Duration::ZERO)
            .expect("disable default timeout");

        initialize_database(&mut connection).expect("initialize database");

        let configured: i64 = connection
            .pragma_query_value(None, "busy_timeout", |row| row.get(0))
            .expect("configured busy timeout");
        assert_eq!(configured, 5_000);
    }

    #[test]
    fn transient_external_write_contention_waits_instead_of_failing() {
        use rusqlite::TransactionBehavior;
        use std::{sync::mpsc, thread};

        let directory = tempfile::tempdir().expect("temporary database directory");
        let path = directory.path().join("contention.sqlite");
        let mut holder = open_database(&path).expect("lock holder connection");
        holder
            .execute_batch(
                "CREATE TABLE contention_probe (id INTEGER PRIMARY KEY, value TEXT NOT NULL);",
            )
            .expect("contention table");
        let contender = open_database(&path).expect("contending connection");
        let transaction = holder
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .expect("acquire write lock");
        transaction
            .execute(
                "INSERT INTO contention_probe (id, value) VALUES (1, 'holder')",
                [],
            )
            .expect("holder write");

        let (started_tx, started_rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            started_tx.send(()).expect("signal contention start");
            let started = Instant::now();
            let result = contender.execute(
                "INSERT INTO contention_probe (id, value) VALUES (2, 'contender')",
                [],
            );
            (result, started.elapsed())
        });
        started_rx.recv().expect("contention start");
        thread::sleep(Duration::from_millis(80));
        transaction.commit().expect("release write lock");

        let (result, elapsed) = worker.join().expect("contending writer");
        assert_eq!(result.expect("write after transient lock"), 1);
        assert!(elapsed >= Duration::from_millis(40));
    }

    #[test]
    fn quick_check_reports_integrity_and_effective_connection_settings() {
        let directory = tempfile::tempdir().expect("temporary database directory");
        let connection = open_database(&directory.path().join("integrity.sqlite"))
            .expect("initialized database");

        let result = check_database_integrity(&connection).expect("quick check result");

        assert!(result.healthy);
        assert_eq!(result.details, ["ok"]);
        assert_eq!(result.busy_timeout_ms, 5_000);
        assert_ne!(result.journal_mode.to_ascii_lowercase(), "wal");
    }

    #[test]
    fn migration_creates_one_default_singleton_row() {
        let connection = in_memory_database();

        let version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .expect("schema version");
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM app_config", [], |row| row.get(0))
            .expect("singleton count");

        assert_eq!(version, CURRENT_SCHEMA_VERSION);
        assert_eq!(count, 1);
        assert_eq!(
            read_app_config(&connection).expect("default config"),
            AppConfig {
                onboarding_completed: false,
            }
        );
    }

    #[test]
    fn singleton_check_rejects_an_extra_row() {
        let connection = in_memory_database();

        let result = connection.execute("INSERT INTO app_config (id) VALUES (?1)", params![2_i64]);

        assert!(result.is_err());
    }

    #[test]
    fn onboarding_persists_the_initial_bot_model_and_reuses_the_library() {
        let mut db = in_memory_database();
        let workspace = crate::library::ensure_workspace(&db).unwrap();
        let choice = ModelChoice {
            executor: crate::claude::Executor::Claude,
            account: String::new(),
            model: "default".into(),
            reasoning: None,
            service_tier: None,
            fallback: None,
        };
        assert!(
            complete_app_config(&mut db, &choice)
                .unwrap()
                .onboarding_completed
        );
        let replacement = ModelChoice {
            model: "sonnet".into(),
            ..choice.clone()
        };
        initialize_database(&mut db).unwrap();
        complete_app_config(&mut db, &replacement).unwrap();
        let (selected, count, model): (String, i64, String) = db.query_row(
            "SELECT (SELECT workspace_id FROM navigation_selection), (SELECT count(*) FROM workspaces), initial_bot_model FROM app_config",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        assert_eq!((selected, count), (workspace, 1));
        assert_eq!(serde_json::from_str::<ModelChoice>(&model).unwrap(), choice);
        assert!(list_provider_accounts(&db).unwrap().is_empty());
    }

    #[test]
    fn context7_migration_removes_only_unconfigured_seed() {
        for configured in [false, true] {
            let mut db = Connection::open_in_memory().unwrap();
            for migration in MIGRATIONS.iter().take(13) {
                db.execute_batch(migration.sql).unwrap();
            }
            db.pragma_update(None, "user_version", 13).unwrap();
            db.execute(
                "UPDATE mcp_servers SET configured = ?1 WHERE id = 'builtin-context7'",
                [configured],
            )
            .unwrap();
            initialize_database(&mut db).unwrap();
            let count = db
                .query_row(
                    "SELECT count(*) FROM mcp_servers WHERE id = 'builtin-context7'",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap();
            assert_eq!(count, i64::from(configured));
        }
    }

    #[test]
    fn latest_schema_preserves_existing_app_config() {
        let mut connection = Connection::open_in_memory().expect("in-memory SQLite");
        connection
            .execute_batch(include_str!("../../drizzle/0000_heavy_tomas.sql"))
            .expect("historical migration");
        connection
            .pragma_update(None, "user_version", 1_i64)
            .expect("schema version");
        connection
            .execute(
                "INSERT INTO app_config (id, onboarding_completed) VALUES (?1, ?2)",
                params![1_i64, 1_i64],
            )
            .expect("existing app config");

        initialize_database(&mut connection).expect("latest schema");

        let version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .expect("schema version");
        assert_eq!(version, CURRENT_SCHEMA_VERSION);
        assert_eq!(
            read_app_config(&connection).expect("preserved app config"),
            AppConfig {
                onboarding_completed: true,
            }
        );
        assert_eq!(
            list_provider_accounts(&connection)
                .expect("provider account list")
                .len(),
            0
        );
    }

    #[test]
    fn provider_accounts_support_two_aliases_and_reject_duplicate_keys() {
        let connection = in_memory_database();
        insert_provider_account(&connection, "openai-codex-one", "account-one", None)
            .expect("first account");
        insert_provider_account(&connection, "openai-codex-two", "account-two", None)
            .expect("second account");

        assert_eq!(
            list_provider_accounts(&connection)
                .expect("account list")
                .len(),
            2
        );
        assert!(
            insert_provider_account(&connection, "openai-codex-one", "account-three", None)
                .is_err()
        );
        assert!(
            insert_provider_account(&connection, "openai-codex-three", "account-two", None)
                .is_err()
        );
    }

    #[test]
    fn provider_account_delete_is_parameterized_and_schema_has_no_token_columns() {
        let connection = in_memory_database();
        insert_provider_account(&connection, "openai-codex-one", "account-one", None)
            .expect("first account");
        insert_provider_account(&connection, "openai-codex-two", "account-two", None)
            .expect("second account");

        delete_provider_account(
            &connection,
            "openai-codex-one'; DELETE FROM provider_accounts; --",
        )
        .expect("parameterized delete");
        assert_eq!(
            list_provider_accounts(&connection)
                .expect("account list")
                .len(),
            2
        );

        delete_provider_account(&connection, "openai-codex-one").expect("delete account");
        let mut statement = connection
            .prepare("PRAGMA table_info(provider_accounts)")
            .expect("provider schema");
        let columns = statement
            .query_map([], |row| row.get::<_, String>(1))
            .expect("provider columns")
            .collect::<Result<Vec<_>, _>>()
            .expect("provider column names");
        assert_eq!(
            columns,
            vec![
                "alias",
                "provider_kind",
                "account_id",
                "created_at",
                "enabled",
                "show_usage",
                "show_third_party_usage",
                "usage_alert_window",
                "usage_alert_threshold",
                "show_five_hour_usage",
                "show_weekly_usage",
                "display_name"
            ]
        );
        assert_eq!(
            list_provider_accounts(&connection)
                .expect("account list")
                .len(),
            1
        );
    }
}
