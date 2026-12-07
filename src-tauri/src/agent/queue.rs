use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub(super) struct QueuedMessage {
    pub id: String,
    pub content: String,
    pub options: TurnOptions,
    #[serde(default)]
    pub parts: Vec<skill_input::MessagePart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub(super) bot_speaker: Option<bot_runtime::Speaker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) auxiliary_for: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(type = "number", optional))]
    pub(super) sent_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) after_step: Option<usize>,
}

impl QueuedMessage {
    pub(super) fn scheduled(&self) -> bool {
        self.auxiliary_for.is_none()
    }

    fn auxiliary_for(&self, turn_id: &str) -> bool {
        self.auxiliary_for.as_deref() == Some(turn_id)
    }
}

fn validate_next_queued_executor(data: &SessionData) -> Result<(), AgentError> {
    if data
        .extras
        .queue
        .iter()
        .find(|message| message.scheduled())
        .is_some_and(|message| {
            message.bot_speaker.is_none()
                && message.options.executor == crate::claude::Executor::Unavailable
        })
    {
        return Err(AgentError::new(
            "unsupported_executor",
            "Uma mensagem na fila usa um executor removido. Retire-a da fila para editar, escolha um modelo suportado e envie novamente. A fila e seu pedido foram preservados.",
        ));
    }
    Ok(())
}

impl Session {
    pub(super) fn record_group_user_message(
        &self,
        run_id: &str,
        message: QueuedMessage,
    ) -> Result<Option<ChatSnapshot>, AgentError> {
        let mut data = self.data.lock().map_err(|_| AgentError::internal())?;
        if self.journal_maintenance.load(Ordering::Acquire) {
            return Err(journal_maintenance::maintenance_error());
        }
        if data.storage_failed {
            return Err(AgentError::storage());
        }
        if !data.active.as_ref().is_some_and(|active| {
            active.id == run_id && active.accepts_bot_message()
        }) || message.bot_speaker.as_ref().is_some_and(|speaker| has_scheduled_bot(&data, speaker)) {
            return Ok(None);
        }
        let mut turn = data
            .turns
            .last()
            .filter(|last| last.turn.id == run_id)
            .cloned()
            .ok_or_else(AgentError::internal)?;
        append_worker_direction(&mut turn, message.clone());
        self.persist_turn(&mut data, &turn)?;
        *data.turns.last_mut().ok_or_else(AgentError::internal)? = turn;
        data.revision = next_revision();
        let snapshot = self.snapshot_data(&data);
        drop(data);
        self.track_correction(run_id, &message);
        Ok(Some(snapshot))
    }

    pub(super) fn enqueue_bot_correction(
        &self,
        speaker: &bot_runtime::Speaker,
        content: &str,
        parts: &[skill_input::MessagePart],
    ) -> Result<Option<QueuedMessage>, AgentError> {
        let mut data = self.data.lock().map_err(|_| AgentError::internal())?;
        let message = self.enqueue_bot_correction_locked(&mut data, speaker, content, parts)?;
        drop(data);
        if let Some(message) = &message {
            if let Some(turn_id) = &message.auxiliary_for {
                self.track_correction(turn_id, message);
            }
        }
        Ok(message)
    }

    fn enqueue_bot_correction_locked(
        &self,
        data: &mut SessionData,
        speaker: &bot_runtime::Speaker,
        content: &str,
        parts: &[skill_input::MessagePart],
    ) -> Result<Option<QueuedMessage>, AgentError> {
        if self.journal_maintenance.load(Ordering::Acquire) {
            return Err(journal_maintenance::maintenance_error());
        }
        let Some(active) = data
            .active
            .as_ref()
            .filter(|active| active.accepts_bot_message())
        else {
            return Ok(None);
        };
        let last = data.turns.last().ok_or_else(AgentError::internal)?;
        if last.turn.id != active.id || has_scheduled_bot(data, speaker) || last
            .turn
            .bot_speaker
            .as_ref()
            .is_none_or(|running| running.id != speaker.id)
        {
            return Ok(None);
        }
        if data.extras.queue.len() >= 20 {
            return Err(AgentError::new(
                "queue_full",
                "A fila deste bot está cheia.",
            ));
        }
        let message = QueuedMessage {
            id: library::new_id()?,
            content: content.to_owned(),
            options: last.turn.options.clone(),
            parts: parts.to_owned(),
            bot_speaker: Some(speaker.clone()),
            auxiliary_for: Some(active.id.clone()),
            sent_at: Some(now()),
            after_step: Some(last.turn.steps.len()),
        };
        let mut queue = data.extras.queue.clone();
        queue.push(message.clone());
        self.checkpoint(data, "queue_checkpoint", &queue)?;
        data.extras.queue = queue;
        data.revision = next_revision();
        Ok(Some(message))
    }

    pub(super) fn has_pending_bot_correction(&self) -> Result<bool, AgentError> {
        let data = self.data.lock().map_err(|_| AgentError::internal())?;
        Ok(data.active.as_ref().is_some_and(|active| {
            data.extras
                .queue
                .iter()
                .any(|message| message.bot_speaker.is_some() && message.auxiliary_for(&active.id))
        }))
    }

    pub(super) fn record_bot_correction(
        &self,
        run_id: &str,
        worker: &Session,
        speaker: &bot_runtime::Speaker,
        content: &str,
        parts: &[skill_input::MessagePart],
    ) -> Result<bool, AgentError> {
        let mut data = self.data.lock().map_err(|_| AgentError::internal())?;
        if data
            .active
            .as_ref()
            .is_none_or(|active| active.id != run_id || !active.accepts_bot_message())
            || has_scheduled_bot(&data, speaker)
        {
            return Ok(false);
        }
        if data.storage_failed {
            return Err(AgentError::storage());
        }
        let Some(mut turn) = data
            .turns
            .last()
            .filter(|last| last.turn.id == run_id)
            .cloned()
        else {
            return Ok(false);
        };
        let mut worker_data = worker.data.lock().map_err(|_| AgentError::internal())?;
        if worker_data.turns.last().and_then(|turn| turn.wire.first())
            .is_none_or(|item| item["_jarvis_root_turn_id"] != run_id) {
            return Ok(false);
        }
        let Some(message) = worker.enqueue_bot_correction_locked(&mut worker_data, speaker, content, parts)? else {
            return Ok(false);
        };
        append_worker_direction(&mut turn, message.clone());
        if let Err(error) = self.persist_turn(&mut data, &turn) {
            let mut queue = worker_data.extras.queue.clone();
            queue.retain(|queued| queued.id != message.id);
            if worker.checkpoint(&mut worker_data, "queue_checkpoint", &queue).is_ok() {
                worker_data.extras.queue = queue;
            }
            return Err(error);
        }
        *data.turns.last_mut().ok_or_else(AgentError::internal)? = turn;
        data.revision = next_revision();
        drop(data);
        drop(worker_data);
        self.track_correction(run_id, &message);
        Ok(true)
    }

    #[cfg(test)]
    pub(super) fn submit_live_message(
        &self,
        content: String,
        options: TurnOptions,
        parts: Vec<skill_input::MessagePart>,
    ) -> Result<watch::Receiver<bool>, AgentError> {
        self.submit_live_routed(content, options, parts, None)
    }

    /// Live has its own durable queue; admission must never drain an unrelated recovered turn.
    pub(super) fn submit_live_routed(
        &self,
        content: String,
        options: TurnOptions,
        parts: Vec<skill_input::MessagePart>,
        speaker: Option<bot_runtime::Speaker>,
    ) -> Result<watch::Receiver<bool>, AgentError> {
        let mut data = self.data.lock().map_err(|_| AgentError::internal())?;
        if self.journal_maintenance.load(Ordering::Acquire) {
            return Err(journal_maintenance::maintenance_error());
        }
        let signal = self.reserve_routed_locked(&mut data, content, options, None, parts, speaker.map(|bot| (bot, true)))?;
        // The old interrupted turn remains in the journal; only explicit user retry can resume it.
        data.recovery = None;
        drop(data);
        self.track_opening();
        Ok(signal)
    }

    pub(super) fn edit_queued(&self, id: &str, content: String) -> Result<(), AgentError> {
        if content.trim().is_empty() || content.len() > 100_000 {
            return Err(AgentError::new(
                "invalid_message",
                "Envie uma mensagem entre 1 e 100.000 bytes.",
            ));
        }
        let mut data = self.data.lock().map_err(|_| AgentError::internal())?;
        if data.compacting || data.manual_compaction {
            return Err(AgentError::new(
                "compacting",
                "Aguarde a compactação terminar.",
            ));
        }
        let mut queue = data.extras.queue.clone();
        let message = queue
            .iter_mut()
            .find(|message| message.id == id && message.scheduled())
            .ok_or_else(|| {
                AgentError::new(
                    "queue_started",
                    "A mensagem já começou a ser enviada ou foi retirada da fila.",
                )
            })?;
        if !message.parts.is_empty() {
            // Preserve authorized skills and attachments, while replacing the
            // text that the desktop renders from the structured message parts.
            let mut remaining = content.as_str();
            let mut parts = vec![];
            let mut retained = vec![];
            for part in &message.parts {
                match part {
                    skill_input::MessagePart::Skill { name, .. } => {
                        let mention = format!("/{name}");
                        if let Some(index) = remaining.find(&mention) {
                            parts.push(skill_input::MessagePart::Text {
                                text: remaining[..index].into(),
                            });
                            parts.push(part.clone());
                            remaining = &remaining[index + mention.len()..];
                        } else {
                            retained.push(part.clone());
                        }
                    }
                    skill_input::MessagePart::Attachment { .. } => retained.push(part.clone()),
                    skill_input::MessagePart::Text { .. } => {}
                }
            }
            parts.push(skill_input::MessagePart::Text {
                text: remaining.into(),
            });
            parts.extend(retained);
            message.parts = parts;
        }
        message.content = content;
        self.checkpoint(&mut data, "queue_checkpoint", &queue)?;
        data.extras.queue = queue;
        data.revision = next_revision();
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn submit(
        &self,
        content: String,
        options: TurnOptions,
    ) -> Result<Option<watch::Receiver<bool>>, AgentError> {
        self.submit_message(content, options, vec![])
    }

    pub(super) fn submit_message(
        &self,
        content: String,
        options: TurnOptions,
        parts: Vec<skill_input::MessagePart>,
    ) -> Result<Option<watch::Receiver<bool>>, AgentError> {
        self.submit_message_with_selection(content, options, parts, true, None, false)
    }

    pub(super) fn submit_bot_message(
        &self,
        content: String,
        options: TurnOptions,
        parts: Vec<skill_input::MessagePart>,
        speaker: bot_runtime::Speaker,
        correction: bool,
    ) -> Result<Option<watch::Receiver<bool>>, AgentError> {
        self.submit_message_with_selection(
            content,
            options,
            parts,
            false,
            Some(speaker),
            correction,
        )
    }

    #[cfg(test)]
    pub(super) fn submit_explicit_message(
        &self,
        content: String,
        options: TurnOptions,
        parts: Vec<skill_input::MessagePart>,
    ) -> Result<Option<watch::Receiver<bool>>, AgentError> {
        self.submit_message_with_selection(content, options, parts, false, None, false)
    }

    fn submit_message_with_selection(
        &self,
        content: String,
        options: TurnOptions,
        parts: Vec<skill_input::MessagePart>,
        inherit_active: bool,
        bot_speaker: Option<bot_runtime::Speaker>,
        correction: bool,
    ) -> Result<Option<watch::Receiver<bool>>, AgentError> {
        let mut data = self.data.lock().map_err(|_| AgentError::internal())?;
        if self.journal_maintenance.load(Ordering::Acquire) {
            return Err(journal_maintenance::maintenance_error());
        }
        if data.storage_failed {
            return Err(AgentError::storage());
        }
        if data.compacting || data.manual_compaction {
            return Err(AgentError::new(
                "compacting",
                "Aguarde a compactação terminar.",
            ));
        }
        if data.active.is_none() && data.recovery.is_none() {
            validate_next_queued_executor(&data)?;
        }
        if data.active.is_none() && data.recovery.is_none() && data.extras.queue.is_empty() {
            let signal = self.reserve_routed_locked(&mut data, content, options, None, parts, bot_speaker.map(|bot| (bot, true)))?;
            drop(data);
            self.track_opening();
            return Ok(Some(signal));
        }
        if data.extras.queue.len() >= 20 {
            return Err(AgentError::new(
                "queue_full",
                "A fila aceita até 20 mensagens. Aguarde ou retire uma mensagem.",
            ));
        }
        let accepted = options.model_selection.clone();
        let selected = workflow::settings::chat::selection_key(&options).ok();
        let mut options = data
            .turns
            .last()
            .filter(|_| inherit_active && (data.active.is_some() || data.recovery.is_some()))
            .map(|turn| turn.turn.options.clone())
            .unwrap_or(options);
        if selected == workflow::settings::chat::selection_key(&options).ok() {
            if let Some(accepted) = accepted {
                accepted.apply(&mut options);
                options.model_selection = Some(accepted);
            }
        }
        options.approval_mode = ApprovalMode::Yolo;
        options.executor.require_available()?;
        let auxiliary_for = if correction && bot_speaker.as_ref().is_some_and(|speaker| !has_scheduled_bot(&data, speaker)) {
            data.active
                .as_ref()
                .filter(|active| active.accepts_bot_message())
                .filter(|active| {
                    data.turns.last().is_some_and(|turn| {
                        turn.turn.id == active.id && turn.turn.bot_speaker.as_ref().map(|speaker| &speaker.id)
                            == bot_speaker.as_ref().map(|speaker| &speaker.id)
                    })
                })
                .map(|active| active.id.clone())
        } else {
            None
        };
        let sent_at = auxiliary_for.as_ref().map(|_| now());
        let after_step = auxiliary_for
            .as_ref()
            .and_then(|_| data.turns.last().map(|turn| turn.turn.steps.len()));
        let mut queue = data.extras.queue.clone();
        let message = QueuedMessage {
            id: library::new_id()?,
            content,
            options,
            parts,
            bot_speaker,
            auxiliary_for,
            sent_at,
            after_step,
        };
        queue.push(message.clone());
        self.checkpoint(&mut data, "queue_checkpoint", &queue)?;
        data.extras.queue = queue;
        data.revision = next_revision();
        drop(data);
        if let Some(turn_id) = &message.auxiliary_for {
            self.track_correction(turn_id, &message);
        }
        Ok(None)
    }

    pub(super) fn reserve_next(&self) -> Result<Option<watch::Receiver<bool>>, AgentError> {
        self.reserve_next_matching(None)
    }

    fn reserve_next_matching(
        &self,
        expected: Option<&str>,
    ) -> Result<Option<watch::Receiver<bool>>, AgentError> {
        let mut data = self.data.lock().map_err(|_| AgentError::internal())?;
        if data.active.is_some()
            || data.recovery.is_some()
            || data.storage_failed
            || data.compacting
            || data.manual_compaction
        {
            return Ok(None);
        }
        validate_next_queued_executor(&data)?;
        let Some((index, message)) = data
            .extras
            .queue
            .iter()
            .enumerate()
            .find(|(_, message)| message.scheduled())
            .map(|(index, message)| (index, message.clone()))
        else {
            return Ok(None);
        };
        if expected.is_some_and(|expected| message.id != expected) {
            return Ok(None);
        }
        let signal = self.reserve_routed_locked(
            &mut data,
            message.content,
            message.options,
            Some(message.id),
            message.parts,
            message.bot_speaker.map(|bot| (bot, true)),
        )?;
        data.extras.queue.remove(index);
        drop(data);
        self.track_opening();
        Ok(Some(signal))
    }

    fn append_beads_import_follow_up(&self, message: QueuedMessage) -> Result<bool, AgentError> {
        let mut data = self.data.lock().map_err(|_| AgentError::internal())?;
        if self.journal_maintenance.load(Ordering::Acquire) {
            return Err(journal_maintenance::maintenance_error());
        }
        if data.storage_failed {
            return Err(AgentError::storage());
        }
        if data.turns.iter().any(|stored| {
            stored.turn.id == message.id
                || stored
                    .turn
                    .auxiliary_messages
                    .iter()
                    .any(|auxiliary| auxiliary.id == message.id)
        }) || data
            .extras
            .queue
            .iter()
            .any(|queued| queued.id == message.id)
        {
            return Ok(false);
        }
        if data.extras.queue.len() >= 20 {
            return Err(AgentError::new(
                "queue_full",
                "A fila deste grupo está cheia.",
            ));
        }
        let mut queue = data.extras.queue.clone();
        queue.push(message);
        self.checkpoint(&mut data, "queue_checkpoint", &queue)?;
        data.extras.queue = queue;
        data.revision = next_revision();
        Ok(true)
    }

    fn remove_queued(&self, id: &str) -> Result<QueuedMessage, AgentError> {
        let mut data = self.data.lock().map_err(|_| AgentError::internal())?;
        if data.compacting || data.manual_compaction {
            return Err(AgentError::new(
                "compacting",
                "Aguarde a compactação terminar.",
            ));
        }
        let index = data
            .extras
            .queue
            .iter()
            .position(|message| message.id == id && message.scheduled())
            .ok_or_else(|| {
                AgentError::new(
                    "queue_started",
                    "A mensagem já começou a ser enviada ou foi retirada da fila.",
                )
            })?;
        let mut queue = data.extras.queue.clone();
        let removed = queue.remove(index);
        self.checkpoint(&mut data, "queue_checkpoint", &queue)?;
        data.extras.queue = queue;
        data.revision = next_revision();
        Ok(removed)
    }

    fn reorder_queued(&self, ids: &[String]) -> Result<(), AgentError> {
        let mut data = self.data.lock().map_err(|_| AgentError::internal())?;
        if data.compacting || data.manual_compaction {
            return Err(AgentError::new(
                "compacting",
                "Aguarde a compactação terminar.",
            ));
        }
        let scheduled: Vec<_> = data
            .extras
            .queue
            .iter()
            .filter(|message| message.scheduled())
            .cloned()
            .collect();
        let unique: std::collections::HashSet<_> = ids.iter().collect();
        if ids.len() != scheduled.len()
            || unique.len() != ids.len()
            || scheduled
                .iter()
                .any(|message| !unique.contains(&message.id))
        {
            return Err(AgentError::new(
                "queue_changed",
                "A fila mudou enquanto era reordenada. Tente novamente.",
            ));
        }
        let mut by_id: std::collections::HashMap<_, _> = scheduled
            .into_iter()
            .map(|message| (message.id.clone(), message))
            .collect();
        let mut ordered = ids.iter();
        let mut queue = data.extras.queue.clone();
        for message in queue.iter_mut().filter(|message| message.scheduled()) {
            let id = ordered.next().ok_or_else(AgentError::internal)?;
            *message = by_id.remove(id).ok_or_else(AgentError::internal)?;
        }
        self.checkpoint(&mut data, "queue_checkpoint", &queue)?;
        data.extras.queue = queue;
        data.revision = next_revision();
        Ok(())
    }

    pub(super) fn promote_queued(&self, id: &str) -> Result<bool, AgentError> {
        let mut data = self.data.lock().map_err(|_| AgentError::internal())?;
        if data.compacting || data.manual_compaction {
            return Err(AgentError::new(
                "compacting",
                "Aguarde a compactação terminar.",
            ));
        }
        let Some(active) = data.active.as_ref() else {
            return Ok(false);
        };
        if !active.accepts_auxiliary() {
            return Ok(false);
        }
        let turn_id = active.id.clone();
        if turn_id == id {
            return Ok(false);
        }
        let index = data
            .extras
            .queue
            .iter()
            .position(|message| message.id == id && message.scheduled())
            .ok_or_else(|| {
                AgentError::new(
                    "queue_started",
                    "A mensagem já começou a ser enviada ou foi retirada da fila.",
                )
            })?;
        if let Some(destination) = data.extras.queue[index].bot_speaker.as_ref() {
            if !active.accepts_bot_message() || data
                .turns
                .last()
                .and_then(|stored| stored.turn.bot_speaker.as_ref())
                .is_none_or(|active| active.id != destination.id)
            {
                return Ok(false);
            }
        }
        let mut queue = data.extras.queue.clone();
        queue[index].auxiliary_for = Some(turn_id);
        queue[index].sent_at = Some(now());
        queue[index].after_step = Some(data.turns.last().map_or(0, |turn| turn.turn.steps.len()));
        let message = queue[index].clone();
        self.checkpoint(&mut data, "queue_checkpoint", &queue)?;
        data.extras.queue = queue;
        data.revision = next_revision();
        drop(data);
        if let Some(turn_id) = &message.auxiliary_for {
            self.track_correction(turn_id, &message);
        }
        Ok(true)
    }

    fn pending_auxiliary(&self) -> Result<(String, Vec<QueuedMessage>), AgentError> {
        let data = self.data.lock().map_err(|_| AgentError::internal())?;
        if data.storage_failed {
            return Err(AgentError::storage());
        }
        let turn_id = data
            .active
            .as_ref()
            .map(|active| active.id.clone())
            .ok_or_else(AgentError::cancelled)?;
        let messages = data
            .extras
            .queue
            .iter()
            .filter(|message| message.auxiliary_for(&turn_id))
            .cloned()
            .collect();
        Ok((turn_id, messages))
    }

    fn inject_auxiliary(
        &self,
        turn_id: &str,
        rendered: Vec<(String, String, Vec<crate::core::activity::Activity>)>,
    ) -> Result<(), AgentError> {
        if rendered.is_empty() {
            return Ok(());
        }
        let mut data = self.data.lock().map_err(|_| AgentError::internal())?;
        if !data
            .active
            .as_ref()
            .is_some_and(|active| active.id == turn_id && active.accepts_interaction())
        {
            return Err(AgentError::cancelled());
        }
        let available: HashMap<_, _> = data
            .extras
            .queue
            .iter()
            .filter(|message| message.auxiliary_for(turn_id))
            .map(|message| (message.id.as_str(), message))
            .collect();
        let delivered: Vec<_> = rendered
            .into_iter()
            .filter(|(id, _, _)| available.contains_key(id.as_str()))
            .collect();
        if delivered.is_empty() {
            return Ok(());
        }
        let delivered_ids: std::collections::HashSet<_> =
            delivered.iter().map(|(id, _, _)| id.as_str()).collect();
        let mut current = data
            .turns
            .last()
            .filter(|turn| turn.turn.id == turn_id)
            .cloned()
            .ok_or_else(AgentError::internal)?;
        let guidance = if current.turn.bot_speaker.is_some() {
            "Esta mensagem mais recente do usuário foi dirigida a você. Responda primeiro ao que a pessoa perguntou. Ajuste a tarefa ao que ela pediu, preserve o contexto útil e evite repetir ações já concluídas."
        } else {
            "Orientação adicional do usuário recebida enquanto esta execução estava em andamento. Incorpore-a ao trabalho atual sem descartar o contexto nem repetir ações já concluídas:"
        };
        let public_turn_id = current.wire.first()
            .and_then(|item| item["_jarvis_root_turn_id"].as_str())
            .unwrap_or(turn_id)
            .to_owned();
        let mut receipts = vec![];
        for (id, content, activities) in &delivered {
            let mut item = json!({
                "role": "user",
                "_jarvis_auxiliary": true,
                "_jarvis_queue_id": id,
                "content": format!("{guidance}\n{content}"),
            });
            if let Some(message) = available.get(id.as_str()).filter(|message| message.bot_speaker.is_some()) {
                receipt_runtime::tag(&mut item, &receipt_runtime::target(&public_turn_id, reactions::MessageKind::Correction, id));
                receipts.push((*message).clone());
            }
            current.wire.push(item);
            if !activities.is_empty() {
                if current.turn.steps.is_empty() {
                    current.turn.steps.push(Step::default());
                }
                current
                    .turn
                    .steps
                    .last_mut()
                    .unwrap()
                    .core_activities
                    .extend(activities.clone());
            }
        }
        current.turn.auxiliary_messages.extend(
            data.extras
                .queue
                .iter()
                .filter(|message| delivered_ids.contains(message.id.as_str()))
                .cloned(),
        );
        // Persist the turn first. If the following queue checkpoint is interrupted,
        // journal recovery removes entries carrying the same _jarvis_queue_id.
        self.persist_turn(&mut data, &current)?;
        *data.turns.last_mut().ok_or_else(AgentError::internal)? = current;
        let mut queue = data.extras.queue.clone();
        queue.retain(|message| !delivered_ids.contains(message.id.as_str()));
        self.checkpoint(&mut data, "queue_checkpoint", &queue)?;
        data.extras.queue = queue;
        data.revision = next_revision();
        let snapshot = self.snapshot_data(&data);
        data.last_emit = std::time::Instant::now();
        drop(data);
        for message in receipts {
            self.track_correction(&public_turn_id, &message);
        }
        (self.emit)(snapshot);
        Ok(())
    }

    pub(super) fn continue_for_auxiliary(&self) -> Result<bool, AgentError> {
        let mut data = self.data.lock().map_err(|_| AgentError::internal())?;
        let turn_id = data
            .active
            .as_ref()
            .map(|active| active.id.clone())
            .ok_or_else(AgentError::cancelled)?;
        let pending = data
            .extras
            .queue
            .iter()
            .any(|message| message.auxiliary_for(&turn_id));
        if !pending {
            data.active
                .as_mut()
                .ok_or_else(AgentError::cancelled)?
                .close_auxiliary();
        }
        Ok(pending)
    }

    pub(super) fn stop_auxiliary_delivery(&self) -> Result<(), AgentError> {
        let mut data = self.data.lock().map_err(|_| AgentError::internal())?;
        let Some(turn_id) = data.active.as_ref().map(|active| active.id.clone()) else {
            return Ok(());
        };
        if let Some(active) = data.active.as_mut() {
            active.transition(turn_state::TurnPhase::Draining);
        }
        let mut queue = data.extras.queue.clone();
        let root_turn_id = data.turns.last().and_then(|turn| turn.wire.first())
            .and_then(|item| item["_jarvis_root_turn_id"].as_str()).map(str::to_owned);
        let mut unavailable = vec![];
        let mut restored = false;
        for message in &mut queue {
            if message.auxiliary_for(&turn_id) {
                if let (Some(public_turn), Some(speaker)) = (&root_turn_id, &message.bot_speaker) {
                    unavailable.push((receipt_runtime::target(public_turn, reactions::MessageKind::Correction, &message.id), speaker.clone(), message.clone()));
                }
                message.auxiliary_for = None;
                restored = true;
            }
        }
        if restored {
            self.checkpoint(&mut data, "queue_checkpoint", &queue)?;
            data.extras.queue = queue;
            data.revision = next_revision();
        }
        drop(data);
        if let Some(store) = &self.receipts {
            for (target, speaker, message) in unavailable {
                self.track_correction(&target.turn_id, &message);
                store.advance(&[target], &speaker, message_receipts::Stage::Unavailable);
            }
        }
        Ok(())
    }
}

fn has_scheduled_bot(data: &SessionData, speaker: &bot_runtime::Speaker) -> bool {
    data.extras.queue.iter().any(|message| {
        message.scheduled() && message.bot_speaker.as_ref().is_some_and(|bot| bot.id == speaker.id)
    })
}

fn append_worker_direction(turn: &mut StoredTurn, mut message: QueuedMessage) {
    message.auxiliary_for = Some(turn.turn.id.clone());
    message.after_step = Some(turn.turn.steps.len());
    turn.wire.push(json!({
        "role":"user","_jarvis_runtime":true,"_jarvis_bot_handoff":true,
        "content":format!("The user addressed a different group member. This is a receipt for the coordinator. Let the addressed member respond: {}",
            json!({"to":message.bot_speaker,"messageId":message.id,"preview":message.content.chars().take(160).collect::<String>()}))
    }));
    turn.turn.auxiliary_messages.push(message);
}

pub(super) async fn inject_pending_auxiliary(
    session: &Session,
    home: &std::path::Path,
) -> Result<(), AgentError> {
    let (turn_id, messages) = session.pending_auxiliary()?;
    let mut rendered = Vec::with_capacity(messages.len());
    for message in messages {
        let (content, activities) =
            skill_input::render(home, &session.root, &message.content, &message.parts).await?;
        rendered.push((message.id, content, activities));
    }
    session.inject_auxiliary(&turn_id, rendered)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovedMessage {
    message: QueuedMessage,
    snapshot: ChatSnapshot,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedDelivery {
    delivered: bool,
    snapshot: ChatSnapshot,
}

pub(crate) async fn queue_beads_import_follow_up(
    app: &tauri::AppHandle,
    state: &AppState,
    home: &Path,
    project_id: &str,
    message_id: &str,
    content: &str,
    resuming: bool,
) -> Result<(), AgentError> {
    let app_for_lookup = app.clone();
    let state_for_lookup = state.clone();
    let home_for_lookup = home.to_owned();
    let project = project_id.to_owned();
    let (conversation, speaker, choice) = tauri::async_runtime::spawn_blocking(move || {
        let conversation = state_for_lookup.with_connection(&home_for_lookup, |db| {
            crate::bots::open_conversation(
                db,
                &home_for_lookup,
                crate::bots::BotChatTarget::Group(project),
            )
        })?;
        let route = state_for_lookup.with_connection(&home_for_lookup, |db| {
            crate::bots::conversation_route(db, &conversation)
        })?;
        let Some(crate::bots::ConversationRoute::Group {
            admin_bot_id,
            members,
        }) = route
        else {
            return Err(AgentError::storage());
        };
        let admin = bot_runtime::member(&members, &admin_bot_id)?;
        Ok::<_, AgentError>((
            conversation,
            bot_runtime::Speaker::from(admin),
            bot_model::resolve(admin, Some(&app_for_lookup)).ok(),
        ))
    })
    .await
    .map_err(|_| AgentError::internal())??;
    let agent = app.state::<AgentState>();
    let oauth = app.state::<OpenAiCodexState>().inner().clone();
    let persistence = app.state::<AppState>();
    let session = agent
        .runtime_session(app, &persistence, &conversation)
        .await?;
    if resuming
        && agent
            .histories
            .has_group_user_message(&session.journal, message_id)?
    {
        return Ok(());
    }
    let fallback = workflow::settings::ModelChoice {
        executor: crate::claude::Executor::Jarvis,
        account: String::new(),
        model: String::new(),
        reasoning: None,
        service_tier: None,
        fallback: None,
    };
    let mut options = TurnOptions::auxiliary_text(choice.as_ref().unwrap_or(&fallback));
    options.workflow = Some(workflow::Flow::Standard);
    let new = session.append_beads_import_follow_up(QueuedMessage {
        id: message_id.into(),
        content: content.into(),
        options,
        parts: Vec::new(),
        bot_speaker: Some(speaker),
        auxiliary_for: None,
        sent_at: None,
        after_step: None,
    })?;
    if new {
        if let Ok(snapshot) = session.snapshot() {
            (session.emit)(snapshot);
        }
        let _ = app.emit("library:changed", ());
    }
    // Leave older requests and paused work alone. With no usable model, the
    // scheduled turn remains in the group and can run after configuration.
    if !new
        || !choice
            .as_ref()
            .is_some_and(|model| bot_model::validate_for_turn(state, &oauth, home, model).is_ok())
        || app
            .state::<crate::core::CoreState>()
            .require_ready(home)
            .is_err()
    {
        return Ok(());
    }
    let Ok(activity) = crate::updater::begin_activity(app) else {
        return Ok(());
    };
    let Ok(admission) = agent.begin_turn() else {
        return Ok(());
    };
    let Ok(Some(signal)) = session.reserve_next_matching(Some(message_id)) else {
        return Ok(());
    };
    if let Ok(snapshot) = session.snapshot() {
        (session.emit)(snapshot);
    }
    spawn_run(
        session,
        state.clone(),
        oauth,
        app.state::<crate::mcp::McpState>().inner().clone(),
        home.to_owned(),
        app.clone(),
        RunControl {
            signal,
            activity,
            admission,
            workflow_recovery: None,
        },
    );
    Ok(())
}

#[tauri::command]
pub async fn remove_queued_message(
    app: tauri::AppHandle,
    persistence: tauri::State<'_, AppState>,
    agent: tauri::State<'_, AgentState>,
    conversation_id: String,
    message_id: String,
) -> Result<RemovedMessage, AgentError> {
    let session = agent
        .runtime_session(&app, &persistence, &conversation_id)
        .await?;
    let message = session.remove_queued(&message_id)?;
    let snapshot = session.snapshot()?;
    (session.emit)(snapshot.clone());
    agent.release_idle(&session);
    Ok(RemovedMessage { message, snapshot })
}

#[tauri::command]
pub async fn delete_queued_message(
    app: tauri::AppHandle,
    persistence: tauri::State<'_, AppState>,
    agent: tauri::State<'_, AgentState>,
    conversation_id: String,
    message_id: String,
) -> Result<ChatSnapshot, AgentError> {
    let session = agent
        .runtime_session(&app, &persistence, &conversation_id)
        .await?;
    session.remove_queued(&message_id)?;
    let snapshot = session.snapshot()?;
    (session.emit)(snapshot.clone());
    agent.release_idle(&session);
    Ok(snapshot)
}

#[tauri::command]
pub async fn reorder_queued_messages(
    app: tauri::AppHandle,
    persistence: tauri::State<'_, AppState>,
    agent: tauri::State<'_, AgentState>,
    conversation_id: String,
    message_ids: Vec<String>,
) -> Result<ChatSnapshot, AgentError> {
    let session = agent
        .runtime_session(&app, &persistence, &conversation_id)
        .await?;
    session.reorder_queued(&message_ids)?;
    let snapshot = session.snapshot()?;
    (session.emit)(snapshot.clone());
    agent.release_idle(&session);
    Ok(snapshot)
}

#[tauri::command]
pub async fn send_queued_message_now(
    app: tauri::AppHandle,
    persistence: tauri::State<'_, AppState>,
    agent: tauri::State<'_, AgentState>,
    conversation_id: String,
    message_id: String,
) -> Result<QueuedDelivery, AgentError> {
    let session = agent
        .runtime_session(&app, &persistence, &conversation_id)
        .await?;
    let delivered = session.promote_queued(&message_id)?;
    if delivered {
        workflow::wake_group_inbox(&agent.workflows, &session);
    }
    if let Ok(home) = app.path().home_dir() {
        learning::capture::schedule(
            &app,
            &session,
            &persistence,
            &app.state::<OpenAiCodexState>(),
            &home,
        );
    }
    let snapshot = session.snapshot()?;
    (session.emit)(snapshot.clone());
    agent.release_idle(&session);
    Ok(QueuedDelivery {
        delivered,
        snapshot,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tests::Fixture;
    use std::fs;

    #[tokio::test]
    async fn bot_receipt_uses_the_visible_turn_and_queue_identity_at_the_right_boundary() {
        let fixture = Fixture::new();
        let session = crate::agent::tests::session(&fixture);
        let bot = bot_runtime::Speaker { id: "bot".into(), name: "Bot".into() };
        session.submit_bot_message("Open".into(), tests_options(), vec![], bot.clone(), false).unwrap();
        let opening_id = session.snapshot().unwrap().active_turn_id.unwrap();
        let current = session.data.lock().unwrap().turns[0].clone();
        assert_eq!(receipt_runtime::targets(&current.wire[0])[0].message_id, opening_id);

        session.transition(turn_state::TurnPhase::WaitingForUser).unwrap();
        assert!(session.enqueue_bot_correction(&bot, "Waiting for a decision", &[]).unwrap().is_none());
        session.transition(turn_state::TurnPhase::Sampling).unwrap();
        let instant = session.enqueue_bot_correction(&bot, "Safe live input", &[]).unwrap().unwrap();
        inject_pending_auxiliary(&session, &fixture.root).await.unwrap();
        let (saved, _) = journal::read_only(&session.journal).unwrap();
        let targets = receipt_runtime::targets(saved[0].wire.last().unwrap());
        assert_eq!(targets[0].turn_id, opening_id);
        assert_eq!(targets[0].message_id, instant.id);
        assert!(matches!(targets[0].kind, reactions::MessageKind::Correction));

        assert!(session.submit_bot_message("Queued input".into(), tests_options(), vec![], bot.clone(), false).unwrap().is_none());
        let queued_id = session.snapshot().unwrap().queued_messages[0].id.clone();
        assert!(session.enqueue_bot_correction(&bot, "An instant send cannot overtake", &[]).unwrap().is_none());
        finish(&session, Ok(()));
        session.reserve_next().unwrap().unwrap();
        let (saved, _) = journal::read_only(&session.journal).unwrap();
        let target = receipt_runtime::targets(&saved[1].wire[0]).pop().unwrap();
        assert_eq!(target.turn_id, queued_id);
        assert!(matches!(target.kind, reactions::MessageKind::User));
    }

    #[test]
    fn beads_import_follow_up_is_queued_once_behind_earlier_requests() {
        let fixture = Fixture::new();
        let session = crate::agent::tests::session(&fixture);
        let scheduled = |id: &str, content: &str| QueuedMessage {
            id: id.into(),
            content: content.into(),
            options: tests_options(),
            parts: Vec::new(),
            bot_speaker: None,
            auxiliary_for: None,
            sent_at: None,
            after_step: None,
        };
        let earlier = "a123456789abcdef0123456789abcdef";
        let follow_up = "b123456789abcdef0123456789abcdef";
        assert!(session
            .append_beads_import_follow_up(scheduled(earlier, "Earlier request"))
            .unwrap());
        assert!(session
            .append_beads_import_follow_up(scheduled(follow_up, "Review project rules"))
            .unwrap());
        assert!(!session
            .append_beads_import_follow_up(scheduled(follow_up, "Review project rules"))
            .unwrap());
        assert!(session
            .reserve_next_matching(Some(follow_up))
            .unwrap()
            .is_none());
        assert!(session.reserve_next().unwrap().is_some());
        assert!(session
            .reserve_next_matching(Some(follow_up))
            .unwrap()
            .is_none());
        finish(&session, Ok(()));
        assert!(session
            .reserve_next_matching(Some(follow_up))
            .unwrap()
            .is_some());
        assert!(!session
            .append_beads_import_follow_up(scheduled(follow_up, "Review project rules"))
            .unwrap());
        let snapshot = session.snapshot().unwrap();
        assert_eq!(snapshot.turns.last().unwrap().id, follow_up);
        assert!(snapshot.queued_messages.is_empty());
    }

    #[test]
    fn live_admission_does_not_resume_or_enqueue_an_old_request() {
        let fixture = Fixture::new();
        let session = crate::agent::tests::session(&fixture);
        session
            .reserve("Teste? antigo".into(), tests_options())
            .unwrap();
        assert_eq!(
            session
                .submit_live_message("Novo pedido de ícones".into(), tests_options(), vec![])
                .unwrap_err()
                .code,
            "already_running"
        );
        assert!(session.snapshot().unwrap().queued_messages.is_empty());
        finish(&session, Err(AgentError::new("provider_limit", "Limite")));
        let old_turn = session.snapshot().unwrap().turns[0].id.clone();
        session.data.lock().unwrap().recovery = Some(old_turn.clone());
        let _signal = session
            .submit_live_message("Novo pedido de ícones".into(), tests_options(), vec![])
            .unwrap();
        let snapshot = session.snapshot().unwrap();
        assert_eq!(snapshot.history.total, 2);
        let data = session.data.lock().unwrap();
        assert_eq!(data.turns[0].turn.id, old_turn);
        assert_eq!(data.turns[0].turn.user, "Teste? antigo");
        assert_eq!(data.turns[0].turn.status, TurnStatus::Error);
        drop(data);
        assert_eq!(snapshot.turns.last().unwrap().user, "Novo pedido de ícones");
        assert!(snapshot.queued_messages.is_empty());
        assert!(session.data.lock().unwrap().recovery.is_none());
    }

    #[test]
    fn live_admission_preserves_selected_model_and_designer_while_another_turn_runs() {
        let fixture = Fixture::new();
        let session = crate::agent::tests::session(&fixture);
        session
            .reserve("Existing request".into(), tests_options())
            .unwrap();
        let mut options = tests_options();
        options.account = "another-provider".into();
        options.model = "selected-live-model".into();
        options.approval_mode = ApprovalMode::Yolo;
        options.workflow = Some(workflow::Flow::Designer);
        options.reasoning = Some("high".into());
        session
            .submit_explicit_message("Live alteration".into(), options.clone(), vec![])
            .unwrap();
        let snapshot = session.snapshot().unwrap();
        assert_eq!(snapshot.turns.last().unwrap().user, "Existing request");
        assert_eq!(snapshot.queued_messages[0].content, "Live alteration");
        assert_eq!(
            serde_json::to_value(&snapshot.queued_messages[0].options).unwrap(),
            serde_json::to_value(options).unwrap()
        );
    }

    #[test]
    fn resuming_a_live_action_queued_after_failure_delivers_it_only_once() {
        let fixture = Fixture::new();
        let session = crate::agent::tests::session(&fixture);
        let content = "Impeccable Live · ação action-1";
        session
            .reserve("Previous request".into(), tests_options())
            .unwrap();
        session.submit(content.into(), tests_options()).unwrap();
        let queued = session.snapshot().unwrap().queued_messages[0].clone();
        finish(
            &session,
            Err(AgentError::new("provider_limit", "Limit reached")),
        );
        assert_eq!(session.snapshot().unwrap().queued_messages[0].id, queued.id);
        assert!(session.reserve_next().unwrap().is_some());
        let snapshot = session.snapshot().unwrap();
        assert!(snapshot.queued_messages.is_empty());
        assert_eq!(snapshot.turns.last().unwrap().user, content);
        assert_eq!(
            serde_json::to_value(&snapshot.turns.last().unwrap().options).unwrap(),
            serde_json::to_value(&queued.options).unwrap()
        );
        finish(&session, Ok(()));
        assert!(session.reserve_next().unwrap().is_none());
        assert_eq!(
            session
                .snapshot()
                .unwrap()
                .turns
                .iter()
                .filter(|turn| turn.user == content)
                .count(),
            1
        );
        assert!(journal::load_all(&session.journal)
            .unwrap()
            .1
            .queue
            .is_empty());
    }

    #[test]
    fn editing_queued_text_is_atomic_durable_and_preserves_identity_options_and_resources() {
        let fixture = Fixture::new();
        let session = crate::agent::tests::session(&fixture);
        let signal = session
            .reserve("Active request".into(), tests_options())
            .unwrap();
        let attachment = attachments::Attachment {
            id: "attached".into(),
            conversation_id: "conversation".into(),
            name: "example.png".into(),
            mime: "image/png".into(),
            size: 10,
            kind: "image".into(),
        };
        session
            .submit_message(
                "/review Original request".into(),
                tests_options(),
                vec![
                    skill_input::MessagePart::Skill {
                        id: "skill".into(),
                        name: "review".into(),
                    },
                    skill_input::MessagePart::Text {
                        text: " Original request".into(),
                    },
                    skill_input::MessagePart::Attachment {
                        attachment: attachment.clone(),
                    },
                ],
            )
            .unwrap();
        session
            .submit("Next request".into(), tests_options())
            .unwrap();
        let original = session.snapshot().unwrap().queued_messages;
        session
            .edit_queued(&original[0].id, "/review Revised request".into())
            .unwrap();
        let updated = session.snapshot().unwrap().queued_messages;
        assert_eq!(updated[0].id, original[0].id);
        assert_eq!(updated[1].id, original[1].id);
        assert_eq!(updated[0].content, "/review Revised request");
        assert_eq!(
            serde_json::to_value(&updated[0].options).unwrap(),
            serde_json::to_value(&original[0].options).unwrap()
        );
        assert!(updated[0].parts.iter().any(|part| matches!(part, skill_input::MessagePart::Attachment { attachment: current } if current == &attachment)));
        assert!(updated[0].parts.iter().any(|part| matches!(part, skill_input::MessagePart::Skill { id, name } if id == "skill" && name == "review")));
        assert!(!serde_json::to_string(&updated[0].parts)
            .unwrap()
            .contains("Original request"));
        assert_eq!(
            journal::load_all(&session.journal).unwrap().1.queue[0].content,
            "/review Revised request"
        );
        assert!(!*signal.borrow());
        let stored = fs::read(&session.journal).unwrap();
        assert_eq!(
            session
                .edit_queued(&original[0].id, " ".into())
                .unwrap_err()
                .code,
            "invalid_message"
        );
        assert_eq!(
            session
                .edit_queued("missing", "Revised".into())
                .unwrap_err()
                .code,
            "queue_started"
        );
        assert_eq!(fs::read(&session.journal).unwrap(), stored);
        assert!(session.promote_queued(&original[0].id).unwrap());
        assert_eq!(
            session
                .edit_queued(&original[0].id, "Too late".into())
                .unwrap_err()
                .code,
            "queue_started"
        );
    }

    #[test]
    fn retired_executor_queue_can_be_opened_and_retrieved_without_starting_or_losing_it() {
        let fixture = Fixture::new();
        let session = crate::agent::tests::session(&fixture);
        let mut old_options = serde_json::to_value(tests_options()).unwrap();
        old_options["executor"] = json!("agy");
        old_options["account"] = json!("");
        old_options["model"] = json!("gemini-3-pro");
        let old_queue = json!([{
            "id":"queued-before-removal","content":"Continue de onde parou","options":old_options
        }]);
        journal::append_event(&session.journal, "queue_checkpoint", &old_queue).unwrap();
        let (_, extras) = journal::load_all(&session.journal).unwrap();
        assert_eq!(
            extras.queue[0].options.executor,
            crate::claude::Executor::Unavailable
        );
        session.data.lock().unwrap().extras = extras;
        let before = fs::read(&session.journal).unwrap();
        let error = session
            .submit("Novo pedido com modelo suportado".into(), tests_options())
            .unwrap_err();
        assert_eq!(error.code, "unsupported_executor");
        assert!(error.message.contains("Retire-a da fila para editar"));
        assert_eq!(fs::read(&session.journal).unwrap(), before);
        assert_eq!(session.snapshot().unwrap().queued_messages.len(), 1);
        assert_eq!(
            session.reserve_next().unwrap_err().code,
            "unsupported_executor"
        );
        assert_eq!(fs::read(&session.journal).unwrap(), before);
        assert!(session.snapshot().unwrap().turns.is_empty());
        assert_eq!(
            session.snapshot().unwrap().queued_messages[0].id,
            "queued-before-removal"
        );
        assert_eq!(
            journal::load_all(&session.journal).unwrap().1.queue.len(),
            1
        );
        let retrieved = session.remove_queued("queued-before-removal").unwrap();
        assert_eq!(retrieved.content, "Continue de onde parou");
        assert_eq!(retrieved.options.model, "gemini-3-pro");
        assert!(journal::load_all(&session.journal)
            .unwrap()
            .1
            .queue
            .is_empty());
        assert!(session
            .submit("Novo pedido com modelo suportado".into(), tests_options())
            .unwrap()
            .is_some());
        let snapshot = session.snapshot().unwrap();
        assert_eq!(snapshot.turns.len(), 1);
        assert_eq!(snapshot.turns[0].user, "Novo pedido com modelo suportado");
        assert_eq!(
            snapshot.turns[0].options.executor,
            crate::claude::Executor::Jarvis
        );
    }

    #[test]
    fn queued_messages_keep_order_options_and_cannot_be_removed_after_reservation() {
        let fixture = Fixture::new();
        let session = crate::agent::tests::session(&fixture);
        let options = tests_options();
        session.reserve("first".into(), options.clone()).unwrap();
        let mut other = options.clone();
        other.model = "ignored-change".into();
        assert!(session.submit("second".into(), other).unwrap().is_none());
        session.submit("third".into(), options).unwrap();
        let queued = session.snapshot().unwrap().queued_messages;
        assert_eq!(queued[0].options.model, "model");
        assert_eq!(queued[0].options.approval_mode, ApprovalMode::Yolo);
        assert_eq!(
            session.remove_queued(&queued[1].id).unwrap().content,
            "third"
        );
        finish(&session, Ok(()));
        assert!(session.reserve_next().unwrap().is_some());
        assert!(session.remove_queued(&queued[0].id).is_err());
        let (turns, extras) = journal::load_all(&session.journal).unwrap();
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[1].turn.user, "second");
        assert_eq!(turns[1].turn.options.approval_mode, ApprovalMode::Yolo);
        assert!(extras.queue.is_empty());
    }

    fn tests_options() -> TurnOptions {
        TurnOptions {
            executor: crate::claude::Executor::Jarvis,
            account: "test".into(),
            model: "model".into(),
            reasoning: None,
            service_tier: None,
            mode: Mode::Build,
            workflow: None,
            custom_workflow_id: None,
            custom_agent_id: None,
            approval_mode: ApprovalMode::Manual,
            manual_validation: false,
            automatic_publication: None,
            model_selection: None,
        }
    }

    #[test]
    fn legacy_manual_queue_resumes_automatically_without_rewriting_past_turns() {
        let fixture = Fixture::new();
        let session = crate::agent::tests::session(&fixture);
        session.reserve("historic".into(), tests_options()).unwrap();
        finish(&session, Ok(()));
        {
            let mut data = session.data.lock().unwrap();
            data.turns[0].turn.options.approval_mode = ApprovalMode::Manual;
            journal::append(&session.journal, &data.turns[0]).unwrap();
            let queue = vec![QueuedMessage {
                id: library::new_id().unwrap(),
                content: "resume".into(),
                options: tests_options(),
                parts: vec![],
                bot_speaker: None,
                auxiliary_for: None,
                sent_at: None,
                after_step: None,
            }];
            session
                .checkpoint(&mut data, "queue_checkpoint", &queue)
                .unwrap();
            data.extras.queue = queue;
        }
        assert!(session.reserve_next().unwrap().is_some());
        let (turns, _) = journal::load_all(&session.journal).unwrap();
        assert_eq!(turns[0].turn.options.approval_mode, ApprovalMode::Manual);
        assert_eq!(turns[1].turn.options.approval_mode, ApprovalMode::Yolo);
    }

    #[test]
    fn cancellation_keeps_queue_durable_and_removal_survives_restart() {
        let fixture = Fixture::new();
        let session = crate::agent::tests::session(&fixture);
        session.reserve("first".into(), tests_options()).unwrap();
        session.submit("second".into(), tests_options()).unwrap();
        session.submit("third".into(), tests_options()).unwrap();
        finish(&session, Err(AgentError::cancelled()));
        let (turns, extras) = journal::load_all(&session.journal).unwrap();
        assert_eq!(
            extras
                .queue
                .iter()
                .map(|message| message.content.as_str())
                .collect::<Vec<_>>(),
            ["second", "third"]
        );
        {
            let mut data = session.data.lock().unwrap();
            data.turns = turns;
            data.extras = extras;
        }
        let queued = session.snapshot().unwrap().queued_messages;
        assert_eq!(
            session.remove_queued(&queued[0].id).unwrap().content,
            "second"
        );
        assert_eq!(
            journal::load_all(&session.journal).unwrap().1.queue[0].content,
            "third"
        );
        assert!(session.snapshot().unwrap().active_turn_id.is_none());
    }

    #[tokio::test]
    async fn queued_messages_reorder_and_promote_without_interrupting_the_active_turn() {
        let fixture = Fixture::new();
        let session = crate::agent::tests::session(&fixture);
        let signal = session.reserve("first".into(), tests_options()).unwrap();
        session
            .update(true, |data| {
                data.turns
                    .last_mut()
                    .unwrap()
                    .turn
                    .steps
                    .push(Step::default());
            })
            .unwrap();
        session.submit("second".into(), tests_options()).unwrap();
        session
            .submit_message(
                "third".into(),
                tests_options(),
                vec![skill_input::MessagePart::Text {
                    text: "third".into(),
                }],
            )
            .unwrap();
        let queued = session.snapshot().unwrap().queued_messages;
        let second = queued[0].id.clone();
        let third = queued[1].id.clone();

        session
            .reorder_queued(&[third.clone(), second.clone()])
            .unwrap();
        assert_eq!(
            session
                .snapshot()
                .unwrap()
                .queued_messages
                .iter()
                .map(|message| message.content.as_str())
                .collect::<Vec<_>>(),
            ["third", "second"]
        );

        assert!(session.promote_queued(&third).unwrap());
        assert!(!*signal.borrow());
        let visible = session.snapshot().unwrap().turns[0]
            .auxiliary_messages
            .clone();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].id, third);
        assert_eq!(visible[0].content, "third");
        assert_eq!(visible[0].parts.len(), 1);
        assert_eq!(visible[0].after_step, Some(1));
        assert!(visible[0].sent_at.is_some());
        assert_eq!(
            session
                .snapshot()
                .unwrap()
                .queued_messages
                .iter()
                .map(|message| message.content.as_str())
                .collect::<Vec<_>>(),
            ["second"]
        );
        inject_pending_auxiliary(&session, &fixture.root)
            .await
            .unwrap();
        let (turns, extras) = journal::load_all(&session.journal).unwrap();
        assert_eq!(
            serde_json::to_value(&turns[0].turn.auxiliary_messages).unwrap(),
            serde_json::to_value(&visible).unwrap()
        );
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].turn.user, "first");
        inject_pending_auxiliary(&session, &fixture.root)
            .await
            .unwrap();
        assert_eq!(
            session.snapshot().unwrap().turns[0]
                .auxiliary_messages
                .len(),
            1
        );
        let guidance = turns[0]
            .wire
            .iter()
            .find(|message| message["_jarvis_queue_id"] == third)
            .unwrap();
        assert!(guidance["content"].as_str().unwrap().contains("third"));
        assert_eq!(extras.queue.len(), 1);
        assert_eq!(extras.queue[0].id, second);

        assert!(!session.continue_for_auxiliary().unwrap());
        assert!(!session.promote_queued(&second).unwrap());
        assert_eq!(session.snapshot().unwrap().queued_messages.len(), 1);
    }

    #[test]
    fn failed_turn_restores_undelivered_auxiliary_message_to_the_queue() {
        let fixture = Fixture::new();
        let session = crate::agent::tests::session(&fixture);
        session.reserve("first".into(), tests_options()).unwrap();
        session.submit("guidance".into(), tests_options()).unwrap();
        let id = session.snapshot().unwrap().queued_messages[0].id.clone();
        assert!(session.promote_queued(&id).unwrap());
        assert!(session.snapshot().unwrap().queued_messages.is_empty());
        assert_eq!(
            session.snapshot().unwrap().turns[0]
                .auxiliary_messages
                .len(),
            1
        );

        finish(&session, Err(AgentError::cancelled()));

        let queued = session.snapshot().unwrap().queued_messages;
        assert!(session.snapshot().unwrap().turns[0]
            .auxiliary_messages
            .is_empty());
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].content, "guidance");
        assert!(queued[0].auxiliary_for.is_none());
        let (_, extras) = journal::load_all(&session.journal).unwrap();
        assert_eq!(extras.queue.len(), 1);
        assert!(extras.queue[0].auxiliary_for.is_none());
    }

    #[test]
    fn journal_recovery_deduplicates_an_auxiliary_persisted_before_its_queue_checkpoint() {
        let fixture = Fixture::new();
        let session = crate::agent::tests::session(&fixture);
        session.reserve("first".into(), tests_options()).unwrap();
        session.submit("guidance".into(), tests_options()).unwrap();
        let id = session.snapshot().unwrap().queued_messages[0].id.clone();
        session
            .update(true, |data| {
                data.turns.last_mut().unwrap().wire.push(json!({
                    "role": "user",
                    "content": "guidance",
                    "_jarvis_auxiliary": true,
                    "_jarvis_queue_id": id,
                }));
            })
            .unwrap();

        let (_, extras) = journal::load_all(&session.journal).unwrap();
        assert!(extras.queue.is_empty());
    }

    #[test]
    fn delete_and_reorder_reject_stale_queue_identifiers() {
        let fixture = Fixture::new();
        let session = crate::agent::tests::session(&fixture);
        session.reserve("first".into(), tests_options()).unwrap();
        session.submit("second".into(), tests_options()).unwrap();
        session.submit("third".into(), tests_options()).unwrap();
        let queued = session.snapshot().unwrap().queued_messages;
        assert_eq!(
            session
                .reorder_queued(&[queued[0].id.clone(), "missing".into()])
                .unwrap_err()
                .code,
            "queue_changed"
        );
        assert_eq!(
            session.remove_queued(&queued[0].id).unwrap().content,
            "second"
        );
        assert_eq!(session.snapshot().unwrap().queued_messages.len(), 1);
    }

    #[test]
    fn concurrent_submissions_start_exactly_one_turn_and_enforce_queue_bound() {
        let fixture = Fixture::new();
        let session = crate::agent::tests::session(&fixture);
        let starts: Vec<_> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|index| {
                    let session = &session;
                    scope.spawn(move || {
                        session
                            .submit(format!("message {index}"), tests_options())
                            .unwrap()
                            .is_some()
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect()
        });
        assert_eq!(starts.iter().filter(|started| **started).count(), 1);
        for _ in 7..20 {
            session.submit("queued".into(), tests_options()).unwrap();
        }
        assert_eq!(
            session
                .submit("overflow".into(), tests_options())
                .unwrap_err()
                .code,
            "queue_full"
        );
        assert_eq!(session.snapshot().unwrap().queued_messages.len(), 20);
    }
}
