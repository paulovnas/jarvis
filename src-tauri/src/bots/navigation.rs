use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BotMove {
    target: BotChatTarget,
    section_id: Option<String>,
    before: Option<BotChatTarget>,
}

pub(crate) fn ensure_schema(db: &Connection) -> Result<(), PersistenceError> {
    for (table, schema) in [
        ("bot_sidebar_order", include_str!("navigation.sql")),
        (
            "bot_sidebar_section_order",
            include_str!("section_order.sql"),
        ),
    ] {
        let exists = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?1)",
            [table],
            |row| row.get::<_, bool>(0),
        )?;
        if !exists {
            db.execute_batch(schema)?;
        }
    }
    Ok(())
}

fn target_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<BotChatTarget> {
    match row.get::<_, Option<String>>(0)? {
        Some(id) => Ok(BotChatTarget::Bot(id)),
        None => Ok(BotChatTarget::Group(row.get(1)?)),
    }
}

pub(super) fn order(db: &Connection) -> Result<Vec<BotChatTarget>, PersistenceError> {
    Ok(db
        .prepare("SELECT bot_id,group_id FROM bot_sidebar_order ORDER BY position,rowid")?
        .query_map([], target_row)?
        .collect::<Result<_, _>>()?)
}

fn section_order(
    db: &Connection,
    section_id: Option<&str>,
) -> Result<Vec<BotChatTarget>, PersistenceError> {
    Ok(db
        .prepare(
            "SELECT o.bot_id,o.group_id FROM bot_sidebar_order o
         LEFT JOIN bots b ON b.id=o.bot_id
         LEFT JOIN bot_groups g ON g.project_id=o.group_id
         WHERE COALESCE(b.section_id,g.section_id) IS ?1 ORDER BY o.position",
        )?
        .query_map([section_id], target_row)?
        .collect::<Result<_, _>>()?)
}

fn write_positions(db: &Connection, targets: &[BotChatTarget]) -> Result<(), PersistenceError> {
    let mut update =
        db.prepare("UPDATE bot_sidebar_order SET position=?3 WHERE bot_id=?1 OR group_id=?2")?;
    for (position, target) in (0_i64..).zip(targets) {
        let (bot, group) = match target {
            BotChatTarget::Bot(id) => (Some(id), None),
            BotChatTarget::Group(id) => (None, Some(id)),
        };
        update.execute(params![bot, group, position])?;
    }
    Ok(())
}

pub(super) fn move_entry(
    db: &mut Connection,
    request: BotMove,
) -> Result<BotsSnapshot, PersistenceError> {
    migration::require_completed(db)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let section_id = request.section_id.as_deref();
    section_exists(&tx, section_id)?;
    let mut targets = section_order(&tx, section_id)?;
    targets.retain(|target| *target != request.target);
    let position = match request.before {
        Some(before) => targets
            .iter()
            .position(|target| *target == before)
            .ok_or_else(missing)?,
        None => targets.len(),
    };
    let edited = match &request.target {
        BotChatTarget::Bot(id) if id == PRIMARY_BOT_ID => {
            return Err(error("O bot principal fica fixado no início da barra lateral."));
        }
        BotChatTarget::Bot(id) => tx.execute(
            "UPDATE bots SET section_id=?2 WHERE id=?1 AND scope_project_id IS NULL",
            params![id, section_id],
        )?,
        BotChatTarget::Group(id) => tx.execute(
            "UPDATE bot_groups SET section_id=?2 WHERE project_id=?1",
            params![id, section_id],
        )?,
    };
    if edited != 1 {
        return Err(missing());
    }
    targets.insert(position, request.target);
    write_positions(&tx, &targets)?;
    let result = snapshot(&tx)?;
    tx.commit()?;
    Ok(result)
}

pub(super) fn delete_section(
    db: &mut Connection,
    section_id: &str,
) -> Result<BotsSnapshot, PersistenceError> {
    migration::require_completed(db)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let detached = section_order(&tx, Some(section_id))?;
    if !detached.is_empty() {
        let mut root = section_order(&tx, None)?;
        root.extend(detached);
        write_positions(&tx, &root)?;
    }
    tx.execute("DELETE FROM bot_sections WHERE id=?1", [section_id])?;
    let result = snapshot(&tx)?;
    tx.commit()?;
    Ok(result)
}

pub(super) fn move_section(
    db: &mut Connection,
    section_id: &str,
    before_section_id: Option<&str>,
) -> Result<BotsSnapshot, PersistenceError> {
    migration::require_completed(db)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut sections: Vec<String> = tx
        .prepare("SELECT section_id FROM bot_sidebar_section_order ORDER BY position")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let source = sections
        .iter()
        .position(|id| id == section_id)
        .ok_or_else(missing)?;
    if before_section_id != Some(section_id) {
        let moving = sections.remove(source);
        let destination = match before_section_id {
            Some(before) => sections
                .iter()
                .position(|id| id == before)
                .ok_or_else(missing)?,
            None => sections.len(),
        };
        sections.insert(destination, moving);
        let mut update =
            tx.prepare("UPDATE bot_sidebar_section_order SET position=?2 WHERE section_id=?1")?;
        for (position, id) in (0_i64..).zip(&sections) {
            update.execute(params![id, position])?;
        }
    }
    let result = snapshot(&tx)?;
    tx.commit()?;
    Ok(result)
}

pub(super) fn collapse_section(db: &Connection, section_id: &str, collapsed: bool) -> Result<(), PersistenceError> {
    migration::require_completed(db)?;
    if db.execute("UPDATE bot_sections SET collapsed=?2 WHERE id=?1", params![section_id, collapsed])? != 1 {
        return Err(missing());
    }
    Ok(())
}

#[tauri::command]
pub async fn collapse_bot_section(
    app: AppHandle,
    state: State<'_, AppState>,
    section_id: String,
    collapsed: bool,
) -> Result<BotsSnapshot, PersistenceError> {
    let result = run(&app, state.inner().clone(), move |db, _| {
        collapse_section(db, &section_id, collapsed)?;
        snapshot(db)
    }).await?;
    let _ = app.emit("bots:changed", ());
    Ok(result)
}

#[tauri::command]
pub async fn move_bot_sidebar_entry(
    app: AppHandle,
    state: State<'_, AppState>,
    placement: BotMove,
) -> Result<BotsSnapshot, PersistenceError> {
    let result = run(&app, state.inner().clone(), move |db, _| {
        move_entry(db, placement)
    })
    .await?;
    let _ = app.emit("bots:changed", ());
    Ok(result)
}

#[tauri::command]
pub async fn move_bot_sidebar_section(
    app: AppHandle,
    state: State<'_, AppState>,
    section_id: String,
    before_section_id: Option<String>,
) -> Result<BotsSnapshot, PersistenceError> {
    let result = run(&app, state.inner().clone(), move |db, _| {
        move_section(db, &section_id, before_section_id.as_deref())
    })
    .await?;
    let _ = app.emit("bots:changed", ());
    Ok(result)
}
