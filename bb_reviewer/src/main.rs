use std::{path::{Path, PathBuf}, str::FromStr};
use clap::Parser;

mod core {
    trait Harness{

    }
}

mod errors {
    pub trait RetriableError: std::error::Error {
        fn is_retriable(&self) -> bool;
    }

    impl RetriableError for AppError {
        fn is_retriable(&self) -> bool {
            match self {
                Self::HttpError(err) => {
                    if let Some(status_code) = err.status() {
                        let code = status_code.as_u16();
                        (code >= 500 && code <= 599) || code == 429    
                    }
                    else{
                        false
                    }
                },
                _ => false, // 4xx типа 400, 403 — твой косяк
            }
        }
    }

    impl From<std::io::Error> for AppError {
        fn from(value: std::io::Error) -> Self {
            AppError::IoError(value)
        }
    }

    impl From<std::string::FromUtf8Error> for AppError {
        fn from(value: std::string::FromUtf8Error) -> Self {
            AppError::FromUtf8Error(value)
        }
    }

    impl From<std::num::ParseIntError> for AppError {
        fn from(value: std::num::ParseIntError) -> Self {
            AppError::ParseIntError(value)
        }
    }

    impl From<reqwest::Error> for AppError {
        fn from(value: reqwest::Error) -> Self {
            AppError::HttpError(value)
        }
    }
    
    impl From<reqwest_middleware::Error> for AppError {
        fn from(value: reqwest_middleware::Error) -> Self {
            AppError::HttpCachedError(value)
        }
    }


    #[derive(thiserror::Error, Debug)]
    pub enum AppError {
        #[error("Again. USE PROPER ADDRESS")]
        IncorrectAddress,
        #[error("I tried too many times. I'm tired. Leave me alone for some time. BAKA!")]
        ExceededAttempts(Box<AppError>),
        #[error("Other HTTP error. You SHOULD know that!")]
        HttpCachedError(reqwest_middleware::Error),
        #[error("Other HTTP error. You SHOULD know that!")]
        HttpError(reqwest::Error),
        #[error("To do something app should be connected to something!")]
        Disconnected,
        #[error("Cant convert output to string")]
        FromUtf8Error(std::string::FromUtf8Error),
        #[error("Filesystem error! I dunno...")]
        IoError(std::io::Error),
        #[error("Your JSON is broken by the way...")]
        JSONIncorrectValue,
        #[error("Problems with YOUR work dir")]
        IncorrectWorkDir,
        #[error("Git log is MESS")]
        GitLogUnexpectedToken,
        #[error("I don't know what it is. Other error! Go and do something with it!")]
        ParseIntError(std::num::ParseIntError),
        #[error("Date too big! U came from future????")]
        DateTooBig,
        #[error("YOUR GIT DOESNT WORKKK!")]
        GitFailure,
        #[error("I can't parse this thing u call a date! Why should I spent time on YOUR mess?")]
        Other,
    }
}

mod utils {
    use std::num::NonZeroUsize;

    use crate::errors::{AppError, RetriableError};
    use reqwest::Response;

    pub async fn async_network_retry<F, Fut>(f: F, attempt_count: NonZeroUsize) -> Result<Response, AppError>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = Result<Response, reqwest_middleware::Error>>,
    {
        let mut backoff = 1;
        let mut i = 1;
        loop{
            let future = f();
            if let Ok(resp) = future.await {
                match resp.error_for_status() {
                    Ok(resp) => return Ok(resp),
                    Err(err) => {
                        let app_err = AppError::from(err);
                        if app_err.is_retriable() {
                            tokio::time::sleep(tokio::time::Duration::from_secs(backoff)).await;
                            backoff *= 2; 
                            i += 1;
                            if i == attempt_count.get(){
                                return Err(AppError::ExceededAttempts(Box::new(app_err)))
                            }
                            continue;
                        } else {
                            return Err(app_err);
                        }
                    }
                }
            } else {
                return Err(AppError::Other);
            }
        }
    }
}

mod bitbucket {
    use std::{num::NonZero, path::PathBuf};

    use crate::errors;
    use reqwest::Client;
    use serde_json::Value;

    use reqwest_middleware::{ClientBuilder, ClientWithMiddleware};
    use http_cache_reqwest::{Cache, CacheMode, CACacheManager, HttpCache, HttpCacheOptions};

    enum BBState {
        Connected { client: ClientWithMiddleware },
        Disconnected {},
    }
    pub struct Bitbucket {
        rest_url: String,
        username: String,
        password: String,
        bb_state: BBState,
    }
    impl Bitbucket {
        pub fn new(rest_url: &str, username: &str, password: &str) -> Bitbucket {
            Bitbucket {
                rest_url: rest_url.to_string(),
                username: username.to_string(),
                password: password.to_string(),
                bb_state: BBState::Disconnected {},
            }
        }
        pub async fn initialize_connection(&mut self) -> Result<(),errors::AppError> {
            let client = ClientBuilder::new(Client::new())
            .with(Cache(HttpCache {
              mode: CacheMode::ForceCache,
              manager: CACacheManager::new(PathBuf::from("/home/refremov/bb_comments_cache/"), false),
              options: HttpCacheOptions::default(),
            }))
            .build();

            //let client = Client::builder().user_agent("curl/7.81.0").build()?;
            crate::utils::async_network_retry(
                || {
                    client
                        .get(&self.rest_url)
                        .basic_auth(&self.username, Some(&self.password))
                        .header("Accept", "*/*")
                        .send()
                },
                NonZero::new(5).unwrap(),
            )
            .await?;
            self.bb_state = BBState::Connected { client };
            Ok(())
        }

        pub async fn call_function(
            &self,
            function_url: &str,
            flags: &str,
        ) -> Result<Vec<Value>, errors::AppError> {
            match &self.bb_state {
                BBState::Connected { client } => {
                    let mut uwu_data = Vec::new();
                    let mut request = self.rest_url.clone()+function_url+"?"+flags;
                    println!("{}",request);
                    loop {
                        let response =
                            crate::utils::async_network_retry(|| client.get(&request)
                            .basic_auth(self.username.clone(), Some(self.password.clone()))
                            .send(), NonZero::new(5).unwrap())
                                .await?;
                        //println!("Headers: {:?}", response.headers());
                        //println!("Status: {}", response.status());
                        let json_data: Value = response.json().await?;
                        
                        if let Some(records) = json_data["values"].as_array() {
                            uwu_data.extend(records.clone());
                        }
                        //println!("{}",json_data);

                        let is_last_page = json_data["isLastPage"].as_bool().ok_or(errors::AppError::JSONIncorrectValue)?;

                        if is_last_page{
                            break;
                        }
                        else{
                            let next_page_start =  json_data["nextPageStart"].as_u64().ok_or(errors::AppError::JSONIncorrectValue)?;
                            request = self.rest_url.clone()+function_url+"?start="+&next_page_start.to_string()+flags;
                            println!("{}",request);
                        }
                    }

                    Ok(uwu_data)
                }
                BBState::Disconnected {} => Err(errors::AppError::Disconnected),
            }
        }
    }
}

mod llm_router{
    
    use std::{collections::HashMap, hash::Hash, path::Path, pin::Pin, process::Stdio, sync::Arc};

    use reqwest::redirect::Action;
    use tokio::{process::Command, sync::Semaphore};
    use utils::llm::{LlmClient, LlmStats};
    pub use utils::llm::LlmError;
    pub struct LLMConfig {
        pub api_base: String,
        pub api_key: String,
        pub model: String,
        pub max_tokens: u32,
        pub temperature: f32,
    }

    pub struct KiloArgs{
        model: String,
        agent: String,
    }


    impl Into<utils::llm::Config> for LLMConfig{
        fn into(self) -> utils::llm::Config {
            utils::llm::Config{
                api_base: self.api_base,
                api_key: self.api_key,
                model: self.model,
                max_tokens: self.max_tokens,
                temperature: self.temperature,
            }
        }
    }

    // stream support
    struct LlmRouter{
        llm_list: HashMap<String,(LlmClient,Arc<LlmStats>)>,
        hermes_list: HashMap<String,(KiloArgs,Arc<LlmStats>)>,
        smf: Semaphore,
    }

    impl LlmRouter{
        pub async fn new(request_depth: usize) -> Self {
            Self{
                llm_list:HashMap::new(),
                hermes_list: HashMap::new(),
                smf: Semaphore::new(request_depth),
            }
        }

        pub async fn add_llm(&mut self,actor: String, config: LLMConfig,stats: Arc<LlmStats>){
            self.llm_list.insert(actor, (LlmClient::new(config.into(), stats.clone()),stats));
        }

        pub async fn generate_llm(&self,actor: &str,system_prompt: &str,user_prompt: &str,) -> Result<String,LlmError>{
            let _ = self.smf.acquire();
            let llm = self.llm_list.get(actor).unwrap();
            llm.0.generate(system_prompt, user_prompt).await
        }

        pub async fn generate_hermes(&self,model: &str, dir: &Path,system_prompt: &str,user_prompt: &str,) -> Result<String,LlmError>{
            let _ = self.smf.acquire();
            //let llm = self.llm_list.get(model).unwrap();
            //llm.0.generate(system_prompt, user_prompt).await
            Ok(String::new())
        }
    }
}

mod pr_manager {

}

mod entity_extractor {

}

mod code_manager {

}

mod learning{
    use crate::{PrRange, config::Config};

    pub async fn run_learning(cfg: &Config, pr_range: PrRange){

    }

}

mod webhook{
    use axum::{
        body::Bytes,
        extract::State,
        http::{HeaderMap, StatusCode},
        routing::post,
        Router,
    };
    use hmac::{Hmac, Mac};
    use serde::Deserialize;
    use sha2::Sha256;
    use std::sync::Arc;
    use log::{info,warn,error};

use crate::config;

    type HmacSha256 = Hmac<Sha256>;

    // --- Конфигурация (секрет для проверки подписи) ---
    #[derive(Clone)]
    struct AppState {
        webhook_secret: Option<Arc<str>>, // None, если проверка не нужна
    }

    // --- Структуры для десериализации payload (упрощённые) ---
    #[derive(Debug, Deserialize)]
    struct WebhookPayload {
        #[serde(rename = "pullRequest")]
        pull_request: PullRequest,

        actor: Actor,

        /// Присутствует только в pr:from_ref_updated.
        #[serde(rename = "previousFromHash")]
        previous_from_hash: Option<String>,
    }

    #[derive(Debug, Deserialize)]
    struct Actor {
        name: String,
        #[serde(rename = "displayName")]
        display_name: String,
        slug: String,
        // emailAddress, id, active, type, links — не нужны, игнорируются
    }

    #[derive(Debug, Deserialize)]
    struct PullRequest {
        id: i64,
        version: i64,
        title: String,

        // В обоих примерах отсутствует, но в реальных payload'ах бывает.
        // Option — страховка на случай, если Bitbucket не пришлёт поле.
        description: Option<String>,

        state: String,
        open: bool,
        closed: bool,
        draft: bool,

        #[serde(rename = "createdDate")]
        created_date: i64,
        #[serde(rename = "updatedDate")]
        updated_date: i64,

        #[serde(rename = "fromRef")]
        from_ref: Ref,

        #[serde(rename = "toRef")]
        to_ref: Ref,

        author: Author,
    }

    #[derive(Debug, Deserialize)]
    struct Ref {
        id: String,
        #[serde(rename = "displayId")]
        display_id: String,
        #[serde(rename = "latestCommit")]
        latest_commit: String,
        repository: Repository,
    }

    #[derive(Debug, Deserialize)]
    struct Repository {
        slug: String,
        id: i64,
        name: String,
        #[serde(rename = "scmId")]
        scm_id: String,
        state: String,
        forkable: bool,
        public: bool,
        project: Project,
    }

    #[derive(Debug, Deserialize)]
    struct Project {
        key: String,
        id: i64,
        name: String,
        public: bool,
        #[serde(rename = "type")]
        project_type: String,
    }

    #[derive(Debug, Deserialize)]
    struct Author {
        user: Actor,
        role: String,
        approved: bool,
        status: String,
    }

    // --- Верификатор подписи (опционально) ---
    struct SignatureVerifier {
        secret: Vec<u8>,
    }

    impl SignatureVerifier {
        fn new(secret: &str) -> Self {
            Self {
                secret: secret.as_bytes().to_vec(),
            }
        }

        /// Проверяет hex-подпись из заголовка (например, `sha256=...`)
        fn verify_hex(&self, payload: &[u8], signature_header: &str) -> bool {
            // Bitbucket может присылать подпись в формате `sha256=<hex>`.
            // Если префикса нет, пытаемся декодировать как есть.
            let sig_hex = signature_header
                .strip_prefix("sha256=")
                .unwrap_or(signature_header);

            let expected = match hex::decode(sig_hex) {
                Ok(bytes) => bytes,
                Err(_) => return false,
            };

            let mut mac = match HmacSha256::new_from_slice(&self.secret) {
                Ok(mac) => mac,
                Err(_) => return false,
            };
            mac.update(payload);

            // Constant-time сравнение для защиты от timing-атак.
            mac.verify_slice(&expected).is_ok()
        }
    }

    // --- Обработчик вебхука ---
    async fn handle_bitbucket_webhook(
        State(state): State<AppState>,
        headers: HeaderMap,
        body: Bytes, // Важно: получаем сырое тело до парсинга JSON
    ) -> StatusCode {
        // 1. Проверяем метод (axum уже гарантирует POST, но для ясности)
        // 2. Извлекаем Event Key
        let event_key = match headers.get("X-Event-Key") {
            Some(value) => match value.to_str() {
                Ok(s) => s,
                Err(_) => {
                    warn!("Invalid X-Event-Key header (non-UTF8)");
                    return StatusCode::BAD_REQUEST;
                }
            },
            None => {
                warn!("Missing X-Event-Key header");
                return StatusCode::BAD_REQUEST;
            }
        };

        info!("Received Bitbucket event: {}", event_key);

        // 3. Фильтруем только интересующие нас события
        if event_key != "pr:opened" && event_key != "pr:from_ref_updated" {
            return StatusCode::OK;
        }

        // 4. (Опционально) Проверка подписи
        if let Some(ref secret) = state.webhook_secret {
            let signature_header = headers
                .get("X-Hub-Signature")
                .and_then(|v| v.to_str().ok());

            match signature_header {
                Some(sig) => {
                    let verifier = SignatureVerifier::new(secret);
                    if !verifier.verify_hex(&body, sig) {
                        warn!("Invalid webhook signature");
                        return StatusCode::UNAUTHORIZED;
                    }
                    info!("Webhook signature verified");
                }
                None => {
                    // Если секрет задан, но заголовка нет — отклоняем.
                    // (В Bitbucket Cloud подпись может не отправляться; тогда
                    //  секрет лучше не задавать, либо ослабить проверку.)
                    warn!("Missing X-Hub-Signature header");
                    return StatusCode::UNAUTHORIZED;
                }
            }
        }

        // 5. Десериализация JSON
        let payload: WebhookPayload = match serde_json::from_slice(&body) {
            Ok(p) => p,
            Err(e) => {
                error!("Failed to parse JSON payload: {}", e);
                return StatusCode::BAD_REQUEST;
            }
        };

        // 6. Извлечение и логирование ключевых полей


        let pr = payload.pull_request;
        let project_name = &pr.from_ref.repository.project.name;
        let project_key = &pr.from_ref.repository.project.key;
        let repo_slug = &pr.from_ref.repository.slug;

        info!(
            "PR #{} in project '{}' ({}) / repo '{}'",
            pr.id, project_name, project_key, repo_slug
        );


        // Всегда возвращаем 200 OK после успешной обработки,
        // чтобы Bitbucket не повторял доставку.
        StatusCode::OK
    }

    pub async fn run_server(cfg: &config::Config){
        // Секрет можно передать через переменную окружения.
        // Если переменная не задана — проверка подписи отключается.
        let webhook_secret = std::env::var("BITBUCKET_WEBHOOK_SECRET").ok();
        let state = AppState {
            webhook_secret: webhook_secret.map(Arc::from),
        };

        if state.webhook_secret.is_some() {
            info!("HMAC signature verification is ENABLED");
        } else {
            info!("HMAC signature verification is DISABLED (set BITBUCKET_WEBHOOK_SECRET to enable)");
        }

        let app = Router::new()
            .route("/webhook/bitbucket", post(handle_bitbucket_webhook))
            .with_state(state);

        let listener = tokio::net::TcpListener::bind("0.0.0.0:3000")
            .await
            .expect("Failed to bind to port 3000");

        info!("Listening on http://0.0.0.0:3000/webhook/bitbucket");
        axum::serve(listener, app)
            .await
            .expect("Server error");
    }
}

//нужно еще бекапить профили куда то?
//нужно научиться импортировать профили и указывать их в параметрах
//надо два конфига: наш и для hermes
mod config{
    use anyhow::{Context, Result};
    use std::path::PathBuf;
    use std::str::FromStr;
    use serde::Deserialize;
    use std::path::Path;

    #[derive(Debug, Deserialize)]
    pub struct Config {
        pub bitbucket: BitbucketConfig,
        #[serde(default)]
        pub jira: Option<JiraConfig>,
        #[serde(default)]
        pub confluence: Option<ConfluenceConfig>,
        // TODO: [scribe] когда разберёмся, что это и как тянуть
    }

    #[derive(Debug, Deserialize)]
    pub struct BitbucketConfig {
        /// Например https://bitbucket.example.com
        pub base_url: String,
        /// Имя env-переменной с username
        pub username_env: String,
        /// Имя env-переменной с api-ключом / PAT
        pub api_key_env: String,
        /// Можно указать несколько репозиториев
        #[serde(default)]
        pub repositories: Vec<Repository>,
    }

    #[derive(Debug, Deserialize, Clone)]
    pub struct Repository {
        /// Project key в Bitbucket Server (напр. "PROJ")
        pub project: String,
        /// Repo slug (напр. "backend")
        pub repo: String,
        /// Необязательная «человеческая» метка для логов
        #[serde(default)]
        pub label: Option<String>,
    }

    impl Repository {
        pub fn display_name(&self) -> String {
            self.label
                .clone()
                .unwrap_or_else(|| format!("{}/{}", self.project, self.repo))
        }
    }

    #[derive(Debug, Deserialize)]
    pub struct JiraConfig {
        pub base_url: String,
        pub username_env: String,
        pub api_key_env: String,
    }

    #[derive(Debug, Deserialize)]
    pub struct ConfluenceConfig {
        pub base_url: String,
        pub username_env: String,
        pub api_key_env: String,
    }

    /// Общий хелпер — тащит пару (username, api_key) из env.
    pub fn read_credentials(username_env: &str, api_key_env: &str) -> Result<(String, String)> {
        let user = std::env::var(username_env)
            .with_context(|| format!("env var {username_env} is not set"))?;
        let key = std::env::var(api_key_env)
            .with_context(|| format!("env var {api_key_env} is not set"))?;
        if user.is_empty() || key.is_empty() {
            anyhow::bail!("credentials from {username_env}/{api_key_env} are empty");
        }
        Ok((user, key))
    }

    impl BitbucketConfig {
        pub fn credentials(&self) -> Result<(String, String)> {
            read_credentials(&self.username_env, &self.api_key_env)
        }
    }

    impl JiraConfig {
        pub fn credentials(&self) -> Result<(String, String)> {
            read_credentials(&self.username_env, &self.api_key_env)
        }
    }

    impl ConfluenceConfig {
        pub fn credentials(&self) -> Result<(String, String)> {
            read_credentials(&self.username_env, &self.api_key_env)
        }
    }

    impl Config {
        pub fn load(path: &Path) -> Result<Self> {
            let raw = std::fs::read_to_string(path)
                .with_context(|| format!("cannot read config at {}", path.display()))?;
            let cfg: Config = toml::from_str(&raw)
                .with_context(|| format!("cannot parse config at {}", path.display()))?;
            Ok(cfg)
        }
    }

}

#[derive(Debug, Clone, Copy)]
pub struct PrRange {
    pub from: u64,
    pub to: u64,
}

impl FromStr for PrRange {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (a, b) = s
            .split_once('-')
            .ok_or_else(|| format!("expected format X-Y, got {s:?}"))?;
        let from = a
            .trim()
            .parse::<u64>()
            .map_err(|e| format!("invalid start of range: {e}"))?;
        let to = b
            .trim()
            .parse::<u64>()
            .map_err(|e| format!("invalid end of range: {e}"))?;
        if from > to {
            return Err(format!("range start ({from}) must be <= end ({to})"));
        }
        Ok(PrRange { from, to })
    }
}

#[derive(Debug, Parser)]
#[command(version, about)]
#[command(group(
    clap::ArgGroup::new("mode")
        .required(true)
        .multiple(false)   // <- взаимоисключающие
        .args(["run_learning", "run_reviewing"])
))]
pub struct Cli {
    /// Путь до TOML-конфига
    #[arg(short, long, default_value = "config.toml")]
    config: PathBuf,

    /// Режим обучения: диапазон PR X-Y (включительно)
    #[arg(long = "run_learning", value_name = "X-Y")]
    run_learning: Option<PrRange>,

    /// Режим ревью
    #[arg(long = "run_reviewing")]
    run_reviewing: bool,
}

#[derive(Debug)]
pub enum Mode {
    Learning(PrRange),
    Reviewing,
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();

    let cfg = config::Config::load(&cli.config).unwrap();

    // Fail fast: тянем креды сразу, чтобы не падать посреди работы.
    let _bb = cfg.bitbucket.credentials().unwrap();
    if let Some(j) = &cfg.jira {
        let _ = j.credentials().unwrap();
    }
    if let Some(c) = &cfg.confluence {
        let _ = c.credentials().unwrap();
    }

    let mode = match (cli.run_learning, cli.run_reviewing) {
        (Some(range), false) => Mode::Learning(range),
        (None, true)        => Mode::Reviewing,
        _ => unreachable!("clap ArgGroup should have enforced exclusivity"),
    };

    match mode {
        Mode::Learning(range) => {
            learning::run_learning(&cfg,range);
        }
        Mode::Reviewing => {
            webhook::run_server(&cfg).await;
        }
    }
}