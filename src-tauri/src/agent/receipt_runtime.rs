use super::{bot_runtime, message_receipts, reactions, AgentError, Session};
use crate::diagnostics::ProviderTransportStage;
use reactions::{MessageKind, MessageTarget};
use serde_json::{json, Value};
use std::collections::HashSet;

pub(super) fn target(turn_id: &str, kind: MessageKind, message_id: &str) -> MessageTarget {
    MessageTarget {
        turn_id: turn_id.into(),
        kind,
        message_id: message_id.into(),
    }
}

pub(super) fn tag(item: &mut Value, target: &MessageTarget) {
    item["_jarvis_receipt_targets"] = json!([target]);
}

pub(super) fn targets(item: &Value) -> Vec<MessageTarget> {
    if item["role"] != "user"
        || !item["content"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty())
    {
        return vec![];
    }
    item.get("_jarvis_receipt_targets")
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default()
}

pub(super) fn human() -> bot_runtime::Speaker {
    bot_runtime::Speaker {
        id: bot_runtime::HUMAN.into(),
        name: "Você".into(),
    }
}

impl Session {
    pub(super) fn track_opening(&self) {
        let Some(store) = &self.receipts else { return };
        let entry = self.data.lock().ok().and_then(|data| {
            let turn = data.turns.last()?;
            let speaker = turn.turn.bot_speaker.clone()?;
            let target = targets(turn.wire.first()?).into_iter().find(|target| {
                matches!(target.kind, MessageKind::User) && target.turn_id == turn.turn.id
            })?;
            Some((target, speaker))
        });
        if let Some((target, speaker)) = entry {
            store.track(&target, &human(), &speaker);
        }
    }

    pub(super) fn track_correction(&self, turn_id: &str, message: &super::queue::QueuedMessage) {
        if let (Some(store), Some(speaker)) = (&self.receipts, &message.bot_speaker) {
            store.track(
                &target(turn_id, MessageKind::Correction, &message.id),
                &human(),
                speaker,
            );
        }
    }

    pub(super) fn receipt_speaker(&self) -> Option<bot_runtime::Speaker> {
        self.data
            .lock()
            .ok()?
            .turns
            .last()?
            .turn
            .bot_speaker
            .clone()
    }
}

pub(super) fn public_response(turn: &super::Turn) -> Option<(MessageTarget, bot_runtime::Speaker)> {
    let target = target(&turn.id, MessageKind::Response, &turn.id);
    let speaker = turn.bot_speaker.clone()?;
    target.exists_in(turn).then_some((target, speaker))
}

pub(super) fn addressed_input(
    turn: &super::StoredTurn,
) -> Option<(bot_runtime::Speaker, Vec<MessageTarget>)> {
    let speaker = turn.turn.bot_speaker.clone()?;
    let targets: Vec<_> = turn.wire.iter().flat_map(targets).collect();
    (!targets.is_empty()).then_some((speaker, targets))
}

pub(super) fn rejected_before_delivery(error: &AgentError) -> bool {
    error.code == "hook_prompt_blocked"
        || error.provider_metadata.as_deref().is_some_and(|metadata| {
            metadata.transport_stage == Some(ProviderTransportStage::ResponseHeaders)
                && matches!(metadata.http_status, Some(401 | 403))
        })
}

#[test]
fn only_an_explicit_pre_delivery_rejection_changes_an_unsent_receipt() {
    use crate::diagnostics::ProviderMetadata;

    assert!(rejected_before_delivery(&AgentError::new(
        "hook_prompt_blocked",
        "Blocked"
    )));
    assert!(!rejected_before_delivery(&AgentError::new(
        "provider_network",
        "Disconnected"
    )));
    for status in [401, 403, 503] {
        let mut error = AgentError::new("provider_auth", "Denied");
        let mut metadata = ProviderMetadata::new(Some(status), None, None);
        metadata.transport_stage = Some(ProviderTransportStage::ResponseStream);
        error.provider_metadata = Some(Box::new(metadata.clone()));
        assert!(!rejected_before_delivery(&error));
        metadata.transport_stage = Some(ProviderTransportStage::ResponseHeaders);
        error.provider_metadata = Some(Box::new(metadata));
        assert_eq!(rejected_before_delivery(&error), status != 503);
    }
}

pub(super) struct Progress<'a> {
    store: Option<&'a message_receipts::Store>,
    speaker: Option<bot_runtime::Speaker>,
    targets: Vec<MessageTarget>,
    delivered: HashSet<MessageTarget>,
    seen: HashSet<MessageTarget>,
}

impl<'a> Progress<'a> {
    pub(super) fn new(session: &'a Session) -> Self {
        Self {
            store: session.receipts.as_ref(),
            speaker: session.receipt_speaker(),
            targets: vec![],
            delivered: HashSet::new(),
            seen: HashSet::new(),
        }
    }

    pub(super) fn accept(&mut self, targets: Vec<MessageTarget>) {
        self.targets = targets
            .into_iter()
            .filter(|target| !self.seen.contains(target))
            .collect();
    }

    pub(super) fn delivered(&mut self) {
        if let (Some(store), Some(speaker)) = (self.store, &self.speaker) {
            let new: Vec<_> = self
                .targets
                .iter()
                .filter(|target| self.delivered.insert((*target).clone()))
                .cloned()
                .collect();
            store.advance(&new, speaker, message_receipts::Stage::Delivered);
        }
    }

    pub(super) fn acknowledge(&mut self, targets: Vec<MessageTarget>) {
        if !targets.is_empty() {
            self.targets.extend(
                targets
                    .into_iter()
                    .filter(|target| !self.seen.contains(target)),
            );
            self.delivered();
        }
    }

    pub(super) fn seen(&mut self) {
        if !self.targets.is_empty() {
            if let (Some(store), Some(speaker)) = (self.store, &self.speaker) {
                store.advance(&self.targets, speaker, message_receipts::Stage::Seen);
            }
            self.seen.extend(self.targets.drain(..));
        }
    }

    #[cfg(test)]
    pub(super) fn pending(&self) -> &[MessageTarget] {
        &self.targets
    }
}
