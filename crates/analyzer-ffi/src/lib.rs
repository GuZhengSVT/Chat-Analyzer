use analyzer_core::{Dataset, Job, Prepared, Report, RunOptions, Template};
use analyzer_provider::{Credentials, ModelProvider, OpenAiProvider, Part, Profile};
use analyzer_source::{Query, Scope};
use analyzer_source_import::{NativeImport, NativeKind};
use analyzer_storage::{Collection, Store};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    path::Path,
    sync::{Arc, Mutex, OnceLock},
};
use tokio::runtime::{Builder, Runtime};
use zeroize::Zeroizing;

uniffi::setup_scaffolding!();

#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum AppError {
    Failure { message: String },
}

impl std::fmt::Display for AppError {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failure { message } => output.write_str(message),
        }
    }
}

impl std::error::Error for AppError {}

fn fail(error: impl std::fmt::Display) -> AppError {
    AppError::Failure {
        message: error.to_string(),
    }
}

fn decode<T: DeserializeOwned>(json: &str) -> Result<T, AppError> {
    serde_json::from_str(json).map_err(|error| {
        fail(format!(
            "配置格式无效（第 {} 行，第 {} 列）",
            error.line(),
            error.column()
        ))
    })
}

fn encode(value: &impl Serialize) -> Result<String, AppError> {
    serde_json::to_string(value).map_err(|_| fail("无法编码应用数据"))
}

fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("available runtime")
    })
}

#[derive(uniffi::Object)]
pub struct Engine {
    store: Arc<Store>,
}

#[uniffi::export]
impl Engine {
    #[uniffi::constructor]
    pub fn new(database_path: String) -> Result<Arc<Self>, AppError> {
        Ok(Arc::new(Self {
            store: Arc::new(Store::open(Path::new(&database_path)).map_err(fail)?),
        }))
    }

    pub fn load_mock(&self) -> Result<Arc<SourceHandle>, AppError> {
        Ok(Arc::new(SourceHandle {
            dataset: Dataset::mock().map_err(fail)?,
            store: self.store.clone(),
        }))
    }

    pub fn import_file(&self, path: String) -> Result<Arc<SourceHandle>, AppError> {
        Ok(Arc::new(SourceHandle {
            dataset: Dataset::open(Path::new(&path)).map_err(fail)?,
            store: self.store.clone(),
        }))
    }

    pub fn import_native(
        &self,
        path: String,
        platform: String,
        identity: String,
        task: Arc<NativeImportTask>,
    ) -> Result<Arc<SourceHandle>, AppError> {
        let identity = Zeroizing::new(identity);
        let kind = match platform.as_str() {
            "qq" => NativeKind::Qq,
            "wechat" => NativeKind::Wechat,
            _ => return Err(fail("未知的原库类型")),
        };
        Ok(Arc::new(SourceHandle {
            dataset: Dataset::open_native(Path::new(&path), kind, &identity, &task.0)
                .map_err(fail)?,
            store: self.store.clone(),
        }))
    }

    pub fn profiles(&self) -> Result<String, AppError> {
        encode(
            &self
                .store
                .list::<Profile>(Collection::Profiles)
                .map_err(fail)?,
        )
    }

    pub fn save_profile(&self, config: String) -> Result<(), AppError> {
        let profile: Profile = decode(&config)?;
        profile.validate().map_err(fail)?;
        if profile.id.trim().is_empty() || profile.name.trim().is_empty() {
            return Err(fail("请填写配置名称"));
        }
        self.store
            .put(Collection::Profiles, &profile.id, &profile)
            .map_err(fail)
    }

    pub fn delete_profile(&self, id: String) -> Result<(), AppError> {
        self.store.delete(Collection::Profiles, &id).map_err(fail)
    }

    pub fn test_provider(
        &self,
        config: String,
        credentials: String,
        vision: bool,
    ) -> Result<String, AppError> {
        let profile: Profile = decode(&config)?;
        let provider =
            OpenAiProvider::new(profile, &decode::<Credentials>(&credentials)?).map_err(fail)?;
        let mut input = vec![Part::Text(
            if vision {
                "请描述测试图片中的颜色和形状。"
            } else {
                "请回复一条简短的连接确认。"
            }
            .into(),
        )];
        if vision {
            input.push(Part::Image(
                concat!(
                    "data:image/png;base64,",
                    include_str!("../../../fixtures/mock/connection-test.b64")
                )
                .into(),
            ));
        }
        let result = runtime()
            .block_on(provider.complete("这是 Chat Analyzer 的连接测试。", &input, &|_| {}))
            .map_err(fail)?;
        encode(&result)
    }

    pub fn remote_models(&self, config: String, credentials: String) -> Result<String, AppError> {
        let profile: Profile = decode(&config)?;
        let provider =
            OpenAiProvider::new(profile, &decode::<Credentials>(&credentials)?).map_err(fail)?;
        encode(&runtime().block_on(provider.list_models()).map_err(fail)?)
    }

    pub fn templates(&self) -> Result<String, AppError> {
        encode(&analyzer_core::templates(&self.store).map_err(fail)?)
    }

    pub fn save_template(&self, json: String) -> Result<(), AppError> {
        let template: Template = decode(&json)?;
        if template.id.trim().is_empty()
            || template.name.trim().is_empty()
            || template.body.trim().is_empty()
            || template.body.len() > 48_000
        {
            return Err(fail("请填写有效的模板名称与内容"));
        }
        self.store
            .put(Collection::Templates, &template.id, &template)
            .map_err(fail)
    }

    pub fn restore_template(&self, id: String) -> Result<(), AppError> {
        self.store.delete(Collection::Templates, &id).map_err(fail)
    }

    pub fn history(&self) -> Result<String, AppError> {
        let history = self
            .store
            .list::<Report>(Collection::History)
            .map_err(fail)?;
        let summaries = history
            .into_iter()
            .map(|mut report| {
                report.snapshot = None;
                report
            })
            .collect::<Vec<_>>();
        encode(&summaries)
    }

    pub fn load_report(&self, id: String) -> Result<String, AppError> {
        let report = self
            .store
            .get::<Report>(Collection::History, &id)
            .map_err(fail)?
            .ok_or_else(|| fail("找不到分析报告"))?;
        encode(&report)
    }

    pub fn delete_report(&self, id: String) -> Result<(), AppError> {
        self.store.delete(Collection::History, &id).map_err(fail)
    }

    pub fn clear_retries(&self) -> Result<(), AppError> {
        self.store.clear_chunks().map_err(fail)
    }

    pub fn get_setting(&self, id: String) -> Result<Option<String>, AppError> {
        self.store.get(Collection::Settings, &id).map_err(fail)
    }

    pub fn save_setting(&self, id: String, value: String) -> Result<(), AppError> {
        self.store
            .put(Collection::Settings, &id, &value)
            .map_err(fail)
    }
}

#[derive(uniffi::Object)]
pub struct NativeImportTask(NativeImport);

#[uniffi::export]
impl NativeImportTask {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self(NativeImport::default()))
    }

    pub fn cancel(&self) {
        self.0.cancel();
    }
}

#[derive(uniffi::Object)]
pub struct SourceHandle {
    dataset: Dataset,
    store: Arc<Store>,
}

#[uniffi::export]
impl SourceHandle {
    pub fn index(&self, scopes_json: String) -> Result<String, AppError> {
        let scopes: Vec<Scope> = decode(&scopes_json)?;
        encode(&self.dataset.index(&scopes))
    }

    pub fn prepare(&self, query_json: String) -> Result<Arc<PreviewHandle>, AppError> {
        let query: Query = decode(&query_json)?;
        let prepared = runtime()
            .block_on(self.dataset.prepare(query, &self.store))
            .map_err(fail)?;
        Ok(Arc::new(PreviewHandle {
            prepared: Arc::new(prepared),
            store: self.store.clone(),
        }))
    }
}

#[derive(uniffi::Object)]
pub struct PreviewHandle {
    prepared: Arc<Prepared>,
    store: Arc<Store>,
}

#[uniffi::export]
impl PreviewHandle {
    pub fn info(&self) -> Result<String, AppError> {
        encode(&self.prepared.info)
    }

    pub fn previous_report_id(&self) -> Option<String> {
        self.prepared.previous_report_id.clone()
    }

    pub fn page(&self, offset: u32) -> Result<String, AppError> {
        encode(&self.prepared.page(offset as usize))
    }

    pub fn image(&self, row: u32, number: u32) -> Result<Vec<u8>, AppError> {
        self.prepared
            .image(row as usize, number as usize)
            .map_err(fail)
    }

    pub fn start(
        &self,
        config: String,
        credentials: String,
        options: String,
    ) -> Result<Arc<RunHandle>, AppError> {
        let profile: Profile = decode(&config)?;
        let credentials: Credentials = decode(&credentials)?;
        let options: RunOptions = decode(&options)?;
        let job = Arc::new(Job::default());
        let state = Arc::new(Mutex::new(None));
        let run = Arc::new(RunHandle {
            job: job.clone(),
            result: state.clone(),
        });
        let store = self.store.clone();
        let prepared = self.prepared.clone();
        runtime().spawn(async move {
            let result = job
                .run(&store, prepared, profile, credentials, options)
                .await
                .map_err(|error| error.to_string());
            *state.lock().expect("result lock") = Some(result);
        });
        Ok(run)
    }
}

#[derive(uniffi::Object)]
pub struct RunHandle {
    job: Arc<Job>,
    result: Arc<Mutex<Option<Result<Report, String>>>>,
}

#[uniffi::export]
impl RunHandle {
    pub fn progress(&self) -> Result<String, AppError> {
        encode(&self.job.progress())
    }

    pub fn result(&self) -> Result<Option<String>, AppError> {
        let result = self.result.lock().map_err(|_| fail("分析状态不可用"))?;
        match result.as_ref() {
            Some(Ok(report)) => Ok(Some(encode(&report)?)),
            Some(Err(error)) => Err(fail(error)),
            None => Ok(None),
        }
    }

    pub fn cancel(&self) {
        self.job.cancel.cancel();
    }
}

impl Drop for RunHandle {
    fn drop(&mut self) {
        self.job.cancel.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_template_edits_and_restores_builtin() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("app.sqlite3").display().to_string();
        let initial = Engine::new(path.clone()).unwrap();
        initial
            .save_template(
                encode(&Template {
                    id: "general".into(),
                    name: "自定义总结".into(),
                    body: "提取决定及时间".into(),
                })
                .unwrap(),
            )
            .unwrap();
        drop(initial);
        let reopened = Engine::new(path).unwrap();
        assert_eq!(
            decode::<Vec<Template>>(&reopened.templates().unwrap()).unwrap()[0].name,
            "自定义总结"
        );
        reopened.restore_template("general".into()).unwrap();
        assert_eq!(
            decode::<Vec<Template>>(&reopened.templates().unwrap()).unwrap()[0].name,
            "通用聊天总结"
        );
    }
}
