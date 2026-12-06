//! Native receipts keep replayed model calls from creating or restoring a Bot twice.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Request {
    pub name: String,
    pub description: Option<String>,
    pub instructions: Option<String>,
    pub model: Option<RequestedModel>,
    pub scope: Option<ScopeInput>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RequestedModel {
    #[serde(default)]
    executor: crate::claude::Executor,
    #[serde(default)]
    account: String,
    model: String,
    reasoning: Option<String>,
}

impl RequestedModel {
    pub(crate) fn choice(&self) -> ModelChoice {
        ModelChoice {
            executor: self.executor,
            account: self.account.clone(),
            model: self.model.clone(),
            reasoning: self.reasoning.clone(),
            service_tier: None,
            fallback: None,
        }
    }
}

pub(crate) struct Origin<'a> {
    pub conversation_id: &'a str,
    pub turn_id: &'a str,
    pub tool_id: &'a str,
    pub actor_id: &'a str,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Receipt {
    pub bot_id: String,
    pub name: String,
    pub added_to_group: bool,
    pub created: bool,
}

pub(super) struct Scope {
    pub(super) group: Option<String>,
    tool_scope: Option<String>,
}

pub(super) fn authorize(
    db: &Connection,
    conversation_id: &str,
    actor_id: &str,
) -> Result<Scope, PersistenceError> {
    migration::require_completed(db)?;
    db.query_row(
        "SELECT g.project_id, b.tool_scope
           FROM bots b LEFT JOIN bot_groups g
             ON g.conversation_id = ?1 AND g.admin_bot_id = b.id
          WHERE b.id = ?2 AND (
              (b.id = ?3 AND b.conversation_id = ?1)
              OR EXISTS (
                  SELECT 1 FROM bot_group_members m
                   WHERE m.project_id = g.project_id AND m.bot_id = b.id
              )
          )",
        params![conversation_id, actor_id, PRIMARY_BOT_ID],
        |row| {
            Ok(Scope {
                group: row.get(0)?,
                tool_scope: row.get(1)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| {
        error("A ação exige o bot principal em chat direto ou o administrador atual do grupo.")
    })
}

pub(crate) fn check_permission(
    db: &Connection,
    origin: &Origin<'_>,
) -> Result<(), PersistenceError> {
    authorize(db, origin.conversation_id, origin.actor_id).map(|_| ())
}

impl Request {
    fn fingerprint(&self) -> Result<String, PersistenceError> {
        let fields = (
            self.name.trim(),
            self.description.as_deref().unwrap_or_default().trim(),
            self.instructions.as_deref().unwrap_or_default().trim(),
            &self.model,
        );
        let data = if let Some(scope) = &self.scope {
            serde_json::to_vec(&(fields, scope))
        } else {
            serde_json::to_vec(&fields)
        }
        .map_err(|_| error("Não foi possível validar o pedido de criação."))?;
        Ok(format!("{:x}", Sha256::digest(data)))
    }
}

fn read_receipt(
    db: &Connection,
    origin: &Origin<'_>,
    fingerprint: &str,
) -> Result<Option<Receipt>, PersistenceError> {
    let receipt = db
        .query_row(
            "SELECT actor_id, fingerprint, bot_id, bot_name, added_to_group
           FROM bot_creations
          WHERE conversation_id = ?1 AND turn_id = ?2
            AND (tool_id = ?3 OR fingerprint = ?4)
          ORDER BY (tool_id = ?3) DESC LIMIT 1",
            params![
                origin.conversation_id,
                origin.turn_id,
                origin.tool_id,
                fingerprint
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, bool>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((actor, accepted, bot_id, name, added_to_group)) = receipt else {
        return Ok(None);
    };
    if actor != origin.actor_id || accepted != fingerprint {
        return Err(error(
            "Esta chamada já foi usada em outro pedido de criação.",
        ));
    }
    let bot_id = bot_id.ok_or_else(|| error("O bot criado por este pedido já foi excluído."))?;
    Ok(Some(Receipt {
        bot_id,
        name,
        added_to_group,
        created: false,
    }))
}

pub(crate) fn replay(
    db: &Connection,
    origin: &Origin<'_>,
    request: &Request,
) -> Result<Option<Receipt>, PersistenceError> {
    check_permission(db, origin)?;
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='bot_creations')",
        [],
        |row| row.get(0),
    )?;
    if !exists {
        return Ok(None);
    }
    read_receipt(db, origin, &request.fingerprint()?)
}

pub(crate) fn create(
    db: &mut Connection,
    home: &Path,
    origin: &Origin<'_>,
    request: &Request,
    model: &ModelChoice,
) -> Result<Receipt, PersistenceError> {
    let name = label(&request.name)?;
    let description = request.description.as_deref().unwrap_or_default().trim();
    let instructions = request.instructions.as_deref().unwrap_or_default().trim();
    validate_document(description, 2 * 1024)?;
    validate_document(instructions, MAX_DOCUMENT)?;
    model
        .validate_shape()
        .map_err(|cause| error(cause.message()))?;
    let fingerprint = request.fingerprint()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let scope = authorize(&tx, origin.conversation_id, origin.actor_id)?;
    let requested_group = request.scope.as_ref().and_then(ScopeInput::project);
    if scope.group.is_some() && request.scope.is_some() && requested_group != scope.group.as_deref() {
        return Err(error("O administrador só pode criar bots no escopo do próprio grupo."));
    }
    let project = scope.group.as_deref().or(requested_group);
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS bot_creations (
            conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
            turn_id TEXT NOT NULL,
            tool_id TEXT NOT NULL,
            actor_id TEXT NOT NULL,
            fingerprint TEXT NOT NULL,
            bot_id TEXT REFERENCES bots(id) ON DELETE SET NULL,
            bot_name TEXT NOT NULL,
            added_to_group INTEGER NOT NULL,
            PRIMARY KEY (conversation_id, turn_id, tool_id),
            UNIQUE (conversation_id, turn_id, fingerprint)
        )",
    )?;
    if let Some(receipt) = read_receipt(&tx, origin, &fingerprint)? {
        return Ok(receipt);
    }
    require_available_name(&tx, name, None, project)?;
    let id = library::new_id().map_err(library_error)?;
    if let Some(project_id) = project {
        require_group(&tx, project_id)?;
    }
    let appearance = BotAppearance::default();
    tx.execute(
        "INSERT INTO bots(id,name,description,instructions,model,shape,color,eyes,tool_scope,scope_project_id)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![
            id,
            name,
            description,
            instructions,
            encode_model(Some(model))?,
            appearance.shape,
            appearance.color,
            appearance.eyes,
            scope.tool_scope,
            project,
        ],
    )?;
    if let Some(group) = project {
        add_member_row(&tx, group, &id)?;
    } else {
        workspace::ensure(home, &id)?;
    }
    let added_to_group = project.is_some();
    tx.execute(
        "INSERT INTO bot_creations(conversation_id,turn_id,tool_id,actor_id,fingerprint,bot_id,bot_name,added_to_group)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![origin.conversation_id, origin.turn_id, origin.tool_id, origin.actor_id,
            fingerprint, id, name, added_to_group],
    )?;
    tx.commit()?;
    Ok(Receipt {
        bot_id: id,
        name: name.to_owned(),
        added_to_group,
        created: true,
    })
}
