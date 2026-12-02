use analyzer_media::prepare as prepare_image;
use analyzer_prompt::{BRIEF_STYLE, BUILT_INS, DATA_BOUNDARY, render, trim_boilerplate};
use analyzer_provider::{
    Completion, Credentials, ModelProvider, OpenAiProvider, Part, Profile, ProviderError, Usage,
};
use analyzer_source::*;
use analyzer_source_import::{ImportedSource, NativeImport, NativeKind};
use analyzer_storage::{Collection, StorageError, Store};
use chrono::{SecondsFormat, Utc};
use futures_util::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::Path,
    sync::{Arc, Mutex},
    time::Instant,
};
use thiserror::Error;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub mod agent;
mod library;
use library::Library;

const IMAGE_TOKENS: u32 = 1600;
const MAX_IMAGES: usize = 20;
const PREVIEW_LIMIT: usize = 40;
const JOB_TEXT_LIMIT: usize = 48 * 1024;
const CHUNK_GUIDANCE: &str =
    "这是长聊天记录的一部分。为后续合并提取少量有价值的话题、决定和待办，每项用一句。";
const MERGE_GUIDANCE: &str = "把分块要点合成一份简报。去重后只保留最重要的信息，每项只出现一次。";

#[derive(Debug, Error)]
pub enum AnalyzeError {
    #[error(transparent)]
    Source(#[from] SourceError),
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("{0}")]
    Input(&'static str),
    #[error("任务已取消")]
    Cancelled,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Template {
    pub id: String,
    pub name: String,
    pub body: String,
}

pub fn templates(store: &Store) -> Result<Vec<Template>, StorageError> {
    let mut custom: BTreeMap<_, _> = store
        .list::<Template>(Collection::Templates)?
        .into_iter()
        .map(|item| (item.id.clone(), item))
        .collect();
    let mut result = BUILT_INS
        .iter()
        .map(|item| {
            custom.remove(item.id).unwrap_or_else(|| Template {
                id: item.id.into(),
                name: item.name.into(),
                body: item.body.into(),
            })
        })
        .collect::<Vec<_>>();
    result.extend(custom.into_values());
    Ok(result)
}

#[derive(Serialize)]
pub struct SourceIndex {
    pub status: SourceStatus,
    pub accounts: Vec<Account>,
    pub conversations: Vec<Conversation>,
    pub members: Vec<Member>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged)]
enum SavedCheckpoint {
    WithReport {
        position: Position,
        report_id: String,
    },
    PositionOnly(Position),
}

impl SavedCheckpoint {
    fn position(&self) -> &Position {
        match self {
            Self::WithReport { position, .. } | Self::PositionOnly(position) => position,
        }
    }

    fn report_id(&self) -> Option<&str> {
        match self {
            Self::WithReport { report_id, .. } => Some(report_id),
            Self::PositionOnly(_) => None,
        }
    }
}

pub struct Dataset(Arc<dyn ChatSource>);

impl Dataset {
    pub fn library(store: Arc<Store>) -> Result<Self, StorageError> {
        Ok(Self(Arc::new(Library::new(store)?)))
    }

    pub fn mock() -> Result<Self, SourceError> {
        Ok(Self(Arc::new(ImportedSource::mock()?)))
    }

    pub fn open(path: &Path) -> Result<Self, SourceError> {
        Ok(Self(Arc::new(ImportedSource::from_path(path)?)))
    }

    pub fn open_native(
        path: &Path,
        kind: NativeKind,
        identity: &str,
        task: &NativeImport,
    ) -> Result<Self, SourceError> {
        Ok(Self(Arc::new(task.load(kind, path, identity)?)))
    }

    pub fn index(&self, scopes: &[Scope]) -> Result<SourceIndex, SourceError> {
        Ok(SourceIndex {
            status: self.0.detect(),
            accounts: self.0.accounts().to_vec(),
            conversations: self.0.conversations().to_vec(),
            members: self.0.members(scopes)?,
        })
    }

    pub async fn prepare(&self, mut query: Query, store: &Store) -> Result<Prepared, AnalyzeError> {
        query.validate()?;
        query.after = None;
        let key = checkpoint_key(&query, self.0.accounts());
        let previous = if query.since_last {
            store.get::<SavedCheckpoint>(Collection::Checkpoints, &key)?
        } else {
            None
        };
        query.after = previous
            .as_ref()
            .map(|checkpoint| checkpoint.position().clone());
        let mut messages = Vec::new();
        let mut before = None;
        while messages.len() < query.limit as usize {
            let size = (query.limit as usize - messages.len()).min(256);
            let page = self.0.query(&query, before.as_ref(), size).await?;
            messages.extend(page.messages.into_iter().rev());
            before = page.next_before;
            if before.is_none() {
                break;
            }
            tokio::task::yield_now().await;
        }
        if messages.is_empty() {
            return Err(AnalyzeError::Input("没有符合条件的消息"));
        }
        messages.reverse();
        let names: BTreeMap<_, _> = self
            .0
            .conversations()
            .iter()
            .map(|item| (item.scope(), item.name.as_str()))
            .collect();
        let mut images_seen = HashSet::new();
        let entries = messages
            .iter()
            .enumerate()
            .map(|(index, message)| {
                self.entry(
                    index,
                    message,
                    names.get(&message.scope()).copied().unwrap_or("聊天"),
                    &query,
                    &mut images_seen,
                )
            })
            .collect::<Vec<_>>();
        let image_count = entries.iter().map(Entry::image_count).sum::<usize>();
        let participant_count = messages
            .iter()
            .map(|item| (item.source, &item.account_id, &item.sender_id))
            .collect::<HashSet<_>>()
            .len();
        let mut conv_names = BTreeSet::new();
        let mut platforms = BTreeSet::new();
        for message in &messages {
            platforms.insert(message.source.label());
            if let Some(name) = names.get(&message.scope()) {
                conv_names.insert(*name);
            }
        }
        let start = &messages[0];
        let end = messages.last().expect("nonempty");
        let info = Preview {
            message_count: entries.len(),
            participant_count,
            image_count,
            start_time_ms: start.timestamp_ms,
            end_time_ms: end.timestamp_ms,
            estimated_tokens: entries
                .iter()
                .map(|entry| u64::from(entry.tokens(false)))
                .sum(),
        };
        let metadata = BTreeMap::from([
            (
                "platform",
                platforms.into_iter().collect::<Vec<_>>().join("、"),
            ),
            (
                "conversation_name",
                conv_names.into_iter().collect::<Vec<_>>().join("、"),
            ),
            ("start_time", iso(start.timestamp_ms)),
            ("end_time", iso(end.timestamp_ms)),
            ("message_count", info.message_count.to_string()),
            ("participant_count", info.participant_count.to_string()),
            (
                "selected_members",
                messages
                    .iter()
                    .filter(|message| {
                        query.sender_ids.contains(&message.sender_id)
                            || query.senders.iter().any(|person| {
                                person.platform == message.source
                                    && person.account_id == message.account_id
                                    && person.sender_id == message.sender_id
                            })
                    })
                    .map(|message| message.sender_name.as_str())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>()
                    .join("、"),
            ),
            ("image_count", info.image_count.to_string()),
        ]);
        Ok(Prepared {
            info,
            entries,
            metadata,
            checkpoint_key: key,
            previous_report_id: previous
                .as_ref()
                .and_then(SavedCheckpoint::report_id)
                .map(str::to_owned),
            checkpoint: Position::from(end.as_ref()),
        })
    }

    fn entry(
        &self,
        index: usize,
        message: &Message,
        conversation_name: &str,
        query: &Query,
        seen: &mut HashSet<[u8; 32]>,
    ) -> Entry {
        let mut parts = Vec::new();
        let mut image_part =
            |attachment: &AttachmentRef, caption: &Option<String>, parts: &mut Vec<EntryPart>| {
                if query.include_text
                    && let Some(caption) = caption
                {
                    parts.push(EntryPart::Text(caption.clone()));
                }
                if query.include_images {
                    let attachment = self.0.read_attachment(attachment);
                    let key = attachment
                        .data_base64
                        .as_ref()
                        .or(attachment.thumbnail_base64.as_ref())
                        .map(|data| Sha256::digest(data.as_bytes()).into());
                    let duplicate = key.is_some_and(|key| !seen.insert(key));
                    parts.push(EntryPart::Image {
                        attachment,
                        duplicate,
                    });
                }
            };
        match &message.content {
            Content::Text { text } if query.include_text => {
                parts.push(EntryPart::Text(text.clone()))
            }
            Content::System { text } if query.include_system => {
                parts.push(EntryPart::Text(text.clone()))
            }
            Content::Image {
                attachment,
                caption,
            } => image_part(attachment, caption, &mut parts),
            Content::Mixed { parts: mixed } => {
                for part in mixed {
                    match part {
                        ContentPart::Text { text } if query.include_text => {
                            parts.push(EntryPart::Text(text.clone()))
                        }
                        ContentPart::Image {
                            attachment,
                            caption,
                        } => image_part(attachment, caption, &mut parts),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        Entry {
            reference: format!("M{:05}", index + 1),
            message_id: message.id.clone(),
            sender: message.sender_name.clone(),
            conversation_name: conversation_name.to_owned(),
            timestamp_ms: message.timestamp_ms,
            scope: message.scope(),
            reply_to: message.reply_to.clone(),
            parts,
        }
    }
}

fn checkpoint_key(query: &Query, accounts: &[Account]) -> String {
    let account_scope = accounts
        .iter()
        .filter(|account| {
            (query.platforms.is_empty() || query.platforms.contains(&account.platform))
                && query
                    .account_platform
                    .is_none_or(|platform| platform == account.platform)
                && query.account_id.as_ref().is_none_or(|id| id == &account.id)
                && (query.scopes.is_empty()
                    || query.scopes.iter().any(|scope| {
                        scope.platform == account.platform && scope.account_id == account.id
                    }))
        })
        .map(|account| (account.platform, account.id.as_str()))
        .collect::<BTreeSet<_>>();
    let mut scope = serde_json::to_value(query).expect("query has no fallible serialization");
    let scope = scope.as_object_mut().expect("query object");
    for key in [
        "since_last",
        "after",
        "start_time_ms",
        "end_time_ms",
        "limit",
    ] {
        scope.remove(key);
    }
    for value in scope.values_mut() {
        if let Some(items) = value.as_array_mut() {
            items.sort_by_key(|item| item.to_string());
            items.dedup();
        }
    }
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(account_scope, scope)).expect("serializable scope"))
    )
}

fn iso(timestamp: i64) -> String {
    chrono::DateTime::from_timestamp_millis(timestamp)
        .map(|time| time.to_rfc3339_opts(SecondsFormat::Millis, true))
        .unwrap_or_default()
}

#[derive(Clone)]
enum EntryPart {
    Text(String),
    Image {
        attachment: AttachmentRef,
        duplicate: bool,
    },
}

#[derive(Clone)]
struct Entry {
    reference: String,
    message_id: String,
    sender: String,
    conversation_name: String,
    timestamp_ms: i64,
    scope: Scope,
    reply_to: Option<String>,
    parts: Vec<EntryPart>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct PreviewRow {
    pub reference: String,
    pub message_id: String,
    pub sender: String,
    pub timestamp_ms: i64,
    pub scope: Scope,
    pub reply_to: Option<String>,
    pub text: String,
    pub image_count: usize,
}

impl Entry {
    fn row(&self) -> PreviewRow {
        PreviewRow {
            reference: self.reference.clone(),
            message_id: self.message_id.clone(),
            sender: self.sender.clone(),
            timestamp_ms: self.timestamp_ms,
            scope: self.scope.clone(),
            reply_to: self.reply_to.clone(),
            text: self
                .parts
                .iter()
                .filter_map(|part| match part {
                    EntryPart::Text(text) => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n"),
            image_count: self.image_count(),
        }
    }

    fn image_count(&self) -> usize {
        self.parts
            .iter()
            .filter(|part| matches!(part, EntryPart::Image { .. }))
            .count()
    }

    fn sendable_images(&self) -> usize {
        self.parts
            .iter()
            .filter(|part| {
                matches!(part, EntryPart::Image { attachment, duplicate: false }
             if attachment.data_base64.is_some() || attachment.thumbnail_base64.is_some())
            })
            .count()
    }

    fn tokens(&self, skip: bool) -> u32 {
        let overhead = 44
            + estimate(&self.sender)
            + estimate(&self.message_id)
            + estimate(&self.scope.conversation_id)
            + estimate(self.reply_to.as_deref().unwrap_or_default());
        self.parts.iter().fold(overhead, |cost, part| {
            cost.saturating_add(match part {
                EntryPart::Text(text) => estimate(text) + 6,
                EntryPart::Image {
                    attachment,
                    duplicate: false,
                } if !skip
                    && (attachment.data_base64.is_some()
                        || attachment.thumbnail_base64.is_some()) =>
                {
                    IMAGE_TOKENS + 12
                }
                EntryPart::Image { .. } => 12,
            })
        })
    }
}

fn estimate(text: &str) -> u32 {
    // A conservative heuristic for common Chinese and English in the absence of a tokenizer.
    text.len().div_ceil(2).min(u32::MAX as usize) as u32
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Preview {
    pub message_count: usize,
    pub participant_count: usize,
    pub image_count: usize,
    pub start_time_ms: i64,
    pub end_time_ms: i64,
    pub estimated_tokens: u64,
}

pub struct Prepared {
    pub info: Preview,
    pub previous_report_id: Option<String>,
    entries: Vec<Entry>,
    metadata: BTreeMap<&'static str, String>,
    checkpoint_key: String,
    checkpoint: Position,
}

impl Prepared {
    pub fn page(&self, offset: usize) -> Vec<PreviewRow> {
        self.entries
            .iter()
            .skip(offset)
            .take(PREVIEW_LIMIT)
            .map(Entry::row)
            .collect()
    }

    pub fn image(&self, row: usize, number: usize) -> Result<Vec<u8>, AnalyzeError> {
        let attachment = self
            .entries
            .get(row)
            .and_then(|entry| {
                entry
                    .parts
                    .iter()
                    .filter_map(|part| match part {
                        EntryPart::Image { attachment, .. } => Some(attachment),
                        _ => None,
                    })
                    .nth(number)
            })
            .ok_or(AnalyzeError::Input("此处没有图片"))?;
        prepare_image(
            attachment.data_base64.as_deref(),
            attachment.thumbnail_base64.as_deref(),
            480,
        )
        .map(|image| image.jpeg)
        .map_err(|_| AnalyzeError::Input("图片缺失、过大或无法解码"))
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct RunOptions {
    pub template: String,
    pub instruction: String,
    pub previous_report: Option<String>,
    pub skip_images: bool,
    pub save_snapshot: bool,
    pub concurrency: usize,
    pub retry: bool,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Report {
    pub id: String,
    pub completed_ms: i64,
    pub profile_name: String,
    pub model: String,
    pub text: String,
    pub preview: Preview,
    pub usage: Usage,
    pub requests: u32,
    pub reused_chunks: u32,
    pub duration_ms: u64,
    pub cost: Option<f64>,
    pub currency: Option<String>,
    pub snapshot: Option<Vec<PreviewRow>>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Pending,
    Reading,
    Preparing,
    Analyzing,
    Merging,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Clone, Serialize)]
pub struct Progress {
    pub stage: Stage,
    pub completed: usize,
    pub total: usize,
    pub text: String,
    pub error: Option<String>,
}

pub struct Job {
    pub cancel: CancellationToken,
    progress: Mutex<Progress>,
}

impl Default for Job {
    fn default() -> Self {
        Self {
            cancel: CancellationToken::new(),
            progress: Mutex::new(Progress {
                stage: Stage::Pending,
                completed: 0,
                total: 0,
                text: String::new(),
                error: None,
            }),
        }
    }
}

impl Job {
    pub fn progress(&self) -> Progress {
        self.progress.lock().expect("progress lock").clone()
    }

    fn stage(&self, stage: Stage, total: usize) {
        *self.progress.lock().expect("progress lock") = Progress {
            stage,
            completed: 0,
            total,
            text: String::new(),
            error: None,
        };
    }

    fn text(&self, delta: &str) {
        let mut progress = self.progress.lock().expect("progress lock");
        if progress.text.len() + delta.len() <= JOB_TEXT_LIMIT {
            progress.text.push_str(delta);
        }
    }

    fn finished_block(&self) {
        self.progress.lock().expect("progress lock").completed += 1;
    }

    fn check(&self) -> Result<(), AnalyzeError> {
        if self.cancel.is_cancelled() {
            Err(AnalyzeError::Cancelled)
        } else {
            Ok(())
        }
    }

    pub async fn run(
        self: &Arc<Self>,
        store: &Store,
        prepared: Arc<Prepared>,
        profile: Profile,
        credentials: Credentials,
        options: RunOptions,
    ) -> Result<Report, AnalyzeError> {
        self.run_with_usage(store, prepared, profile, credentials, options, vec![])
            .await
    }

    async fn run_with_usage(
        self: &Arc<Self>,
        store: &Store,
        prepared: Arc<Prepared>,
        profile: Profile,
        credentials: Credentials,
        options: RunOptions,
        usage: Vec<Completion>,
    ) -> Result<Report, AnalyzeError> {
        let result = self
            .run_inner(store, prepared, profile, credentials, options, usage)
            .await;
        let mut progress = self.progress.lock().expect("progress lock");
        match &result {
            Ok(_) => {
                progress.stage = Stage::Completed;
                progress.completed = progress.total;
            }
            Err(error) => {
                progress.stage = if matches!(error, AnalyzeError::Cancelled) {
                    Stage::Cancelled
                } else {
                    Stage::Failed
                };
                progress.error = Some(error.to_string());
            }
        }
        result
    }

    async fn run_inner(
        self: &Arc<Self>,
        store: &Store,
        data: Arc<Prepared>,
        profile: Profile,
        credentials: Credentials,
        options: RunOptions,
        mut fresh: Vec<Completion>,
    ) -> Result<Report, AnalyzeError> {
        let start = Instant::now();
        self.stage(Stage::Reading, 0);
        self.check()?;
        let provider = OpenAiProvider::new(profile.clone(), &credentials)?;
        if !profile.vision
            && !options.skip_images
            && data.entries.iter().any(|entry| entry.sendable_images() > 0)
        {
            return Err(AnalyzeError::Input(
                "模型未启用图片能力。请选择跳过图片或切换模型",
            ));
        }
        if options.template.trim().is_empty()
            || options.template.len() > 48_000
            || options.instruction.len() > 128_000
        {
            return Err(AnalyzeError::Input("请填写有效的模板和附加要求"));
        }
        self.stage(Stage::Preparing, 0);
        let mut variables = data.metadata.clone();
        variables.insert(
            "conversation_name",
            "见分析范围中的 conversation_name".into(),
        );
        variables.insert("selected_members", "见分析范围中的 selected_members".into());
        variables.insert("messages", "见后续聊天数据及图片".into());
        variables.insert("user_instruction", options.instruction.clone());
        let mut prompt = format!(
            "{DATA_BOUNDARY}\n\n{}",
            render(&options.template, &variables)
        );
        let brief = BUILT_INS
            .iter()
            .any(|template| template.body.trim() == options.template.trim());
        if brief {
            prompt.push('\n');
            prompt.push_str(BRIEF_STYLE);
        }
        if !options.instruction.trim().is_empty()
            && !options.template.contains("{{user_instruction}}")
        {
            prompt.push_str("\n\n附加要求：");
            prompt.push_str(&options.instruction);
        }
        let metadata = serde_json::json!({
            "analysis_scope": data.metadata,
            "previous_report_data": options.previous_report
        })
        .to_string();
        let reserve = profile
            .max_output_tokens
            .unwrap_or_else(|| (profile.context_window / 4).min(2048));
        let fixed = reserve
            .saturating_add(estimate(&prompt))
            .saturating_add(estimate(&metadata))
            .saturating_add(estimate(CHUNK_GUIDANCE))
            .saturating_add(100);
        let budget = profile
            .context_window
            .checked_sub(fixed)
            .filter(|budget| *budget > 0)
            .ok_or(AnalyzeError::Input("模型上下文不足以容纳提示词与预留输出"))?;
        let ranges = plan(&data.entries, budget, options.skip_images)?;
        let fingerprint = fingerprint(&data, &profile, &prompt, &metadata, options.skip_images);
        let many = ranges.len() > 1;
        self.stage(Stage::Analyzing, ranges.len());
        let chunk_prompt = if many {
            format!("{prompt}\n{CHUNK_GUIDANCE}")
        } else {
            prompt.clone()
        };
        let mut completed = Vec::new();
        let mut work = stream::iter(ranges.into_iter().enumerate().map(|(index, range)| {
            let data = data.clone();
            let provider = &provider;
            let fingerprint = &fingerprint;
            let chunk_prompt = &chunk_prompt;
            let metadata = &metadata;
            async move {
                self.check()?;
                if options.retry
                    && let Some(completion) = store.chunk(fingerprint, index)?
                {
                    self.finished_block();
                    return Ok((index, completion, true));
                }
                let parts = tokio::task::spawn_blocking({
                    let cancel = self.cancel.clone();
                    let metadata = metadata.clone();
                    move || to_parts(&data.entries[range], metadata, options.skip_images, &cancel)
                })
                .await
                .map_err(|_| AnalyzeError::Input("图片准备线程异常"))??;
                let job = self.clone();
                let update = move |delta: &str| {
                    if !many {
                        job.text(delta);
                    }
                };
                let completion = tokio::select! {
                    biased;
                    _ = self.cancel.cancelled() => return Err(AnalyzeError::Cancelled),
                    result = provider.complete(chunk_prompt, &parts, &update) => result?,
                };
                store.put_chunk(fingerprint, index, &completion)?;
                self.finished_block();
                Ok::<_, AnalyzeError>((index, completion, false))
            }
        }))
        .buffer_unordered(options.concurrency.clamp(1, 4));
        while let Some(result) = work.next().await {
            completed.push(result?);
        }
        completed.sort_by_key(|(index, _, _)| *index);
        let mut reused_chunks = 0;
        let mut summaries = Vec::new();
        for (_, completion, reused) in completed {
            if reused {
                reused_chunks += 1;
            } else {
                fresh.push(completion.clone());
            }
            summaries.push(completion.text);
        }
        let text = if many {
            self.stage(Stage::Merging, 1);
            let merge_prompt = format!("{prompt}\n{MERGE_GUIDANCE}");
            let allowance = profile.context_window.saturating_sub(
                reserve
                    .saturating_add(estimate(&merge_prompt))
                    .saturating_add(100),
            );
            while summaries.len() > 1 {
                let groups = merge_groups(summaries, allowance)?;
                let mut next = Vec::with_capacity(groups.len());
                let last_round = groups.len() == 1;
                for group in groups {
                    if group.len() == 1 && !last_round {
                        next.extend(group);
                        continue;
                    }
                    let inputs = vec![Part::Text(
                        serde_json::to_string(&group).expect("summary JSON"),
                    )];
                    let job = self.clone();
                    let update = move |delta: &str| {
                        if last_round {
                            job.text(delta);
                        }
                    };
                    let completion = tokio::select! {
                        biased;
                        _ = self.cancel.cancelled() => return Err(AnalyzeError::Cancelled),
                        result = provider.complete(&merge_prompt, &inputs, &update) => result?,
                    };
                    next.push(completion.text.clone());
                    fresh.push(completion);
                }
                summaries = next;
            }
            summaries
                .pop()
                .ok_or(AnalyzeError::Input("综合分析结果为空"))?
        } else {
            summaries.pop().ok_or(AnalyzeError::Input("分析结果为空"))?
        };
        self.check()?;
        let text = if brief { trim_boilerplate(&text) } else { text };
        let usage = total_usage(&fresh);
        let report = Report {
            id: Uuid::new_v4().to_string(),
            completed_ms: Utc::now().timestamp_millis(),
            profile_name: profile.name,
            model: profile.model,
            text,
            preview: data.info.clone(),
            usage: usage.clone(),
            requests: fresh.iter().map(|completion| completion.requests).sum(),
            reused_chunks,
            duration_ms: start.elapsed().as_millis() as u64,
            cost: profile
                .prices
                .as_ref()
                .and_then(|prices| prices.estimate(&usage)),
            currency: profile.prices.map(|prices| prices.currency),
            snapshot: options
                .save_snapshot
                .then(|| data.entries.iter().map(Entry::row).collect()),
        };
        let last = store.get::<SavedCheckpoint>(Collection::Checkpoints, &data.checkpoint_key)?;
        let latest = last
            .filter(|saved| saved.position().order_key() > data.checkpoint.order_key())
            .unwrap_or_else(|| SavedCheckpoint::WithReport {
                position: data.checkpoint.clone(),
                report_id: report.id.clone(),
            });
        store.finish(
            &fingerprint,
            &report.id,
            &report,
            &data.checkpoint_key,
            &latest,
        )?;
        Ok(report)
    }
}

fn fingerprint(
    data: &Prepared,
    profile: &Profile,
    prompt: &str,
    metadata: &str,
    skip: bool,
) -> String {
    let mut hash = Sha256::new();
    hash.update(b"chat-analyzer-analysis-v1");
    hash.update(serde_json::to_vec(profile).expect("profile JSON"));
    hash.update(prompt.as_bytes());
    hash.update(metadata.as_bytes());
    hash.update([u8::from(skip)]);
    for entry in &data.entries {
        hash.update(serde_json::to_vec(&entry.row()).expect("message JSON"));
        hash.update(Sha256::digest(entry.conversation_name.as_bytes()));
        for part in &entry.parts {
            match part {
                EntryPart::Text(text) => {
                    hash.update([0]);
                    hash.update(Sha256::digest(text.as_bytes()));
                }
                EntryPart::Image {
                    attachment,
                    duplicate,
                } => {
                    hash.update([1, u8::from(*duplicate)]);
                    for value in [&attachment.data_base64, &attachment.thumbnail_base64] {
                        hash.update(Sha256::digest(
                            value.as_deref().unwrap_or_default().as_bytes(),
                        ));
                    }
                }
            }
        }
    }
    format!("{:x}", hash.finalize())
}

fn plan(
    entries: &[Entry],
    budget: u32,
    skip: bool,
) -> Result<Vec<std::ops::Range<usize>>, AnalyzeError> {
    let mut ranges = Vec::new();
    let mut start = 0;
    while start < entries.len() {
        let mut end = start;
        let mut tokens = 0;
        let mut images = 0;
        while end < entries.len() {
            let cost = entries[end].tokens(skip);
            let image_count = if skip {
                0
            } else {
                entries[end].sendable_images()
            };
            if cost > budget || image_count > MAX_IMAGES {
                return Err(AnalyzeError::Input(
                    "单条消息超过模型上下文或图片上限，请缩小筛选范围或更换模型",
                ));
            }
            if tokens + cost > budget || images + image_count > MAX_IMAGES {
                break;
            }
            if end > start + 1
                && tokens > budget / 2
                && entries[end].timestamp_ms - entries[end - 1].timestamp_ms >= 20 * 60 * 1000
            {
                break;
            }
            tokens += cost;
            images += image_count;
            end += 1;
        }
        ranges.push(start..end);
        let overlap = end < entries.len()
            && end > start + 1
            && entries[end - 1].tokens(skip) + entries[end].tokens(skip) <= budget
            && (skip
                || entries[end - 1].sendable_images() + entries[end].sendable_images()
                    <= MAX_IMAGES);
        start = if overlap { end - 1 } else { end };
    }
    Ok(ranges)
}

fn to_parts(
    entries: &[Entry],
    metadata: String,
    skip: bool,
    cancel: &CancellationToken,
) -> Result<Vec<Part>, AnalyzeError> {
    let mut result = vec![Part::Text(metadata)];
    let mut sent = HashSet::<[u8; 32]>::new();
    for entry in entries {
        if cancel.is_cancelled() {
            return Err(AnalyzeError::Cancelled);
        }
        result.push(Part::Text(serde_json::json!({
            "reference":entry.reference,"message_id":entry.message_id,"sender":entry.sender,
            "time":iso(entry.timestamp_ms),"conversation":entry.conversation_name,"platform":entry.scope.platform.label(),
            "reply_to":entry.reply_to
        }).to_string()));
        for part in &entry.parts {
            if cancel.is_cancelled() {
                return Err(AnalyzeError::Cancelled);
            }
            let mut push_text = |text: &str| result.push(Part::Text(text.to_owned()));
            match part {
                EntryPart::Text(text) => result.push(Part::Text(
                    serde_json::json!({"message_text":text}).to_string(),
                )),
                EntryPart::Image { .. } if skip => push_text("［图片按用户设置跳过］"),
                EntryPart::Image {
                    duplicate: true, ..
                } => push_text("［重复图片，保留消息位置］"),
                EntryPart::Image { attachment, .. } => match prepare_image(
                    attachment.data_base64.as_deref(),
                    attachment.thumbnail_base64.as_deref(),
                    1536,
                ) {
                    Ok(image) if sent.insert(Sha256::digest(&image.jpeg).into()) => {
                        result.push(Part::Image(image.data_url()))
                    }
                    Ok(_) => push_text("［重复图片，保留消息位置］"),
                    Err(_) => push_text("［图片缺失、超限或不可读取］"),
                },
            }
        }
    }
    Ok(result)
}

fn merge_groups(items: Vec<String>, budget: u32) -> Result<Vec<Vec<String>>, AnalyzeError> {
    let count = items.len();
    let mut groups: Vec<Vec<String>> = vec![Vec::new()];
    let mut tokens = 0;
    for item in items {
        let serialized = serde_json::to_string(&item).expect("string JSON");
        let cost = estimate(&serialized).saturating_add(10);
        if cost > budget {
            return Err(AnalyzeError::Input(
                "中间摘要超过合并容量，请减少最大输出或增大上下文",
            ));
        }
        if tokens + cost > budget {
            groups.push(Vec::new());
            tokens = 0;
        }
        groups.last_mut().expect("group exists").push(item);
        tokens += cost;
    }
    if groups.len() >= count {
        return Err(AnalyzeError::Input(
            "中间摘要无法合并，请减少最大输出或增大上下文",
        ));
    }
    Ok(groups)
}

fn total_usage(completed: &[Completion]) -> Usage {
    let sum_known = |field: fn(&Usage) -> Option<u64>| {
        if completed.is_empty() {
            return None;
        }
        completed.iter().try_fold(0u64, |total, completion| {
            total.checked_add(field(&completion.usage)?)
        })
    };
    Usage {
        input_tokens: sum_known(|usage| usage.input_tokens),
        cached_input_tokens: sum_known(|usage| usage.cached_input_tokens),
        output_tokens: sum_known(|usage| usage.output_tokens),
        reasoning_tokens: sum_known(|usage| usage.reasoning_tokens),
    }
}
