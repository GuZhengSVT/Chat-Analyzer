use analyzer_core::{Dataset, Job, Report, agent};
use analyzer_provider::{Credentials, Profile};
use analyzer_source::{Query, Scope};
use analyzer_source_import::ImportedSource;
use analyzer_storage::{Collection, Store};
use clap::{Parser, Subcommand};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};

#[derive(Parser)]
#[command(about = "Query and analyze a local Chat Analyzer SQLite library. Results are JSON.")]
struct Cli {
    #[arg(long, value_name = "SQLITE")]
    db: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Import a supported exchange file or readable snapshot.
    Import { path: PathBuf },
    /// List source status, accounts and chats in display order.
    Catalog,
    /// List senders for a JSON array of scopes or the whole library.
    Members {
        #[arg(long)]
        scopes: Option<PathBuf>,
    },
    /// Query local messages. An offset selects a page of up to 40 rows.
    Search {
        #[arg(long)]
        query: PathBuf,
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    /// Pin a chat or favorite a group using its scope JSON file.
    Preferences {
        #[arg(long)]
        scope: PathBuf,
        #[arg(long)]
        pinned: bool,
        #[arg(long)]
        favorite: bool,
    },
    /// List saved model profiles (credentials are managed separately).
    Profiles,
    /// Add or update a model profile from a JSON file.
    SaveProfile { path: PathBuf },
    /// List prompt templates.
    Templates,
    /// List reports, or retrieve one report by ID.
    History { id: Option<String> },
    /// Summarize a JSON query or the last 24 hours of one group.
    Summarize {
        #[arg(long)]
        profile: String,
        #[arg(long, conflicts_with = "group", required_unless_present = "group")]
        query: Option<PathBuf>,
        #[arg(long, value_name = "SCOPE_JSON", required_unless_present = "query")]
        group: Option<PathBuf>,
        #[arg(long, default_value = "")]
        question: String,
    },
    /// Ask the natural-language agent (reads AgentInput JSON including optional prior scope).
    Agent {
        #[arg(long)]
        profile: String,
        #[arg(long)]
        input: PathBuf,
    },
}

type Failure = Box<dyn std::error::Error>;

fn read<T: DeserializeOwned>(path: &Path) -> Result<T, Failure> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn output(value: impl Serialize) -> Result<Value, Failure> {
    Ok(serde_json::to_value(value)?)
}

fn credentials() -> Result<Credentials, Failure> {
    let api_key = env::var("CHAT_ANALYZER_API_KEY").unwrap_or_default();
    let headers = match env::var_os("CHAT_ANALYZER_HEADERS_JSON") {
        Some(path) => read(Path::new(&path))?,
        None => Default::default(),
    };
    Ok(Credentials { api_key, headers })
}

fn profile(store: &Store, id: &str) -> Result<Profile, Failure> {
    store
        .get(Collection::Profiles, id)?
        .ok_or_else(|| "未找到模型配置".into())
}

async fn run(args: Cli) -> Result<Value, Failure> {
    let store = Arc::new(Store::open(&args.db)?);
    match args.command {
        Command::Import { path } => {
            let data = ImportedSource::from_path(&path)?.into_data();
            Ok(json!({"imported":store.save_chat_data(&data, false, || false)?}))
        }
        Command::Catalog => {
            let catalog = store.chat_catalog()?;
            Ok(
                json!({"status":catalog.status,"accounts":catalog.accounts,"conversations":catalog.conversations}),
            )
        }
        Command::Members { scopes } => {
            let scopes: Vec<Scope> = scopes.as_deref().map(read).transpose()?.unwrap_or_default();
            output(store.chat_members(&scopes)?)
        }
        Command::Search { query, offset } => {
            let prepared = Dataset::library(store.clone())?
                .prepare(read(&query)?, &store)
                .await?;
            Ok(json!({"preview": prepared.info, "rows": prepared.page(offset)}))
        }
        Command::Preferences {
            scope,
            pinned,
            favorite,
        } => {
            if !store.set_chat_preferences(&read(&scope)?, pinned, favorite)? {
                return Err("会话不存在，或该会话不支持收藏".into());
            }
            Ok(json!({"pinned":pinned,"favorite":favorite}))
        }
        Command::Profiles => output(store.list::<Profile>(Collection::Profiles)?),
        Command::SaveProfile { path } => {
            let value: Profile = read(&path)?;
            if value.id.trim().is_empty() {
                return Err("模型配置缺少 ID".into());
            }
            value.validate()?;
            store.put(Collection::Profiles, &value.id, &value)?;
            Ok(json!({"id":value.id}))
        }
        Command::Templates => output(analyzer_core::templates(&store)?),
        Command::History { id: Some(id) } => output(
            store
                .get::<Report>(Collection::History, &id)?
                .ok_or("找不到分析报告")?,
        ),
        Command::History { id: None } => {
            let mut reports = store.list::<Report>(Collection::History)?;
            for report in &mut reports {
                report.snapshot = None;
            }
            output(reports)
        }
        Command::Summarize {
            profile: id,
            query,
            group,
            question,
        } => {
            let query: Query = if let Some(path) = group {
                agent::quick_query(read(&path)?, chrono::Utc::now().timestamp_millis())
            } else {
                read(&query.ok_or("请提供查询或群聊范围")?)?
            };
            let prepared = Dataset::library(store.clone())?
                .prepare(query, &store)
                .await?;
            let report = agent::report(
                Arc::new(Job::default()),
                &store,
                Arc::new(prepared),
                profile(&store, &id)?,
                credentials()?,
                question,
            )
            .await?;
            output(report)
        }
        Command::Agent { profile: id, input } => {
            let result = agent::ask(
                Arc::new(Job::default()),
                store.clone(),
                profile(&store, &id)?,
                credentials()?,
                read(&input)?,
            )
            .await?;
            output(result)
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let result = run(Cli::parse()).await.and_then(|value| {
        writeln!(io::stdout().lock(), "{value}")?;
        Ok(())
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
