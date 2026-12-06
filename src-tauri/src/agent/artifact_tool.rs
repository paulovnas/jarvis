use super::{workflow, AgentError, Session, ToolCall, Value};
use crate::{artifacts::tools, persistence::AppState};
use std::path::Path;

pub(super) use tools::{definitions, handles, INSTRUCTIONS, LIST, PUBLISH, READ};

pub(super) fn personal_definitions() -> [Value; 5] {
    let mut definitions = definitions();
    for definition in &mut definitions {
        if definition["name"] == PUBLISH {
            if let Some(properties) = definition["parameters"]["properties"].as_object_mut() {
                properties.remove("path");
                if let Some(content) = properties.get_mut("content") {
                    content["description"] = Value::String(tools::CONTENT_DESCRIPTION.into());
                }
            }
            definition["parameters"]["required"] =
                serde_json::json!(["title", "filename", "content"]);
        }
    }
    definitions
}

pub(super) async fn execute(
    session: &Session,
    owner: &Session,
    execution: Option<&workflow::Execution>,
    state: &AppState,
    home: &Path,
    tool: &ToolCall,
) -> Result<String, AgentError> {
    let call_key = {
        let data = session.data.lock().map_err(|_| AgentError::internal())?;
        let turn = data.turns.last().ok_or_else(AgentError::internal)?;
        serde_json::json!([session.id, turn.turn.id, tool.id]).to_string()
    };
    tools::execute(
        execution.and_then(workflow::Execution::native_app).cloned(),
        state.clone(),
        home.to_owned(),
        owner.id.clone(),
        call_key,
        tool.name.clone(),
        tool.args.clone(),
    )
    .await
    .map_err(|cause| AgentError::new(cause.code, &cause.message))
}
