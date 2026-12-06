use super::{
    compaction::{Checkpoint, CompactionEvent, CompletedCompaction},
    diffs::FileRevision,
    queue::QueuedMessage,
    AgentError, StoredTurn, TurnStatus,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, RwLock, Weak},
    time::SystemTime,
};

const MAX_RECORD: usize = 10 * 1024 * 1024;
// Leave room for base64 and the envelope within the physical record limit.
const CHUNK_BYTES: usize = MAX_RECORD / 2;
const FINGERPRINT_WINDOW: u64 = 4 * 1024;

/// Keep raw samples intact during replay: legacy deltas contain absolute durations.
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub(super) struct QueueTimeCorrection(u64);

impl QueueTimeCorrection {
    pub(super) fn observe(&mut self, stored: &StoredTurn) {
        self.0 = self.0.max(stored.excluded_queue_ms);
        let turn = &stored.turn;
        if stored.excluded_queue_ms == 0
            && turn.steps.is_empty()
            && turn.active_since.is_none()
            && turn.status == TurnStatus::Error
            && turn.error.as_ref().is_some_and(|error| {
                error.code == "workflow_error"
                    && error.message == "Uma dependência não foi concluída com sucesso."
            })
        {
            // Admission failed before execution. Later attempts inherited this wait.
            self.0 = self.0.max(turn.duration_ms);
        }
    }

    pub(super) fn duration_ms(self, stored: &StoredTurn) -> u64 {
        stored
            .turn
            .duration_ms
            .saturating_sub(self.0.saturating_sub(stored.excluded_queue_ms))
    }

    pub(super) fn apply(self, stored: &mut StoredTurn) {
        stored.turn.duration_ms = self.duration_ms(stored);
        stored.excluded_queue_ms = stored.excluded_queue_ms.max(self.0);
    }
}

#[cfg(not(test))]
const VACUUM_MIN_BYTES: u64 = 16 * 1024 * 1024;
#[cfg(test)]
const VACUUM_MIN_BYTES: u64 = 64 * 1024;
const VACUUM_MIN_RECOVERABLE_BYTES: u64 = VACUUM_MIN_BYTES / 4;
const VACUUM_MIN_AMPLIFICATION_BPS: u64 = 150;
const VACUUM_MIN_STALE_RECORDS: usize = 128;
pub(super) const UNKNOWN_TOOL_OUTPUT: &str =
    "Execução interrompida; resultado desconhecido. Verifique o estado atual antes de repetir a operação.";
#[cfg(test)]
static FAIL_VACUUM_PATH: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
#[cfg(test)]
static FAIL_APPEND_PATH: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub r#type: String,
    pub version: u8,
    pub data: serde_json::Value,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordChunk {
    index: usize,
    count: usize,
    digest: [u8; 32],
    payload: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PrefixFingerprint {
    pub length: u64,
    pub digest: [u8; 32],
}

pub(super) struct ScanSnapshot {
    pub end: u64,
    pub file_length: u64,
    pub modified: Option<SystemTime>,
    pub fingerprint: PrefixFingerprint,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum DeltaPathPart {
    Key(String),
    Index(usize),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(super) enum DeltaOperation {
    Set {
        path: Vec<DeltaPathPart>,
        value: Value,
    },
    Remove {
        path: Vec<DeltaPathPart>,
    },
    Append {
        path: Vec<DeltaPathPart>,
        values: Vec<Value>,
    },
    Truncate {
        path: Vec<DeltaPathPart>,
        len: usize,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct TurnDelta {
    pub turn_id: String,
    pub operations: Vec<DeltaOperation>,
}

#[derive(Default)]
pub(super) struct Extras {
    pub queue: Vec<QueuedMessage>,
    pub context: Option<Checkpoint>,
    pub compactions: Vec<CompactionEvent>,
    pub files: std::collections::BTreeMap<String, FileRevision>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Analysis {
    pub bytes: u64,
    pub live_bytes: u64,
    pub recoverable_bytes: u64,
    pub records: usize,
    pub obsolete_records: usize,
    pub repeated_revisions: usize,
    pub delta_records: usize,
    pub amplification_bps: u64,
    pub compactable: bool,
}

#[derive(Default)]
struct ReplayStats {
    valid_end: u64,
    file_bytes: u64,
    records: usize,
    repeated_revisions: usize,
    delta_records: usize,
}

fn journal_lock(path: &Path) -> Result<Arc<RwLock<()>>, AgentError> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Weak<RwLock<()>>>>> = OnceLock::new();
    let locks = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut locks = locks.lock().map_err(|_| AgentError::internal())?;
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(path).and_then(Weak::upgrade) {
        return Ok(lock);
    }
    let lock = Arc::new(RwLock::new(()));
    locks.insert(path.to_path_buf(), Arc::downgrade(&lock));
    Ok(lock)
}

fn open(path: &Path, write: bool) -> Result<File, AgentError> {
    let mut options = OpenOptions::new();
    options.read(true).write(write).append(write);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path).map_err(|_| AgentError::storage())?;
    let meta = file.metadata().map_err(|_| AgentError::storage())?;
    if !meta.is_file() {
        return Err(AgentError::storage());
    }
    Ok(file)
}

#[cfg(not(windows))]
fn recover_swap(_path: &Path) -> Result<(), AgentError> {
    Ok(())
}

#[cfg(windows)]
fn recover_swap(path: &Path) -> Result<(), AgentError> {
    let backup = path.with_extension("vacuum-backup");
    match (path.exists(), backup.exists()) {
        (false, true) => fs::rename(&backup, path).map_err(|_| AgentError::storage()),
        (true, true) => fs::remove_file(backup).map_err(|_| AgentError::storage()),
        _ => Ok(()),
    }
}

fn preserve_and_truncate_unlocked(path: &Path, valid_end: u64) -> Result<(), AgentError> {
    let backup = path.with_extension(format!("recovery-{}.jsonl", crate::library::new_id()?));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut copy = options.open(&backup).map_err(|_| AgentError::storage())?;
    std::io::copy(&mut open(path, false)?, &mut copy)
        .and_then(|_| copy.sync_all())
        .map_err(|_| AgentError::storage())?;
    #[cfg(unix)]
    File::open(path.parent().ok_or_else(AgentError::storage)?)
        .and_then(|directory| directory.sync_all())
        .map_err(|_| AgentError::storage())?;
    // Truncation needs a write handle that is NOT in append mode: on Windows
    // SetEndOfFile is denied (ACCESS_DENIED) on an append-only handle.
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path).map_err(|_| AgentError::storage())?;
    file.set_len(valid_end)
        .and_then(|()| file.sync_all())
        .map_err(|_| AgentError::storage())
}

pub(super) fn repair_incomplete_tail(path: &Path, known_valid_end: u64) -> Result<(), AgentError> {
    let lock = journal_lock(path)?;
    let _guard = lock.write().map_err(|_| AgentError::internal())?;
    recover_swap(path)?;
    let file_bytes = open(path, false)?
        .metadata()
        .map_err(|_| AgentError::storage())?
        .len();
    if file_bytes < known_valid_end {
        return Err(AgentError::storage());
    }
    let valid_end = scan_unlocked(path, known_valid_end, |_, _, _| Ok(()))?;
    if valid_end < file_bytes {
        preserve_and_truncate_unlocked(path, valid_end)?;
    }
    Ok(())
}

// Only the owning writer may discard its unacknowledged suffix before retry.
// Preserve the bytes first, including a complete record whose fsync failed.
pub(super) fn rollback_append(path: &Path, start: u64) -> Result<(), AgentError> {
    let lock = journal_lock(path)?;
    let _guard = lock.write().map_err(|_| AgentError::internal())?;
    let length = open(path, false)?
        .metadata()
        .map_err(|_| AgentError::storage())?
        .len();
    if length < start {
        return Err(AgentError::storage());
    }
    if length > start {
        preserve_and_truncate_unlocked(path, start)?;
    }
    Ok(())
}

pub(super) fn append(path: &Path, turn: &StoredTurn) -> Result<(), AgentError> {
    append_event(path, "turn_checkpoint", turn)
}

pub(super) fn append_update(
    path: &Path,
    before: &StoredTurn,
    after: &StoredTurn,
) -> Result<(), AgentError> {
    let Some((kind, value)) = update_event(before, after)? else {
        return Ok(());
    };
    append_event(path, kind, &value)
}

fn update_event(
    before: &StoredTurn,
    after: &StoredTurn,
) -> Result<Option<(&'static str, Value)>, AgentError> {
    if before.turn.id != after.turn.id {
        return Err(AgentError::storage());
    }
    // A final full checkpoint keeps completed turns directly addressable by
    // the paged history index. Only the growing, in-flight state uses deltas.
    if after.turn.status != TurnStatus::Running {
        return serde_json::to_value(after)
            .map(|value| Some(("turn_checkpoint", value)))
            .map_err(|_| AgentError::storage());
    }
    let before_value = serde_json::to_value(before).map_err(|_| AgentError::storage())?;
    let after_value = serde_json::to_value(after).map_err(|_| AgentError::storage())?;
    let mut operations = Vec::new();
    diff_value(
        &before_value,
        &after_value,
        &mut Vec::new(),
        &mut operations,
    );
    if operations.is_empty() {
        return Ok(None);
    }
    let delta = TurnDelta {
        turn_id: after.turn.id.clone(),
        operations,
    };
    let delta_size = serde_json::to_vec(&delta)
        .map_err(|_| AgentError::storage())?
        .len();
    let full_size = serde_json::to_vec(after)
        .map_err(|_| AgentError::storage())?
        .len();
    if delta_size >= full_size {
        Ok(Some(("turn_checkpoint", after_value)))
    } else {
        serde_json::to_value(delta)
            .map(|value| Some(("turn_delta", value)))
            .map_err(|_| AgentError::storage())
    }
}

fn diff_value(
    before: &Value,
    after: &Value,
    path: &mut Vec<DeltaPathPart>,
    operations: &mut Vec<DeltaOperation>,
) {
    if before == after {
        return;
    }
    match (before, after) {
        (Value::Object(before), Value::Object(after)) => {
            for key in before.keys().filter(|key| !after.contains_key(*key)) {
                path.push(DeltaPathPart::Key(key.clone()));
                operations.push(DeltaOperation::Remove { path: path.clone() });
                path.pop();
            }
            for (key, value) in after {
                path.push(DeltaPathPart::Key(key.clone()));
                if let Some(previous) = before.get(key) {
                    diff_value(previous, value, path, operations);
                } else {
                    operations.push(DeltaOperation::Set {
                        path: path.clone(),
                        value: value.clone(),
                    });
                }
                path.pop();
            }
        }
        (Value::Array(before), Value::Array(after)) => {
            for index in 0..before.len().min(after.len()) {
                path.push(DeltaPathPart::Index(index));
                diff_value(&before[index], &after[index], path, operations);
                path.pop();
            }
            if after.len() > before.len() {
                operations.push(DeltaOperation::Append {
                    path: path.clone(),
                    values: after[before.len()..].to_vec(),
                });
            } else if after.len() < before.len() {
                operations.push(DeltaOperation::Truncate {
                    path: path.clone(),
                    len: after.len(),
                });
            }
        }
        _ => operations.push(DeltaOperation::Set {
            path: path.clone(),
            value: after.clone(),
        }),
    }
}

pub(super) fn apply_delta(turn: &mut StoredTurn, delta: TurnDelta) -> Result<(), AgentError> {
    if turn.turn.id != delta.turn_id {
        return Err(AgentError::storage());
    }
    let mut value = serde_json::to_value(&*turn).map_err(|_| AgentError::storage())?;
    for operation in delta.operations {
        apply_operation(&mut value, operation)?;
    }
    *turn = serde_json::from_value(value).map_err(|_| AgentError::storage())?;
    Ok(())
}

fn apply_operation(root: &mut Value, operation: DeltaOperation) -> Result<(), AgentError> {
    match operation {
        DeltaOperation::Set { path, value } => {
            if path.is_empty() {
                *root = value;
                return Ok(());
            }
            let (parent, last) = parent_mut(root, &path)?;
            match (parent, last) {
                (Value::Object(object), DeltaPathPart::Key(key)) => {
                    object.insert(key.clone(), value);
                }
                (Value::Array(array), DeltaPathPart::Index(index)) if *index < array.len() => {
                    array[*index] = value;
                }
                _ => return Err(AgentError::storage()),
            }
        }
        DeltaOperation::Remove { path } => {
            let (parent, last) = parent_mut(root, &path)?;
            match (parent, last) {
                (Value::Object(object), DeltaPathPart::Key(key)) => {
                    if object.remove(key).is_none() {
                        return Err(AgentError::storage());
                    }
                }
                _ => return Err(AgentError::storage()),
            }
        }
        DeltaOperation::Append { path, values } => {
            let Value::Array(array) = value_mut(root, &path)? else {
                return Err(AgentError::storage());
            };
            array.extend(values);
        }
        DeltaOperation::Truncate { path, len } => {
            let Value::Array(array) = value_mut(root, &path)? else {
                return Err(AgentError::storage());
            };
            if len > array.len() {
                return Err(AgentError::storage());
            }
            array.truncate(len);
        }
    }
    Ok(())
}

fn parent_mut<'a>(
    root: &'a mut Value,
    path: &'a [DeltaPathPart],
) -> Result<(&'a mut Value, &'a DeltaPathPart), AgentError> {
    let (last, parents) = path.split_last().ok_or_else(AgentError::storage)?;
    Ok((value_mut(root, parents)?, last))
}

fn value_mut<'a>(
    mut value: &'a mut Value,
    path: &[DeltaPathPart],
) -> Result<&'a mut Value, AgentError> {
    for part in path {
        value = match (value, part) {
            (Value::Object(object), DeltaPathPart::Key(key)) => {
                object.get_mut(key).ok_or_else(AgentError::storage)?
            }
            (Value::Array(array), DeltaPathPart::Index(index)) => {
                array.get_mut(*index).ok_or_else(AgentError::storage)?
            }
            _ => return Err(AgentError::storage()),
        };
    }
    Ok(value)
}

pub(super) fn append_event(
    path: &Path,
    kind: &str,
    value: &impl Serialize,
) -> Result<(), AgentError> {
    let lock = journal_lock(path)?;
    let _guard = lock.write().map_err(|_| AgentError::internal())?;
    recover_swap(path)?;
    append_event_unlocked(path, kind, value)
}

fn append_event_unlocked(
    path: &Path,
    kind: &str,
    value: &impl Serialize,
) -> Result<(), AgentError> {
    let bytes = event_bytes(kind, value)?;
    let mut file = open(path, true)?;
    #[cfg(test)]
    {
        let mut failure = FAIL_APPEND_PATH
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| AgentError::internal())?;
        if failure.as_deref() == Some(path) {
            *failure = None;
            file.write_all(&bytes[..bytes.len() / 2])
                .map_err(|_| AgentError::storage())?;
            return Err(AgentError::storage());
        }
    }
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|_| AgentError::storage())
}

fn event_bytes(kind: &str, value: &impl Serialize) -> Result<Vec<u8>, AgentError> {
    let bytes = encode_record(&Record {
        r#type: kind.into(),
        version: 1,
        data: serde_json::to_value(value).map_err(|_| AgentError::storage())?,
    })?;
    if bytes.len() <= MAX_RECORD {
        return Ok(bytes);
    }
    // Keep one self-contained journal. Index offsets span the complete logical
    // record; replay exposes it only after all chunks and their digest validate.
    let digest = Sha256::digest(&bytes).into();
    let count = bytes.len().div_ceil(CHUNK_BYTES);
    let mut framed = Vec::new();
    for (index, payload) in bytes.chunks(CHUNK_BYTES).enumerate() {
        let chunk = RecordChunk {
            index,
            count,
            digest,
            payload: BASE64.encode(payload),
        };
        let encoded = encode_record(&Record {
            r#type: "record_chunk".into(),
            version: 2,
            data: serde_json::to_value(chunk).map_err(|_| AgentError::storage())?,
        })?;
        if encoded.len() > MAX_RECORD {
            return Err(AgentError::storage());
        }
        framed.extend(encoded);
    }
    Ok(framed)
}

fn encode_record(record: &Record) -> Result<Vec<u8>, AgentError> {
    let mut bytes = serde_json::to_vec(record).map_err(|_| AgentError::storage())?;
    bytes.push(b'\n');
    Ok(bytes)
}

// Physical reads are bounded. Only the current logical record is assembled.
pub(super) fn scan(
    path: &Path,
    start: u64,
    visit: impl FnMut(u64, usize, Record) -> Result<(), AgentError>,
) -> Result<u64, AgentError> {
    Ok(scan_snapshot(path, start, visit)?.end)
}

/// Read selected record metadata without materializing conversation payloads.
/// Framing, checksums, symlink rejection and incomplete-tail handling match
/// the ordinary journal scanner; callers deserialize only the fields they need.
pub(super) fn scan_selected(
    path: &Path,
    kinds: &[&str],
    mut visit: impl FnMut(&str, &[u8]) -> Result<(), AgentError>,
) -> Result<u64, AgentError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Envelope {
        r#type: String,
        version: u8,
        #[serde(rename = "data")]
        _data: serde::de::IgnoredAny,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ChunkEnvelope {
        r#type: String,
        version: u8,
        data: RecordChunk,
    }
    fn envelope(bytes: &[u8]) -> Result<Envelope, AgentError> {
        serde_json::from_slice(bytes).map_err(|_| {
            AgentError::new(
                "invalid_history",
                "O histórico contém um registro inválido. O arquivo original foi preservado.",
            )
        })
    }
    let lock = journal_lock(path)?;
    {
        let _guard = lock.write().map_err(|_| AgentError::internal())?;
        recover_swap(path)?;
    }
    let _guard = lock.read().map_err(|_| AgentError::internal())?;
    let mut reader = BufReader::new(open(path, false)?);
    let Some(header) = read_line(&mut reader)? else {
        return Ok(0);
    };
    let mut offset = header.len() as u64;
    while let Some(line) = read_line(&mut reader)? {
        let mut length = line.len();
        let mut record = envelope(&line)?;
        let bytes = if record.version == 1 {
            line
        } else {
            let mut line = line;
            let mut bytes = Vec::new();
            let mut expected = None;
            for index in 0usize.. {
                if record.version != 2 || record.r#type != "record_chunk" {
                    return Err(AgentError::storage());
                }
                let chunk: ChunkEnvelope =
                    serde_json::from_slice(&line).map_err(|_| AgentError::storage())?;
                if chunk.version != 2 || chunk.r#type != "record_chunk" {
                    return Err(AgentError::storage());
                }
                let chunk = chunk.data;
                let (count, digest) = *expected.get_or_insert((chunk.count, chunk.digest));
                if count < 2
                    || chunk.index != index
                    || chunk.count != count
                    || chunk.digest != digest
                {
                    return Err(AgentError::storage());
                }
                let payload = BASE64
                    .decode(&chunk.payload)
                    .map_err(|_| AgentError::storage())?;
                if payload.is_empty()
                    || payload.len() > CHUNK_BYTES
                    || (index + 1 < count && payload.len() != CHUNK_BYTES)
                {
                    return Err(AgentError::storage());
                }
                bytes.extend(payload);
                if index + 1 == count {
                    let actual: [u8; 32] = Sha256::digest(&bytes).into();
                    if actual != digest {
                        return Err(AgentError::storage());
                    }
                    record = envelope(&bytes)?;
                    if record.version != 1 {
                        return Err(AgentError::storage());
                    }
                    break;
                }
                // Preserve the uncommitted chunk prefix after an interrupted append.
                let Some(next) = read_line(&mut reader)? else {
                    return Ok(offset);
                };
                length = length
                    .checked_add(next.len())
                    .ok_or_else(AgentError::storage)?;
                line = next;
                record = envelope(&line)?;
            }
            bytes
        };
        // IgnoredAny validates JSON but never allocates tool output/image trees.
        if kinds.contains(&record.r#type.as_str()) {
            visit(&record.r#type, &bytes)?;
        }
        offset += length as u64;
    }
    Ok(offset)
}

pub(super) fn scan_snapshot(
    path: &Path,
    start: u64,
    visit: impl FnMut(u64, usize, Record) -> Result<(), AgentError>,
) -> Result<ScanSnapshot, AgentError> {
    scan_snapshot_with_prefix(path, start, None, visit)?.ok_or_else(AgentError::storage)
}

pub(super) fn scan_snapshot_after_verified_prefix(
    path: &Path,
    start: u64,
    expected: &PrefixFingerprint,
    visit: impl FnMut(u64, usize, Record) -> Result<(), AgentError>,
) -> Result<Option<ScanSnapshot>, AgentError> {
    scan_snapshot_with_prefix(path, start, Some(expected), visit)
}

fn scan_snapshot_with_prefix(
    path: &Path,
    start: u64,
    expected: Option<&PrefixFingerprint>,
    visit: impl FnMut(u64, usize, Record) -> Result<(), AgentError>,
) -> Result<Option<ScanSnapshot>, AgentError> {
    let lock = journal_lock(path)?;
    {
        let _guard = lock.write().map_err(|_| AgentError::internal())?;
        recover_swap(path)?;
    }
    let _guard = lock.read().map_err(|_| AgentError::internal())?;
    if let Some(expected) = expected {
        let metadata = fs::symlink_metadata(path).map_err(|_| AgentError::storage())?;
        if !metadata.is_file()
            || metadata.is_symlink()
            || metadata.len() < expected.length
            || fingerprint_unlocked(path, expected.length)? != *expected
        {
            return Ok(None);
        }
    }
    let end = scan_unlocked(path, start, visit)?;
    let metadata = fs::symlink_metadata(path).map_err(|_| AgentError::storage())?;
    if !metadata.is_file() || metadata.is_symlink() {
        return Err(AgentError::storage());
    }
    Ok(Some(ScanSnapshot {
        end,
        file_length: metadata.len(),
        modified: metadata.modified().ok(),
        fingerprint: fingerprint_unlocked(path, end)?,
    }))
}

fn fingerprint_unlocked(path: &Path, length: u64) -> Result<PrefixFingerprint, AgentError> {
    let mut file = open(path, false)?;
    if file.metadata().map_err(|_| AgentError::storage())?.len() < length {
        return Err(AgentError::storage());
    }
    let window = length.min(FINGERPRINT_WINDOW) as usize;
    let mut digest = Sha256::new();
    digest.update(length.to_le_bytes());
    if window > 0 {
        let mut head = vec![0; window];
        file.read_exact(&mut head)
            .map_err(|_| AgentError::storage())?;
        digest.update(b"head");
        digest.update(&head);

        let tail_start = length.saturating_sub(window as u64);
        file.seek(SeekFrom::Start(tail_start))
            .map_err(|_| AgentError::storage())?;
        let mut tail = vec![0; window];
        file.read_exact(&mut tail)
            .map_err(|_| AgentError::storage())?;
        digest.update(b"tail");
        digest.update(&tail);
    }
    Ok(PrefixFingerprint {
        length,
        digest: digest.finalize().into(),
    })
}

fn scan_unlocked(
    path: &Path,
    start: u64,
    mut visit: impl FnMut(u64, usize, Record) -> Result<(), AgentError>,
) -> Result<u64, AgentError> {
    let mut file = open(path, false)?;
    file.seek(SeekFrom::Start(start))
        .map_err(|_| AgentError::storage())?;
    let mut reader = BufReader::new(file);
    let mut offset = start;
    if offset == 0 {
        let Some(header) = read_line(&mut reader)? else {
            return Ok(0);
        };
        offset = header.len() as u64;
    }
    while let Some((length, record)) = read_record(&mut reader)? {
        visit(offset, length, record)?;
        offset += length as u64;
    }
    Ok(offset)
}

fn read_line(reader: &mut impl BufRead) -> Result<Option<Vec<u8>>, AgentError> {
    let mut line = Vec::new();
    reader
        .take(MAX_RECORD as u64 + 1)
        .read_until(b'\n', &mut line)
        .map_err(|_| AgentError::storage())?;
    if line.len() > MAX_RECORD {
        return Err(AgentError::storage());
    }
    Ok(line.ends_with(b"\n").then_some(line))
}

fn parse_record(bytes: &[u8]) -> Result<Record, AgentError> {
    serde_json::from_slice(bytes).map_err(|_| {
        AgentError::new(
            "invalid_history",
            "O histórico contém um registro inválido. O arquivo original foi preservado.",
        )
    })
}

fn read_record(reader: &mut impl BufRead) -> Result<Option<(usize, Record)>, AgentError> {
    let Some(line) = read_line(reader)? else {
        return Ok(None);
    };
    let mut length = line.len();
    let mut record = parse_record(&line)?;
    if record.version == 1 {
        return Ok(Some((length, record)));
    }
    let mut bytes = Vec::new();
    let mut expected = None;
    for index in 0usize.. {
        if record.version != 2 || record.r#type != "record_chunk" {
            return Err(AgentError::storage());
        }
        let chunk: RecordChunk =
            serde_json::from_value(record.data).map_err(|_| AgentError::storage())?;
        let (count, digest) = *expected.get_or_insert((chunk.count, chunk.digest));
        if count < 2 || chunk.index != index || chunk.count != count || chunk.digest != digest {
            return Err(AgentError::storage());
        }
        let payload = BASE64
            .decode(&chunk.payload)
            .map_err(|_| AgentError::storage())?;
        if payload.is_empty()
            || payload.len() > CHUNK_BYTES
            || (index + 1 < count && payload.len() != CHUNK_BYTES)
        {
            return Err(AgentError::storage());
        }
        bytes.extend(payload);
        if index + 1 == count {
            let actual: [u8; 32] = Sha256::digest(&bytes).into();
            if actual != digest {
                return Err(AgentError::storage());
            }
            let record = parse_record(&bytes)?;
            if record.version != 1 {
                return Err(AgentError::storage());
            }
            return Ok(Some((length, record)));
        }
        // A crash may leave complete chunks but no final chunk. The caller's
        // valid end still points before the entire uncommitted logical record.
        let Some(line) = read_line(reader)? else {
            return Ok(None);
        };
        length = length
            .checked_add(line.len())
            .ok_or_else(AgentError::storage)?;
        record = parse_record(&line)?;
    }
    Err(AgentError::storage())
}

pub(super) fn record_at(path: &Path, offset: u64, length: usize) -> Result<Record, AgentError> {
    let lock = journal_lock(path)?;
    {
        let _guard = lock.write().map_err(|_| AgentError::internal())?;
        recover_swap(path)?;
    }
    let _guard = lock.read().map_err(|_| AgentError::internal())?;
    let mut file = open(path, false)?;
    file.seek(SeekFrom::Start(offset))
        .map_err(|_| AgentError::storage())?;
    let mut reader = BufReader::new(file.take(length as u64));
    let (read, record) = read_record(&mut reader)?.ok_or_else(AgentError::storage)?;
    if read != length {
        return Err(AgentError::storage());
    }
    Ok(record)
}

pub(super) fn load_all(path: &Path) -> Result<(Vec<StoredTurn>, Extras), AgentError> {
    read(path, true, true)
}

pub(super) fn read_only(path: &Path) -> Result<(Vec<StoredTurn>, Extras), AgentError> {
    read(path, false, false)
}

// Root conversations can inspect a repaired journal before deciding whether a
// direct turn has enough durable state to continue. Worker journals and all
// ordinary history readers keep the conservative interrupted repair below.
pub(super) fn load_for_recovery(path: &Path) -> Result<(Vec<StoredTurn>, Extras), AgentError> {
    read(path, true, false)
}

fn read(
    path: &Path,
    repair: bool,
    interrupt_running: bool,
) -> Result<(Vec<StoredTurn>, Extras), AgentError> {
    let lock = journal_lock(path)?;
    if repair {
        let _guard = lock.write().map_err(|_| AgentError::internal())?;
        recover_swap(path)?;
        return read_unlocked(path, repair, interrupt_running)
            .map(|(turns, extras, _)| (turns, extras));
    }
    {
        let _guard = lock.write().map_err(|_| AgentError::internal())?;
        recover_swap(path)?;
    }
    let _guard = lock.read().map_err(|_| AgentError::internal())?;
    read_unlocked(path, repair, interrupt_running).map(|(turns, extras, _)| (turns, extras))
}

fn read_unlocked(
    path: &Path,
    repair: bool,
    interrupt_running: bool,
) -> Result<(Vec<StoredTurn>, Extras, ReplayStats), AgentError> {
    let file_bytes = open(path, false)?
        .metadata()
        .map_err(|_| AgentError::storage())?
        .len();
    let mut turns: Vec<StoredTurn> = vec![];
    let mut queue_time = QueueTimeCorrection::default();
    let mut extras = Extras::default();
    let mut ids = std::collections::HashSet::new();
    let mut damaged_turn: Option<String> = None;
    let mut records = 0usize;
    let mut repeated_revisions = 0usize;
    let mut delta_records = 0usize;
    let mut has_queue_checkpoint = false;
    let mut has_context_checkpoint = false;
    let valid_end = scan_unlocked(path, 0, |_, _, record| {
        records += 1;
        match record.r#type.as_str() {
            "compaction_completed" => {
                let completed: CompletedCompaction =
                    serde_json::from_value(record.data).map_err(|_| AgentError::storage())?;
                if has_context_checkpoint {
                    repeated_revisions += 1;
                }
                has_context_checkpoint = true;
                extras.context = Some(completed.context);
                extras.compactions.push(completed.event);
                return Ok(());
            }
            "queue_checkpoint" => {
                if has_queue_checkpoint {
                    repeated_revisions += 1;
                }
                has_queue_checkpoint = true;
                extras.queue =
                    serde_json::from_value(record.data).map_err(|_| AgentError::storage())?;
                return Ok(());
            }
            "context_checkpoint" => {
                if has_context_checkpoint {
                    repeated_revisions += 1;
                }
                has_context_checkpoint = true;
                extras.context =
                    Some(serde_json::from_value(record.data).map_err(|_| AgentError::storage())?);
                return Ok(());
            }
            "file_checkpoint" => {
                let file: FileRevision =
                    serde_json::from_value(record.data).map_err(|_| AgentError::storage())?;
                if extras.files.insert(file.path.clone(), file).is_some() {
                    repeated_revisions += 1;
                }
                return Ok(());
            }
            "turn_delta" => {
                delta_records += 1;
                let current_id = turns
                    .last()
                    .map(|turn| turn.turn.id.clone())
                    .ok_or_else(AgentError::storage)?;
                let delta = serde_json::from_value::<TurnDelta>(record.data);
                // Older versions could time out a writer and resume before its
                // queue drained. A sealed older turn cannot be reopened by those
                // late deltas. Keep the raw records, but trust its terminal checkpoint.
                if delta.as_ref().is_ok_and(|delta| {
                    delta.turn_id != current_id
                        && turns.iter().any(|turn| {
                            turn.turn.id == delta.turn_id && turn.turn.status != TurnStatus::Running
                        })
                }) {
                    return Ok(());
                }
                if let Some(damaged) = &damaged_turn {
                    if delta.as_ref().is_ok_and(|delta| delta.turn_id != *damaged) {
                        return Err(AgentError::storage());
                    }
                    return Ok(());
                }
                let Ok(delta) = delta else {
                    damaged_turn = Some(current_id);
                    return Ok(());
                };
                let mut candidate = turns.last().cloned().ok_or_else(AgentError::storage)?;
                if apply_delta(&mut candidate, delta).is_err() {
                    damaged_turn = Some(current_id);
                    return Ok(());
                }
                queue_time.observe(&candidate);
                *turns.last_mut().ok_or_else(AgentError::storage)? = candidate;
                return Ok(());
            }
            "turn_checkpoint" => {}
            _ => return Err(AgentError::storage()),
        }
        let turn: StoredTurn =
            serde_json::from_value(record.data).map_err(|_| AgentError::storage())?;
        if turns
            .last()
            .is_some_and(|last| last.turn.id != turn.turn.id)
        {
            queue_time.apply(turns.last_mut().ok_or_else(AgentError::storage)?);
            queue_time = QueueTimeCorrection::default();
        }
        queue_time.observe(&turn);
        if let Some(damaged) = damaged_turn.take() {
            if turn.turn.id != damaged
                || !turns
                    .last()
                    .is_some_and(|current| current.turn.id == damaged)
            {
                return Err(AgentError::storage());
            }
            *turns.last_mut().ok_or_else(AgentError::storage)? = turn;
            return Ok(());
        }
        if turns
            .last()
            .is_some_and(|last| last.turn.id == turn.turn.id)
        {
            repeated_revisions += 1;
            *turns.last_mut().unwrap() = turn;
        } else {
            if !ids.insert(turn.turn.id.clone()) {
                return Err(AgentError::storage());
            }
            turns.push(turn);
        }
        Ok(())
    })?;
    if damaged_turn.is_some() {
        return Err(AgentError::storage());
    }
    if let Some(turn) = turns.last_mut() {
        queue_time.apply(turn);
    }
    if repair && valid_end < file_bytes {
        // Preserve crash debris before repairing only an incomplete final line.
        preserve_and_truncate_unlocked(path, valid_end)?;
    }
    for turn in &mut turns {
        if repair && interrupt_running && turn.turn.status == TurnStatus::Running {
            mark_interrupted(turn);
            append_event_unlocked(path, "turn_checkpoint", turn)?;
            records += 1;
            repeated_revisions += 1;
        }
    }
    // A queued message and its turn share an ID. Auxiliary messages also carry
    // their queue ID in the wire. A crash between the durable turn update and
    // the queue checkpoint must never replay either kind of delivery.
    let delivered_queue_ids: std::collections::HashSet<_> = turns
        .iter()
        .flat_map(|turn| turn.wire.iter())
        .filter(|message| message["role"] == "user" && message["_jarvis_auxiliary"] == true)
        .filter_map(|message| message["_jarvis_queue_id"].as_str())
        .collect();
    extras.queue.retain(|message| {
        !turns.iter().any(|turn| turn.turn.id == message.id)
            && !delivered_queue_ids.contains(message.id.as_str())
    });
    if let Some(context) = &extras.context {
        context.validate(&turns)?;
    }
    let file_bytes = if repair && valid_end < file_bytes {
        valid_end
    } else {
        file_bytes
    };
    Ok((
        turns,
        extras,
        ReplayStats {
            valid_end,
            file_bytes,
            records,
            repeated_revisions,
            delta_records,
        },
    ))
}

fn header(path: &Path) -> Result<Vec<u8>, AgentError> {
    let mut source = BufReader::new(open(path, false)?);
    let mut header = Vec::new();
    (&mut source)
        .take(MAX_RECORD as u64 + 1)
        .read_until(b'\n', &mut header)
        .map_err(|_| AgentError::storage())?;
    if header.is_empty() || !header.ends_with(b"\n") || header.len() > MAX_RECORD {
        return Err(AgentError::storage());
    }
    Ok(header)
}

fn canonical_size(
    path: &Path,
    turns: &[StoredTurn],
    extras: &Extras,
) -> Result<(u64, usize), AgentError> {
    let mut bytes = header(path)?.len() as u64;
    let mut records = 0usize;
    let mut add = |event: Vec<u8>| -> Result<(), AgentError> {
        bytes = bytes
            .checked_add(event.len() as u64)
            .ok_or_else(AgentError::storage)?;
        records = records.saturating_add(1);
        Ok(())
    };
    for turn in turns {
        add(event_bytes("turn_checkpoint", turn)?)?;
    }
    if let Some(context) = &extras.context {
        for event in &extras.compactions {
            add(event_bytes(
                "compaction_completed",
                &CompletedCompaction {
                    context: context.clone(),
                    event: event.clone(),
                },
            )?)?;
        }
    }
    add(event_bytes("queue_checkpoint", &extras.queue)?)?;
    if let Some(context) = &extras.context {
        add(event_bytes("context_checkpoint", context)?)?;
    }
    for revision in extras.files.values() {
        add(event_bytes("file_checkpoint", revision)?)?;
    }
    Ok((bytes, records))
}

fn analysis(
    path: &Path,
    turns: &[StoredTurn],
    extras: &Extras,
    stats: ReplayStats,
) -> Result<Analysis, AgentError> {
    if stats.valid_end != stats.file_bytes {
        return Err(AgentError::new(
            "invalid_history",
            "O histórico termina com um registro incompleto. O arquivo original foi preservado.",
        ));
    }
    let (live_bytes, live_records) = canonical_size(path, turns, extras)?;
    let recoverable_bytes = stats.file_bytes.saturating_sub(live_bytes);
    let obsolete_records = stats.records.saturating_sub(live_records);
    let amplification_bps = if live_bytes == 0 {
        100
    } else {
        ((u128::from(stats.file_bytes) * 100) / u128::from(live_bytes))
            .clamp(100, u128::from(u64::MAX)) as u64
    };
    let compactable = stats.file_bytes >= VACUUM_MIN_BYTES
        && recoverable_bytes >= VACUUM_MIN_RECOVERABLE_BYTES
        && (amplification_bps >= VACUUM_MIN_AMPLIFICATION_BPS
            || obsolete_records >= VACUUM_MIN_STALE_RECORDS
            || stats.repeated_revisions >= VACUUM_MIN_STALE_RECORDS
            || stats.delta_records >= VACUUM_MIN_STALE_RECORDS);
    Ok(Analysis {
        bytes: stats.file_bytes,
        live_bytes,
        recoverable_bytes,
        records: stats.records,
        obsolete_records,
        repeated_revisions: stats.repeated_revisions,
        delta_records: stats.delta_records,
        amplification_bps,
        compactable,
    })
}

pub(super) fn analyze(path: &Path) -> Result<Analysis, AgentError> {
    let lock = journal_lock(path)?;
    {
        let _guard = lock.write().map_err(|_| AgentError::internal())?;
        recover_swap(path)?;
    }
    let _guard = lock.read().map_err(|_| AgentError::internal())?;
    let (turns, extras, stats) = read_unlocked(path, false, false)?;
    analysis(path, &turns, &extras, stats)
}

pub(super) fn compact(path: &Path) -> Result<u64, AgentError> {
    let lock = journal_lock(path)?;
    let _guard = lock.write().map_err(|_| AgentError::internal())?;
    recover_swap(path)?;
    let (turns, extras, stats) = read_unlocked(path, false, false)?;
    let before = analysis(path, &turns, &extras, stats)?;
    if !before.compactable {
        return Ok(0);
    }
    vacuum_unlocked(path, &turns, &extras)?;
    let after = fs::symlink_metadata(path)
        .map_err(|_| AgentError::storage())?
        .len();
    Ok(before.bytes.saturating_sub(after))
}

pub(super) fn clear(path: &Path) -> Result<(), AgentError> {
    let lock = journal_lock(path)?;
    let _guard = lock.write().map_err(|_| AgentError::internal())?;
    recover_swap(path)?;
    vacuum_unlocked(path, &[], &Extras::default())
}

fn vacuum_unlocked(path: &Path, turns: &[StoredTurn], extras: &Extras) -> Result<(), AgentError> {
    let metadata = fs::symlink_metadata(path).map_err(|_| AgentError::storage())?;
    if !metadata.is_file() || metadata.is_symlink() {
        return Err(AgentError::storage());
    }
    let header = header(path)?;
    let temp = path.with_extension(format!("vacuum-{}.tmp", crate::library::new_id()?));
    let result = (|| {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut replacement = options.open(&temp).map_err(|_| AgentError::storage())?;
        replacement
            .write_all(&header)
            .map_err(|_| AgentError::storage())?;
        for turn in turns {
            replacement
                .write_all(&event_bytes("turn_checkpoint", turn)?)
                .map_err(|_| AgentError::storage())?;
        }
        for event in &extras.compactions {
            if let Some(context) = &extras.context {
                replacement
                    .write_all(&event_bytes(
                        "compaction_completed",
                        &CompletedCompaction {
                            context: context.clone(),
                            event: event.clone(),
                        },
                    )?)
                    .map_err(|_| AgentError::storage())?;
            }
        }
        replacement
            .write_all(&event_bytes("queue_checkpoint", &extras.queue)?)
            .map_err(|_| AgentError::storage())?;
        if let Some(context) = &extras.context {
            replacement
                .write_all(&event_bytes("context_checkpoint", context)?)
                .map_err(|_| AgentError::storage())?;
        }
        for revision in extras.files.values() {
            replacement
                .write_all(&event_bytes("file_checkpoint", revision)?)
                .map_err(|_| AgentError::storage())?;
        }
        replacement.sync_all().map_err(|_| AgentError::storage())?;
        fs::set_permissions(&temp, metadata.permissions()).map_err(|_| AgentError::storage())?;
        let (verified_turns, verified_extras) = read_only(&temp)?;
        if serde_json::to_value(&verified_turns).map_err(|_| AgentError::storage())?
            != serde_json::to_value(turns).map_err(|_| AgentError::storage())?
            || serde_json::to_value(&verified_extras.queue).map_err(|_| AgentError::storage())?
                != serde_json::to_value(&extras.queue).map_err(|_| AgentError::storage())?
            || serde_json::to_value(&verified_extras.context).map_err(|_| AgentError::storage())?
                != serde_json::to_value(&extras.context).map_err(|_| AgentError::storage())?
            || serde_json::to_value(&verified_extras.compactions)
                .map_err(|_| AgentError::storage())?
                != serde_json::to_value(&extras.compactions).map_err(|_| AgentError::storage())?
            || serde_json::to_value(&verified_extras.files).map_err(|_| AgentError::storage())?
                != serde_json::to_value(&extras.files).map_err(|_| AgentError::storage())?
        {
            return Err(AgentError::storage());
        }
        #[cfg(test)]
        {
            let failure = FAIL_VACUUM_PATH.get_or_init(|| Mutex::new(None));
            let mut failure = failure.lock().map_err(|_| AgentError::internal())?;
            if failure.as_deref() == Some(path) {
                *failure = None;
                return Err(AgentError::storage());
            }
        }
        replace_file(path, &temp)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(not(windows))]
fn replace_file(path: &Path, replacement: &Path) -> Result<(), AgentError> {
    fs::rename(replacement, path).map_err(|_| AgentError::storage())?;
    File::open(path.parent().ok_or_else(AgentError::storage)?)
        .and_then(|directory| directory.sync_all())
        .map_err(|_| AgentError::storage())
}

#[cfg(windows)]
fn replace_file(path: &Path, replacement: &Path) -> Result<(), AgentError> {
    let backup = path.with_extension("vacuum-backup");
    if backup.exists() {
        fs::remove_file(&backup).map_err(|_| AgentError::storage())?;
    }
    fs::rename(path, &backup).map_err(|_| AgentError::storage())?;
    if fs::rename(replacement, path).is_err() {
        let _ = fs::rename(&backup, path);
        return Err(AgentError::storage());
    }
    let _ = fs::remove_file(backup);
    Ok(())
}

#[cfg(test)]
fn load(path: &Path) -> Result<Vec<StoredTurn>, AgentError> {
    load_all(path).map(|(turns, _)| turns)
}

pub(super) fn interrupt_tools(turn: &mut StoredTurn) {
    for step in &mut turn.turn.steps {
        step.retry = None;
        for tool in &mut step.tools {
            if !turn
                .wire
                .iter()
                .any(|item| item["type"] == "function_call_output" && item["call_id"] == tool.id)
            {
                tool.status = "error".into();
                tool.output = UNKNOWN_TOOL_OUTPUT.into();
                if tool.name == "ask_user" {
                    tool.output = super::questions::cancelled_output();
                } else if matches!(
                    tool.name.as_str(),
                    "jarvis_propose_agent"
                        | "jarvis_propose_flow"
                        | "jarvis_propose_mcp"
                        | "jarvis_propose_hook"
                ) {
                    tool.output = super::authoring::cancelled_output();
                }
                // Claude can expose a tool preview before its MCP callback.
                // Closing that preview must preserve its observed call identity.
                if !turn
                    .wire
                    .iter()
                    .any(|item| item["type"] == "function_call" && item["call_id"] == tool.id)
                {
                    turn.wire.push(json!({
                        "type":"function_call", "call_id":tool.id,
                        "name":tool.name, "arguments":tool.args.to_string(),
                    }));
                }
                turn.wire.push(
                    json!({"type":"function_call_output", "call_id":tool.id, "output":tool.output}),
                );
            }
        }
    }
}

pub(super) fn uncertain_tool_names(turn: &StoredTurn) -> Vec<String> {
    let outputs: std::collections::HashSet<_> = turn
        .wire
        .iter()
        .filter(|item| item["type"] == "function_call_output")
        .filter_map(|item| item["call_id"].as_str())
        .collect();
    let mut names = Vec::new();
    for tool in turn.turn.steps.iter().flat_map(|step| &step.tools) {
        if (!outputs.contains(tool.id.as_str()) || tool.output == UNKNOWN_TOOL_OUTPUT)
            && !names.contains(&tool.name)
        {
            names.push(tool.name.clone());
        }
    }
    for item in &turn.wire {
        if item["type"] != "function_call" {
            continue;
        }
        let Some(id) = item["call_id"].as_str() else {
            continue;
        };
        let Some(name) = item["name"].as_str() else {
            continue;
        };
        if !outputs.contains(id) && !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
    }
    names
}

pub(super) fn all_tool_results_durable(turn: &StoredTurn) -> bool {
    let mut calls = std::collections::HashSet::new();
    let mut outputs = std::collections::HashSet::new();
    for item in &turn.wire {
        match item["type"].as_str() {
            Some("function_call") => {
                let Some(id) = item["call_id"].as_str() else {
                    return false;
                };
                calls.insert(id);
            }
            Some("function_call_output") => {
                let Some(id) = item["call_id"].as_str() else {
                    return false;
                };
                outputs.insert(id);
            }
            _ => {}
        }
    }
    calls.iter().all(|id| outputs.contains(id))
        && turn
            .turn
            .steps
            .iter()
            .flat_map(|step| &step.tools)
            .all(|tool| outputs.contains(tool.id.as_str()))
}

pub(super) fn safe_to_resume(turn: &StoredTurn) -> bool {
    all_tool_results_durable(turn)
        && !turn
            .turn
            .steps
            .iter()
            .flat_map(|step| &step.tools)
            .any(|tool| {
                tool.output == UNKNOWN_TOOL_OUTPUT
                    || (tool.name == "ask_user"
                        && tool.output == super::questions::cancelled_output())
                    || (matches!(
                        tool.name.as_str(),
                        "jarvis_propose_agent"
                            | "jarvis_propose_flow"
                            | "jarvis_propose_mcp"
                            | "jarvis_propose_hook"
                    ) && tool.output == super::authoring::cancelled_output())
            })
        && !turn.wire.iter().any(|item| {
            item["type"].as_str() == Some("function_call_output")
                && item["output"].as_str() == Some(UNKNOWN_TOOL_OUTPUT)
        })
}

pub(super) fn mark_interrupted(turn: &mut StoredTurn) {
    interrupt_tools(turn);
    turn.turn.status = TurnStatus::Interrupted;
    turn.turn.active_since = None;
    turn.turn.error = Some(AgentError::new(
        "interrupted",
        "O Mutira foi encerrado durante esta execução. Revise os arquivos antes de continuar; ferramentas não foram repetidas.",
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{tests::Fixture, ApprovalMode, Mode, Step, ToolCall, Turn, TurnOptions};
    use std::fs;
    fn turn() -> StoredTurn {
        StoredTurn {
            excluded_queue_ms: 0,
            mcp_intent: None,
            mcp_parent_intent: None,
            mcp_intent_auxiliary_count: 0,
            turn: Turn {
                id: "turn-1".into(),
                active_since: None,
                created_at: 1,
                duration_ms: 0,
                user: "Read".into(),
                bot_speaker: None,
                bot_messages: vec![],
                parts: vec![],
                auxiliary_messages: vec![],
                context_window: Some(128_000),
                options: TurnOptions {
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
                },
                status: TurnStatus::Running,
                tasks: vec![],
                steps: vec![],
                error: None,
            },
            wire: vec![json!({"role":"user", "content":"Read"})],
        }
    }

    #[test]
    fn retired_executor_journals_preserve_messages_receipts_and_history_totals() {
        let fixture = Fixture::new();
        let path = fixture.root.join("retired-executor.jsonl");
        fs::write(&path, "{}\n").unwrap();
        let mut old = turn();
        old.turn.status = TurnStatus::Completed;
        old.turn.steps.push(Step {
            text: "Resultado confirmado".into(),
            tools: vec![ToolCall {
                id: "confirmed-read".into(),
                name: "read".into(),
                args: json!({"path":"README.md"}),
                output: "Documentação preservada".into(),
                status: "completed".into(),
                duration_ms: 1,
            }],
            ..Step::default()
        });
        old.wire.push(json!({"type":"function_call_output","call_id":"confirmed-read","output":"Documentação preservada"}));
        let mut raw = serde_json::to_value(&old).unwrap();
        raw["turn"]["options"]["executor"] = json!("agy");
        raw["turn"]["options"]["account"] = json!("");
        raw["turn"]["options"]["model"] = json!("gemini-3-pro");
        append_event(&path, "turn_checkpoint", &raw).unwrap();
        let replay = crate::agent::history::HistoryState::default()
            .load_replay(&path, &fixture.root)
            .unwrap();
        assert_eq!(replay.total_turns, 1);
        let restored = &replay.turns[0];
        assert_eq!(
            restored.turn.options.executor,
            crate::claude::Executor::Unavailable
        );
        assert_eq!(restored.turn.options.model, "gemini-3-pro");
        assert_eq!(restored.turn.user, "Read");
        assert_eq!(restored.turn.steps[0].text, "Resultado confirmado");
        assert_eq!(
            restored.turn.steps[0].tools[0].output,
            "Documentação preservada"
        );
        assert_eq!(restored.wire.last().unwrap()["call_id"], "confirmed-read");
        let mut interrupted = restored.clone();
        mark_interrupted(&mut interrupted);
        assert!(!crate::agent::resumable_direct_turn(&interrupted));
        assert!(!crate::agent::resumable_workflow_turn(&interrupted));
        assert!(!crate::agent::retryable_without_workflow_checkpoint(
            &interrupted
        ));
        append(&path, &interrupted).unwrap();
        assert_eq!(
            load_all(&path).unwrap().0[0].turn.steps[0].tools[0].id,
            "confirmed-read"
        );
    }

    #[test]
    fn legacy_queue_time_is_removed_once_across_retries_and_vacuum() {
        let fixture = Fixture::new();
        let path = fixture.root.join("legacy-queue-time.jsonl");
        fs::write(&path, "{}\n").unwrap();
        let mut current = turn();
        append(&path, &current).unwrap();

        // Movarte: the Designer failed admission without ever executing a step.
        let queued_ms = 34_588_988;
        current.turn.duration_ms = queued_ms;
        current.turn.status = TurnStatus::Error;
        current.turn.error = Some(AgentError::new(
            "workflow_error",
            "Uma dependência não foi concluída com sucesso.",
        ));
        append(&path, &current).unwrap();

        // Old versions resumed the same turn with the poisoned cumulative time.
        current.turn.status = TurnStatus::Running;
        current.turn.error = None;
        current.turn.steps.push(Step {
            text: "Confirmed work".repeat(2048),
            ..Step::default()
        });
        current.wire.extend([
            json!({"type":"function_call","call_id":"read-1","name":"read","arguments":"{}"}),
            json!({"type":"function_call_output","call_id":"read-1","output":"confirmed content"}),
        ]);
        current.turn.duration_ms = 37_119_484;
        append(&path, &current).unwrap();
        let before = current.clone();
        current.turn.duration_ms = 38_042_881;
        append_update(&path, &before, &current).unwrap();
        current.turn.status = TurnStatus::Error;
        append(&path, &current).unwrap();
        let before = current.clone();
        current.turn.status = TurnStatus::Running;
        current.turn.duration_ms = 41_825_470;
        append_update(&path, &before, &current).unwrap();

        let raw = fs::read(&path).unwrap();
        let mut recovered = read_only(&path).unwrap().0.remove(0);
        assert_eq!(recovered.turn.duration_ms, 7_236_482);
        assert_eq!(recovered.wire, current.wire);
        assert_eq!(recovered.turn.steps[0].text, current.turn.steps[0].text);
        assert_eq!(fs::read(&path).unwrap(), raw);
        assert_eq!(
            load_for_recovery(&path).unwrap().0[0].turn.duration_ms,
            recovered.turn.duration_ms
        );

        // The writer must establish the corrected baseline before its first delta.
        let writer = crate::agent::session_writer::SessionWriter::start(
            path.clone(),
            "repaired-worker".into(),
            Some(recovered.clone()),
        )
        .unwrap();
        recovered.turn.duration_ms += 1_000;
        writer.append_turn(recovered.clone()).unwrap();
        writer.flush().unwrap();
        assert_eq!(read_only(&path).unwrap().0[0].turn.duration_ms, 7_237_482);
        recovered.turn.duration_ms += 1_000;
        writer.append_turn(recovered.clone()).unwrap();
        writer.flush().unwrap();
        assert_eq!(read_only(&path).unwrap().0[0].turn.duration_ms, 7_238_482);
        recovered.turn.status = TurnStatus::Completed;
        writer.append_turn(recovered.clone()).unwrap();
        writer.flush().unwrap();
        drop(writer);
        assert!(compact(&path).unwrap() > 0);
        assert_eq!(
            serde_json::to_value(&read_only(&path).unwrap().0[0]).unwrap(),
            serde_json::to_value(&recovered).unwrap()
        );
    }

    #[test]
    fn legacy_queue_time_requires_an_unexecuted_dependency_failure() {
        let mut failed = turn();
        failed.turn.status = TurnStatus::Error;
        failed.turn.duration_ms = 12 * 3_600_000;
        failed.turn.error = Some(AgentError::new(
            "workflow_error",
            "Uma dependência não foi concluída com sucesso.",
        ));
        for case in 0..4 {
            let mut current = failed.clone();
            match case {
                0 => current.turn.steps.push(Step::default()),
                1 => current.turn.error = Some(AgentError::new("provider_error", "Timeout")),
                2 => current.turn.active_since = Some(1),
                _ => current.turn.status = TurnStatus::Running,
            }
            let mut correction = QueueTimeCorrection::default();
            correction.observe(&current);
            correction.apply(&mut current);
            assert_eq!(current.turn.duration_ms, failed.turn.duration_ms);
            assert_eq!(current.excluded_queue_ms, 0);
        }
    }

    fn long_turn() -> StoredTurn {
        let mut item = turn();
        let output = "ação 🦀\n\"".repeat(512 * 1024);
        item.turn.steps.push(Step {
            tools: vec![ToolCall {
                id: "confirmed".into(),
                name: "read".into(),
                args: json!({"path":"large.txt"}),
                status: "completed".into(),
                output: output.clone(),
                duration_ms: 1,
            }],
            ..Step::default()
        });
        item.wire.extend([
            json!({"type":"function_call","call_id":"confirmed","name":"read","arguments":"{}"}),
            json!({"type":"function_call_output","call_id":"confirmed","output":output}),
        ]);
        assert!(serde_json::to_vec(&item).unwrap().len() > MAX_RECORD);
        item
    }

    #[test]
    fn long_turns_finalize_cancel_and_vacuum_without_losing_results() {
        for status in [TurnStatus::Completed, TurnStatus::Cancelled] {
            let fixture = Fixture::new();
            let path = fixture.root.join("long.jsonl");
            fs::write(&path, "{}\n").unwrap();
            let mut item = long_turn();
            let writer = crate::agent::session_writer::SessionWriter::start(
                path.clone(),
                "long".into(),
                None,
            )
            .unwrap();
            writer.append_turn(item.clone()).unwrap();
            writer.flush().unwrap();
            item.turn.status = status;
            writer.append_turn(item.clone()).unwrap();
            writer.flush().unwrap();
            drop(writer);
            assert!(fs::read(&path)
                .unwrap()
                .split_inclusive(|byte| *byte == b'\n')
                .all(|line| line.len() <= MAX_RECORD));
            let expected = serde_json::to_value(&item).unwrap();
            assert_eq!(
                serde_json::to_value(&load(&path).unwrap()[0]).unwrap(),
                expected
            );
            assert!(compact(&path).unwrap() > 0);
            assert_eq!(
                serde_json::to_value(&load(&path).unwrap()[0]).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn large_deltas_and_interrupted_checkpoints_preserve_uncertain_effects() {
        let fixture = Fixture::new();
        let path = fixture.root.join("long-delta.jsonl");
        fs::write(&path, "{}\n").unwrap();
        let before = turn();
        append(&path, &before).unwrap();
        let mut item = long_turn();
        // A confirmed result must survive, but an unacknowledged write must
        // still require inspection before it can be repeated after recovery.
        item.wire.push(
            json!({"type":"function_call","call_id":"uncertain","name":"write","arguments":"{}"}),
        );
        let (kind, value) = update_event(&before, &item).unwrap().unwrap();
        assert_eq!(kind, "turn_delta");
        assert!(serde_json::to_vec(&value).unwrap().len() > MAX_RECORD);
        append_update(&path, &before, &item).unwrap();
        let recovered = load_for_recovery(&path).unwrap().0.remove(0);
        assert_eq!(
            serde_json::to_value(&recovered).unwrap(),
            serde_json::to_value(&item).unwrap()
        );
        assert_eq!(uncertain_tool_names(&recovered), vec!["write"]);
        assert!(!safe_to_resume(&recovered));
        let interrupted = load(&path).unwrap().remove(0);
        assert_eq!(interrupted.turn.status, TurnStatus::Interrupted);
        assert_eq!(interrupted.wire, item.wire);
        assert_eq!(uncertain_tool_names(&interrupted), vec!["write"]);
        assert_eq!(load(&path).unwrap()[0].wire, item.wire);
    }

    #[test]
    fn writer_retries_a_partial_large_append_without_replaying_its_prefix() {
        let fixture = Fixture::new();
        let path = fixture.root.join("retry-chunks.jsonl");
        fs::write(&path, "{}\n").unwrap();
        let before = turn();
        append(&path, &before).unwrap();
        let writer = crate::agent::session_writer::SessionWriter::start(
            path.clone(),
            "retry-chunks".into(),
            Some(before),
        )
        .unwrap();
        *FAIL_APPEND_PATH
            .get_or_init(|| Mutex::new(None))
            .lock()
            .unwrap() = Some(path.clone());
        let after = long_turn();
        writer.append_turn(after.clone()).unwrap();
        writer.flush().unwrap();
        assert_eq!(
            serde_json::to_value(&read_only(&path).unwrap().0[0]).unwrap(),
            serde_json::to_value(&after).unwrap()
        );
        let mut records = 0;
        scan(&path, 0, |_, _, _| {
            records += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(records, 2);
        assert!(fs::read_dir(&fixture.root).unwrap().any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("retry-chunks.recovery-")));
    }

    #[test]
    fn selected_metadata_reads_valid_chunks_without_deserializing_conversation_payloads() {
        #[derive(Deserialize)]
        struct Options {
            options: TurnOptions,
        }
        #[derive(Deserialize)]
        struct TurnMetadata {
            turn: Options,
        }
        #[derive(Deserialize)]
        struct Metadata {
            data: TurnMetadata,
        }
        let fixture = Fixture::new();
        let path = fixture.root.join("selected-metadata.jsonl");
        fs::write(&path, "{}\n").unwrap();
        let stored = long_turn();
        append_event(&path, "tool_checkpoint", &stored).unwrap();
        append(&path, &stored).unwrap();
        let bytes = fs::read(&path).unwrap();
        let mut choices = Vec::new();
        let end = scan_selected(&path, &["turn_checkpoint"], |kind, bytes| {
            assert_eq!(kind, "turn_checkpoint");
            let metadata: Metadata = serde_json::from_slice(bytes).unwrap();
            choices.push(metadata.data.turn.options);
            Ok(())
        })
        .unwrap();
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].model, stored.turn.options.model);
        assert_eq!(end, bytes.len() as u64);
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn incomplete_chunks_recover_at_the_previous_logical_record() {
        let fixture = Fixture::new();
        let mut before = turn();
        before.turn.status = TurnStatus::Completed;
        let mut after = long_turn();
        after.turn.status = TurnStatus::Completed;
        let framed = event_bytes("turn_checkpoint", &after).unwrap();
        let boundaries: Vec<_> = framed
            .iter()
            .enumerate()
            .filter_map(|(i, byte)| (*byte == b'\n' && i + 1 < framed.len()).then_some(i + 1))
            .chain(std::iter::once(framed.len() - 1))
            .collect();
        for (index, boundary) in boundaries.into_iter().enumerate() {
            let path = fixture.root.join(format!("torn-{index}.jsonl"));
            fs::write(&path, "{}\n").unwrap();
            append(&path, &before).unwrap();
            let valid_end = fs::metadata(&path).unwrap().len();
            open(&path, true)
                .unwrap()
                .write_all(&framed[..boundary])
                .unwrap();
            let original = fs::read(&path).unwrap();
            assert_eq!(
                scan_selected(&path, &["turn_checkpoint"], |_, _| Ok(())).unwrap(),
                valid_end
            );
            assert_eq!(fs::read(&path).unwrap(), original);
            assert_eq!(scan(&path, 0, |_, _, _| Ok(())).unwrap(), valid_end);
            assert_eq!(load(&path).unwrap()[0].wire, before.wire);
            assert_eq!(fs::metadata(&path).unwrap().len(), valid_end);
            let prefix = format!("torn-{index}.recovery-");
            let backup = fs::read_dir(&fixture.root)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|entry| {
                    entry
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(&prefix)
                })
                .unwrap();
            assert_eq!(fs::read(backup).unwrap(), original);
            append(&path, &after).unwrap();
            assert_eq!(load(&path).unwrap()[0].wire, after.wire);
        }
    }

    #[test]
    fn corrupt_or_reordered_chunks_are_preserved_and_rejected() {
        let fixture = Fixture::new();
        let framed = event_bytes("turn_checkpoint", &long_turn()).unwrap();
        let lines: Vec<_> = framed.split_inclusive(|byte| *byte == b'\n').collect();
        for corrupt_digest in [false, true] {
            let path = fixture.root.join(format!("corrupt-{corrupt_digest}.jsonl"));
            let mut bytes = b"{}\n".to_vec();
            for line in &lines {
                let mut record = parse_record(line).unwrap();
                if corrupt_digest {
                    // Consistent metadata across chunks still cannot hide a bad payload.
                    record.data["digest"][0] =
                        json!((record.data["digest"][0].as_u64().unwrap() + 1) % 256);
                } else if record.data["index"] == 1 {
                    record.data["index"] = json!(2);
                }
                bytes.extend(encode_record(&record).unwrap());
            }
            fs::write(&path, &bytes).unwrap();
            assert!(scan_selected(&path, &["turn_checkpoint"], |_, _| Ok(())).is_err());
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert!(load(&path).is_err());
            assert!(compact(&path).is_err());
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn verified_prefix_is_rechecked_before_the_suffix_is_scanned() {
        let fixture = Fixture::new();
        let path = fixture.root.join("verified-prefix.jsonl");
        fs::write(&path, "{\"type\":\"session\"}\n").unwrap();
        let mut item = turn();
        item.turn.status = TurnStatus::Completed;
        append(&path, &item).unwrap();
        let snapshot = scan_snapshot(&path, 0, |_, _, _| Ok(())).unwrap();
        let mut replacement = fs::read(&path).unwrap();
        let changed = replacement
            .iter()
            .position(|byte| *byte == b'R')
            .expect("fixture contains a replaceable byte");
        replacement[changed] = b'W';
        fs::write(&path, replacement).unwrap();

        let mut visited = false;
        let result = scan_snapshot_after_verified_prefix(
            &path,
            snapshot.end,
            &snapshot.fingerprint,
            |_, _, _| {
                visited = true;
                Ok(())
            },
        )
        .unwrap();

        assert!(result.is_none());
        assert!(!visited);
    }

    #[test]
    fn interrupted_mcp_registration_requires_a_new_explicit_decision_on_resume() {
        let mut item = turn();
        item.turn.steps.push(Step {
            tools: vec![ToolCall {
                id: "mcp-proposal".into(),
                name: "jarvis_propose_mcp".into(),
                args: json!({"summary":"Adicionar um MCP"}),
                status: "pending".into(),
                output: String::new(),
                duration_ms: 0,
            }],
            ..Step::default()
        });
        interrupt_tools(&mut item);
        assert_eq!(
            item.turn.steps[0].tools[0].output,
            crate::agent::authoring::cancelled_output()
        );
        assert!(all_tool_results_durable(&item));
        assert!(!safe_to_resume(&item));
        let wire = item.wire.clone();
        interrupt_tools(&mut item);
        assert_eq!(item.wire, wire);
    }

    #[test]
    fn interrupted_claude_previews_keep_paired_calls_without_replacing_confirmed_results() {
        let mut item = turn();
        item.turn.options.executor = crate::claude::Executor::Claude;
        let confirmed = ToolCall {
            id: "confirmed".into(),
            name: "read".into(),
            args: json!({"path":"README.md"}),
            status: "completed".into(),
            output: "Confirmed content".into(),
            duration_ms: 12,
        };
        item.wire.extend([
            json!({"type":"function_call", "call_id":confirmed.id, "name":confirmed.name, "arguments":confirmed.args.to_string()}),
            json!({"type":"function_call_output", "call_id":confirmed.id, "output":confirmed.output}),
        ]);
        let confirmed_wire = item.wire.clone();
        let mut tools = vec![confirmed.clone()];
        for (index, name) in ["ctx_search", "list", "list", "search"]
            .into_iter()
            .enumerate()
        {
            tools.push(ToolCall {
                id: format!("preview-{index}"),
                name: name.into(),
                args: json!({"query":"filters"}),
                status: "pending".into(),
                output: String::new(),
                duration_ms: 0,
            });
        }
        item.turn.steps.push(Step {
            text: "Checking filter references".into(),
            tools,
            ..Step::default()
        });

        interrupt_tools(&mut item);

        assert_eq!(&item.wire[..confirmed_wire.len()], confirmed_wire);
        assert_eq!(
            serde_json::to_value(&item.turn.steps[0].tools[0]).unwrap(),
            serde_json::to_value(&confirmed).unwrap()
        );
        assert_eq!(item.turn.steps[0].text, "Checking filter references");
        for (index, tool) in item.turn.steps[0].tools[1..].iter().enumerate() {
            let call = &item.wire[confirmed_wire.len() + index * 2];
            let output = &item.wire[confirmed_wire.len() + index * 2 + 1];
            assert_eq!(
                call,
                &json!({"type":"function_call", "call_id":tool.id, "name":tool.name, "arguments":tool.args.to_string()})
            );
            assert_eq!(
                output,
                &json!({"type":"function_call_output", "call_id":tool.id, "output":UNKNOWN_TOOL_OUTPUT})
            );
            assert_eq!(tool.status, "error");
        }
        let paired_wire = item.wire.clone();
        interrupt_tools(&mut item);
        assert_eq!(item.wire, paired_wire);
    }

    #[test]
    fn restart_preserves_messages_and_repairs_missing_tool_result_without_execution() {
        let fixture = Fixture::new();
        let path = fixture.root.join("session.jsonl");
        fs::write(&path, "{\"type\":\"session\"}\n").unwrap();
        let mut item = turn();
        item.turn.steps.push(Step {
            text: "Checking".into(),
            tools: vec![ToolCall {
                id: "call-1".into(),
                name: "write".into(),
                args: json!({}),
                status: "running".into(),
                output: String::new(),
                duration_ms: 0,
            }],
            ..Step::default()
        });
        item.wire.push(
            json!({"type":"function_call", "call_id":"call-1", "name":"write", "arguments":"{}"}),
        );
        append(&path, &item).unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].turn.status, TurnStatus::Interrupted);
        assert_eq!(loaded[0].turn.steps[0].text, "Checking");
        assert_eq!(loaded[0].turn.context_window, Some(128_000));
        assert_eq!(loaded[0].wire[2]["call_id"], "call-1");
        let twice = load(&path).unwrap();
        assert_eq!(twice[0].wire.len(), 3);
    }

    #[test]
    fn recovery_loader_keeps_a_running_turn_for_the_runtime_to_assess() {
        let fixture = Fixture::new();
        let path = fixture.root.join("session.jsonl");
        fs::write(&path, "{\"type\":\"session\"}\n").unwrap();
        let mut item = turn();
        item.turn.steps.push(Step {
            tools: vec![ToolCall {
                id: "call-1".into(),
                name: "read".into(),
                args: json!({}),
                status: "completed".into(),
                output: "README".into(),
                duration_ms: 1,
            }],
            ..Step::default()
        });
        item.wire.extend([
            json!({"type":"function_call", "call_id":"call-1", "name":"read", "arguments":"{}"}),
            json!({"type":"function_call_output", "call_id":"call-1", "output":"README"}),
        ]);
        append(&path, &item).unwrap();

        let (recovery, _) = load_for_recovery(&path).unwrap();
        assert_eq!(recovery[0].turn.status, TurnStatus::Running);
        assert!(all_tool_results_durable(&recovery[0]));

        assert_eq!(load(&path).unwrap()[0].turn.status, TurnStatus::Interrupted);
    }
    #[test]
    fn legacy_turn_without_context_window_remains_readable() {
        let mut value = serde_json::to_value(turn()).unwrap();
        let turn = value["turn"].as_object_mut().unwrap();
        turn.remove("contextWindow");
        turn.remove("tasks");
        let stored: StoredTurn = serde_json::from_value(value).unwrap();
        assert_eq!(stored.turn.context_window, None);
        assert!(stored.turn.tasks.is_empty());
    }

    #[test]
    fn harness_evaluation_mcp_intent_survives_compaction_and_journal_reload() {
        let fixture = Fixture::new();
        let path = fixture.root.join("mcp-intent.jsonl");
        fs::write(&path, "{\"type\":\"session\"}\n").unwrap();
        let mut item = turn();
        let intent = crate::mcp::McpIntent {
            mode: crate::mcp::McpIntentMode::Explicit,
            servers: vec![crate::mcp::McpIntentServer {
                id: "notebook-id".into(),
                name: "gemini-notebook-mcp".into(),
            }],
            excluded_servers: vec![crate::mcp::McpIntentServer {
                id: "database-id".into(),
                name: "database".into(),
            }],
        };
        item.mcp_intent = Some(intent.clone());
        append(&path, &item).unwrap();
        append_event(
            &path,
            "compaction_completed",
            &CompletedCompaction {
                context: Checkpoint {
                    through: 0,
                    summary: String::new(),
                    preserved_user: None,
                    preserved_users: vec![],
                    tool_receipts: vec![],
                    count: 1,
                    measured: None,
                },
                event: CompactionEvent {
                    id: "compaction-1".into(),
                    created_at: 2,
                    turn_id: item.turn.id,
                    after_turn: false,
                    automatic: true,
                    tokens_before: 100,
                    tokens_after: 40,
                },
            },
        )
        .unwrap();

        let (turns, extras) = load_all(&path).unwrap();
        assert_eq!(turns[0].mcp_intent, Some(intent));
        assert_eq!(extras.compactions.len(), 1);
        crate::agent::evaluation::assert_runtime_report(
            "mcp-intent-journal-compaction",
            crate::agent::evaluation::RuntimeReport::new(
                "resumed",
                [
                    ("compactions", extras.compactions.len() as u64),
                    ("persistedEvents", 2),
                    ("recoveries", 1),
                    ("servers", 2),
                ],
            ),
        );
    }

    #[test]
    fn incremental_turn_events_grow_with_new_work_instead_of_prior_snapshots() {
        let mut current = turn();
        let initial = serde_json::to_vec(&current).unwrap().len();
        let mut journal_bytes = initial;
        for index in 0..500 {
            let previous = current.clone();
            let call_id = format!("call-{index}");
            current.turn.steps.push(Step {
                text: format!("Step {index}"),
                tools: vec![ToolCall {
                    id: call_id.clone(),
                    name: "read".into(),
                    args: json!({"path":format!("src/{index}.ts")}),
                    status: "completed".into(),
                    output: "x".repeat(256),
                    duration_ms: 1,
                }],
                ..Step::default()
            });
            current.wire.extend([
                json!({"type":"function_call","call_id":call_id,"name":"read","arguments":"{}"}),
                json!({"type":"function_call_output","call_id":call_id,"output":"x".repeat(256)}),
            ]);
            let (kind, value) = update_event(&previous, &current).unwrap().unwrap();
            assert_eq!(kind, "turn_delta");
            journal_bytes += serde_json::to_vec(&Record {
                r#type: kind.into(),
                version: 1,
                data: value,
            })
            .unwrap()
            .len();
        }
        let final_size = serde_json::to_vec(&current).unwrap().len();
        assert!(journal_bytes < final_size * 2);
    }

    #[test]
    fn recovery_replays_every_incremental_event_boundary_and_final_checkpoint() {
        let fixture = Fixture::new();
        let path = fixture.root.join("incremental.jsonl");
        fs::write(&path, "{\"type\":\"session\"}\n").unwrap();
        let mut current = turn();
        append(&path, &current).unwrap();
        for index in 0..5 {
            let previous = current.clone();
            current.turn.steps.push(Step {
                text: format!("Durable {index}"),
                ..Step::default()
            });
            current
                .wire
                .push(json!({"role":"assistant","content":format!("Durable {index}")}));
            append_update(&path, &previous, &current).unwrap();
            let (recovered, _) = load_for_recovery(&path).unwrap();
            assert_eq!(
                serde_json::to_value(&recovered[0]).unwrap(),
                serde_json::to_value(&current).unwrap()
            );
        }
        let previous = current.clone();
        current.turn.status = TurnStatus::Completed;
        append_update(&path, &previous, &current).unwrap();
        let (loaded, _) = read_only(&path).unwrap();
        assert_eq!(
            serde_json::to_value(&loaded[0]).unwrap(),
            serde_json::to_value(&current).unwrap()
        );
    }

    #[test]
    fn later_checkpoint_recovers_a_turn_from_a_superseded_invalid_delta() {
        let fixture = Fixture::new();
        let path = fixture.root.join("superseded-delta.jsonl");
        fs::write(&path, "{\"type\":\"session\"}\n").unwrap();
        let initial = turn();
        append(&path, &initial).unwrap();
        append_event(
            &path,
            "turn_delta",
            &TurnDelta {
                turn_id: initial.turn.id.clone(),
                operations: vec![DeltaOperation::Set {
                    path: vec![
                        DeltaPathPart::Key("turn".into()),
                        DeltaPathPart::Key("steps".into()),
                        DeltaPathPart::Index(0),
                        DeltaPathPart::Key("durationMs".into()),
                    ],
                    value: json!(42),
                }],
            },
        )
        .unwrap();
        assert!(read_only(&path).is_err());

        let mut completed = initial;
        completed.turn.steps.push(Step {
            text: "Resposta preservada".into(),
            duration_ms: 42,
            ..Step::default()
        });
        completed.turn.status = TurnStatus::Completed;
        append(&path, &completed).unwrap();

        let (loaded, _) = read_only(&path).unwrap();
        assert_eq!(loaded[0].turn.status, TurnStatus::Completed);
        assert_eq!(loaded[0].turn.steps[0].text, "Resposta preservada");
        assert_eq!(loaded[0].turn.steps[0].duration_ms, 42);
    }

    #[test]
    fn legacy_cumulative_journal_is_vacuumed_after_validation() {
        let fixture = Fixture::new();
        let path = fixture.root.join("legacy-large.jsonl");
        let header = "{\"type\":\"session\",\"title\":\"Preservado\"}\n";
        fs::write(&path, header).unwrap();
        let mut current = turn();
        current.turn.status = TurnStatus::Completed;
        current.turn.steps.push(Step {
            text: "x".repeat(8 * 1024),
            ..Step::default()
        });
        for index in 0..12 {
            current.turn.duration_ms = index;
            append(&path, &current).unwrap();
        }
        let cumulative_size = fs::metadata(&path).unwrap().len();
        let (loaded, _) = load_all(&path).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), cumulative_size);
        let analysis = analyze(&path).unwrap();
        assert!(analysis.compactable);
        assert_eq!(analysis.repeated_revisions, 11);
        assert!(analysis.amplification_bps > 300);
        assert!(compact(&path).unwrap() > 0);
        let compacted_size = fs::metadata(&path).unwrap().len();
        assert!(compacted_size * 3 < cumulative_size);
        assert_eq!(
            fs::read_to_string(&path).unwrap().lines().next(),
            Some(header.trim())
        );
        assert_eq!(loaded[0].turn.duration_ms, 11);
        assert_eq!(read_only(&path).unwrap().0.len(), 1);
    }

    #[test]
    fn modern_delta_journal_uses_live_state_amplification() {
        let fixture = Fixture::new();
        let path = fixture.root.join("modern-large.jsonl");
        fs::write(&path, "{\"type\":\"session\"}\n").unwrap();
        let mut current = turn();
        current.turn.steps.push(Step {
            text: "x".repeat(32 * 1024),
            ..Step::default()
        });
        append(&path, &current).unwrap();
        for duration in 1..=180 {
            let previous = current.clone();
            current.turn.duration_ms = duration;
            append_update(&path, &previous, &current).unwrap();
        }
        let previous = current.clone();
        current.turn.status = TurnStatus::Completed;
        append_update(&path, &previous, &current).unwrap();

        let before = analyze(&path).unwrap();
        assert!(before.compactable);
        assert_eq!(before.delta_records, 180);
        assert!(before.obsolete_records >= 180);
        assert!(before.recoverable_bytes >= VACUUM_MIN_RECOVERABLE_BYTES);
        compact(&path).unwrap();

        let (loaded, _) = read_only(&path).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].turn.duration_ms, 180);
        assert_eq!(loaded[0].turn.status, TurnStatus::Completed);
        assert!(!analyze(&path).unwrap().compactable);
    }

    #[test]
    fn failed_validated_swap_preserves_the_original_journal() {
        let fixture = Fixture::new();
        let path = fixture.root.join("swap-failure.jsonl");
        fs::write(&path, "{\"type\":\"session\"}\n").unwrap();
        let mut current = turn();
        current.turn.status = TurnStatus::Completed;
        current.turn.steps.push(Step {
            text: "x".repeat(8 * 1024),
            ..Step::default()
        });
        for duration in 0..12 {
            current.turn.duration_ms = duration;
            append(&path, &current).unwrap();
        }
        let original = fs::read(&path).unwrap();
        *FAIL_VACUUM_PATH
            .get_or_init(|| Mutex::new(None))
            .lock()
            .unwrap() = Some(path.clone());

        assert!(compact(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(analyze(&path).unwrap().compactable);
        assert!(!fixture.root.read_dir().unwrap().any(|entry| entry
            .unwrap()
            .path()
            .to_string_lossy()
            .contains("vacuum-")));
    }

    #[test]
    fn incomplete_tail_is_backed_up_but_corrupt_complete_record_is_not_rewritten() {
        let fixture = Fixture::new();
        let path = fixture.root.join("session.jsonl");
        fs::write(&path, "{}\n").unwrap();
        let mut item = turn();
        item.turn.status = TurnStatus::Completed;
        append(&path, &item).unwrap();
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{broken")
            .unwrap();
        let original = fs::read(&path).unwrap();
        assert!(analyze(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(load(&path).unwrap().len(), 1);
        let backup = fs::read_dir(&fixture.root)
            .unwrap()
            .map(|item| item.unwrap().path())
            .find(|item| item.to_string_lossy().contains("recovery-"))
            .unwrap();
        assert_eq!(fs::read(backup).unwrap(), original);
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{broken}\n")
            .unwrap();
        let corrupt = fs::read(&path).unwrap();
        assert!(load(&path).is_err());
        assert!(compact(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), corrupt);
    }
}
