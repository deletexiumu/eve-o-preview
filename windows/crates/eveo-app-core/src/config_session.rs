// SPDX-License-Identifier: GPL-3.0-or-later
//
// 一次运行里的配置文件：启动时读入、保存、认出外部改动、迁移（docs/design-config-location.md 第 2～4 节）。
// 对应 macOS 的 ConfigSession。只在主线程上用；延迟写盘的计时与后台看文件的线程由应用管。
//
// 记着两样东西：
// - known：最近一次读到或写出的原文，与它不同才算外部改动；
// - persisted：那份原文对应的配置，内存里的配置与它不同才需要保存。
// 不能只比原文：手工编辑的排版与应用写出的不同，读入后会被立即写回；两台不同版本的应用共用一份配置时，
// 会互相写回，没完没了。
//
// 自选文件夹可能是同步盘或 U 盘，那里的文件不新建、不改名：文件不在或读不懂时不写盘，等它恢复。

//! 配置文件的读入、保存、外部改动与迁移。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use eveo_core::config::{ConfigError, encode, normalized};
use eveo_core::model::AppConfig;
use serde_json::Value;

use crate::config_location::{ConfigLocation, LocationKind, LocationRules, same_folder};
use crate::config_store::{
    ConfigWarning, FileOperation, JsonFileConfigStore, StoreError, UTF8_BOM, decode_bytes, default_config,
};

/// 配置文件现在的状态。除了 `Ready` 都会显示在「配置方案」页上。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileState {
    /// 正常。
    Ready,
    /// 自选文件夹里没有配置文件（U 盘没插、网络盘没连上、还没同步下来）。
    Missing,
    /// 内容读不懂，关联值是解析器给的说明（英文，带行列号）。
    Invalid(String),
    /// 来自更新的版本。
    Newer {
        /// 文件里的版本。
        found: i64,
        /// 本版本支持的最高版本。
        supported: i64,
    },
    /// 启动时读或隔离文件失败。
    Unreadable(StoreError),
}

/// 启动时读入的结果。
#[derive(Debug)]
pub struct Opened {
    /// 会话。
    pub session: ConfigSession,
    /// 可直接使用的配置。
    pub config: AppConfig,
    /// 读取过程中的警告。
    pub warnings: Vec<ConfigWarning>,
}

/// 一次保存的结果。
#[derive(Debug, Clone, PartialEq)]
pub enum SaveOutcome {
    /// 没有要写的。
    Unchanged,
    /// 已写入；写之前隔离了读不懂的外部改动时，关联值是它的新位置。
    Saved(Option<PathBuf>),
    /// 文件现在不能写（见 `FileState`），改动只在内存里。
    Held,
    /// 文件已被别的程序改过且内容有效：以它为准，调用方应换上这份配置。
    Adopted(Box<AppConfig>),
    /// 写失败。
    Failed(StoreError),
}

/// 目标文件夹里已有配置时怎么办。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// 还没问过用户。
    Ask,
    /// 使用那份配置。
    UseExisting,
    /// 用当前设置覆盖。
    Overwrite,
}

/// 迁移的结果。
#[derive(Debug, Clone, PartialEq)]
pub enum MoveOutcome {
    /// 已经在那里了。
    AlreadyThere,
    /// 目标文件夹里已有配置，要用户选。
    Conflict,
    /// 已迁移，当前的配置写到了新位置。
    Moved,
    /// 已换到新位置并使用那里的配置，调用方应换上它。
    Switched(Box<AppConfig>),
}

/// 迁移失败的原因。失败时仍用原来的位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveError {
    /// 目标文件夹里的 config.json 不是本应用的，不能覆盖。
    Foreign,
    /// 目标文件夹里的配置读不懂，不能使用，关联值是解析器给的说明。
    Invalid(String),
    /// 目标文件夹里的配置来自更新的版本，不能使用也不能覆盖。
    Newer {
        /// 文件里的版本。
        found: i64,
        /// 本版本支持的最高版本。
        supported: i64,
    },
    /// 读写失败。
    Io(StoreError),
}

/// 一次运行里的配置文件。
#[derive(Debug)]
pub struct ConfigSession {
    /// 位置的规则。
    rules: LocationRules,
    /// 现在的位置。
    location: ConfigLocation,
    /// 现在位置上的文件。
    store: JsonFileConfigStore,
    /// 文件的状态。
    state: FileState,
    /// 内存里的配置是不是从文件来的（或第一次运行的默认值）。不是时不能写，免得默认值盖掉用户的文件。
    loaded: bool,
    /// 最近一次读到或写出的原文。
    known: Option<Vec<u8>>,
    /// `known` 对应的配置；还没写过时为 `None`。
    persisted: Option<AppConfig>,
    /// 写盘计数，与看文件的后台线程共用（见 `config_watch`）。
    writes: Arc<AtomicU64>,
}

/// 文件内容能不能用。
enum Content {
    /// 有效，已迁移到当前版本并校验。
    Valid(Box<AppConfig>),
    /// 读不懂。
    Invalid(String),
    /// 来自更新的版本：文件里的、支持的。
    Newer(i64, i64),
}

impl ConfigSession {
    /// 启动时确定位置并读入配置。`stamp` 是本地时间 `yyyyMMdd-HHmmss`，用在隔离文件名里。
    pub fn open(rules: LocationRules, stamp: &str) -> Opened {
        let location = rules.resolve();
        let mut session = Self {
            store: JsonFileConfigStore::new(location.config_file()),
            rules,
            location,
            state: FileState::Ready,
            loaded: false,
            known: None,
            persisted: None,
            writes: Arc::default(),
        };
        let (config, warnings) = if session.location.kind == LocationKind::Custom {
            (session.open_custom(), Vec::new())
        } else {
            session.open_own(stamp)
        };
        Opened {
            session,
            config: config.unwrap_or_else(|| normalized(default_config()).config),
            warnings,
        }
    }

    /// 读默认或应用文件夹里的配置：不存在时用默认值，损坏时改名隔离（规则见 `JsonFileConfigStore::load`）。
    ///
    /// 认得出是本应用的、只是改错了几个字的文件不隔离：与运行中改坏一样说明哪里有错，改好后全部设置都回来。
    /// 应用自己写盘是原子的，不会留下半个文件，这种情形只可能是手工编辑造成的。
    fn open_own(&mut self, stamp: &str) -> (Option<AppConfig>, Vec<ConfigWarning>) {
        if let Ok(bytes) = fs::read(self.store.path())
            && is_ours(&bytes)
            && let Content::Invalid(detail) = classify(&bytes)
        {
            self.state = FileState::Invalid(detail);
            return (None, Vec::new());
        }
        match self.store.load(stamp) {
            Ok(result) => {
                self.loaded = true;
                // 新建的默认配置还没有文件，persisted 留空，第一次保存时就会写下来。
                self.known = fs::read(self.store.path()).ok();
                self.persisted = self.known.is_some().then(|| result.config.clone());
                (Some(result.config), result.warnings)
            }
            Err(StoreError::NewerSchema { found, supported }) => {
                self.state = FileState::Newer { found, supported };
                (None, Vec::new())
            }
            Err(error) => {
                self.state = FileState::Unreadable(error);
                (None, Vec::new())
            }
        }
    }

    /// 读自选文件夹里的配置：只读，不新建也不改名。
    fn open_custom(&mut self) -> Option<AppConfig> {
        match fs::read(self.store.path()) {
            Ok(bytes) => self.take(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.state = FileState::Missing;
                None
            }
            Err(error) => {
                self.state = FileState::Unreadable(io_error(
                    FileOperation::Read,
                    self.store.path().to_owned(),
                    &error,
                ));
                None
            }
        }
    }

    // MARK: - 只读信息

    /// 现在的位置。
    pub fn location(&self) -> &ConfigLocation {
        &self.location
    }

    /// 内存里的配置是不是从文件来的。为假时用的是默认设置，不会自动写盘。
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// 位置的规则。
    pub fn rules(&self) -> &LocationRules {
        &self.rules
    }

    /// 配置文件的完整路径。
    pub fn path(&self) -> &Path {
        self.store.path()
    }

    /// 文件的状态。
    pub fn state(&self) -> &FileState {
        &self.state
    }

    /// 写盘计数，交给看文件的后台线程。
    pub fn writes(&self) -> Arc<AtomicU64> {
        self.writes.clone()
    }

    /// 配置是否还没保存到文件里。
    pub fn is_dirty(&self, config: &AppConfig) -> bool {
        self.persisted.as_ref() != Some(config)
    }

    // MARK: - 外部改动与保存

    /// 后台线程送来的内容。是有效的外部改动时返回新配置，调用方应换上它。
    pub fn external(&mut self, writes: u64, bytes: Vec<u8>) -> Option<AppConfig> {
        // 读到之后应用又写过盘：这份内容可能是应用自己写之前的，丢弃。
        if writes != self.writes.load(Ordering::SeqCst) {
            return None;
        }
        if self.known.as_ref() == Some(&bytes) {
            // 用户把改坏的文件改回了原样。启动时读失败的情形不会走到这里（那时 known 是空的）。
            self.state = FileState::Ready;
            return None;
        }
        self.take(bytes)
    }

    /// 保存。保存前核对一次文件，不覆盖别的程序刚写进去的改动。
    pub fn save(&mut self, config: &AppConfig, stamp: &str) -> SaveOutcome {
        if !self.is_dirty(config) {
            return SaveOutcome::Unchanged;
        }
        let was_invalid = matches!(self.state, FileState::Invalid(_));
        match fs::read(self.store.path()) {
            Ok(bytes) if self.known.as_ref() != Some(&bytes) => {
                if let Some(external) = self.take(bytes) {
                    return SaveOutcome::Adopted(Box::new(external));
                }
                // 刚刚才发现读不懂：可能正好赶上编辑器写到一半，先不动它。后台线程等文件稳定后会送来内容，
                // 调用方那时再保存一次；仍读不懂才当成改坏了处理。
                if !was_invalid {
                    return SaveOutcome::Held;
                }
            }
            // 与记着的相同：之前若是改坏的，现在已经改回来了。
            Ok(_) => self.state = FileState::Ready,
            // 自选的文件夹整个不见了（U 盘拔了）：等它回来，不在原来的路径上另建一个。
            Err(_) if self.location.kind == LocationKind::Custom && !self.location.folder.is_dir() => {
                self.state = FileState::Missing;
            }
            // 只是文件没了：照常写一份新的（文件夹刚回来、里面却没有文件时也一样，前提是配置读到过）。
            // 其余读不了的情形由写入报错。
            Err(_) => {
                if self.loaded && self.state == FileState::Missing {
                    self.state = FileState::Ready;
                }
            }
        }
        match &self.state {
            FileState::Ready => self.write(config, None),
            // 改坏的文件：自己的文件夹里先存一份副本再写，自选文件夹里等用户改好（别的电脑可能也在用）。
            FileState::Invalid(_) if self.location.kind != LocationKind::Custom => {
                self.overwrite_invalid(config, stamp)
            }
            _ => SaveOutcome::Held,
        }
    }

    /// 用当前配置覆盖读不懂的文件，原文件先复制为 `config.corrupt-<stamp>.json`。
    /// 没有读到过配置时不做：内存里只是默认值，盖上去等于清空用户的设置。
    pub fn overwrite_invalid(&mut self, config: &AppConfig, stamp: &str) -> SaveOutcome {
        if !self.loaded || !matches!(self.state, FileState::Invalid(_)) {
            return SaveOutcome::Held;
        }
        let copy = self.store.quarantine_path(stamp);
        match fs::copy(self.store.path(), &copy) {
            Ok(_) => {
                let outcome = self.write(config, Some(copy.clone()));
                // 没写成时原文件还在原处，副本没有用；不删的话每次重试都会多出一份。
                if matches!(outcome, SaveOutcome::Failed(_)) {
                    let _ = fs::remove_file(&copy);
                }
                outcome
            }
            // 存不下副本就不覆盖，用户改到一半的内容还在原处。
            Err(error) => SaveOutcome::Failed(io_error(FileOperation::Quarantine, copy, &error)),
        }
    }

    /// 写盘并记下写了什么。
    fn write(&mut self, config: &AppConfig, quarantined: Option<PathBuf>) -> SaveOutcome {
        // 写之前与之后各加一次：后台线程在这期间读到的都作废，写完后它会再看到一次变化。
        self.writes.fetch_add(1, Ordering::SeqCst);
        let result = self.store.save(config);
        self.writes.fetch_add(1, Ordering::SeqCst);
        match result {
            Ok(()) => {
                self.remember(encode(config).into_bytes(), config.clone());
                SaveOutcome::Saved(quarantined)
            }
            Err(error) => SaveOutcome::Failed(error),
        }
    }

    /// 收下文件的内容：有效时记住并返回配置，无效时只改状态。
    fn take(&mut self, bytes: Vec<u8>) -> Option<AppConfig> {
        match classify(&bytes) {
            Content::Valid(config) => {
                self.remember(bytes, (*config).clone());
                Some(*config)
            }
            Content::Invalid(detail) => {
                self.state = FileState::Invalid(detail);
                None
            }
            Content::Newer(found, supported) => {
                self.state = FileState::Newer { found, supported };
                None
            }
        }
    }

    /// 文件与内存一致了：记下原文与配置，恢复正常。
    fn remember(&mut self, bytes: Vec<u8>, config: AppConfig) {
        self.known = Some(bytes);
        self.persisted = Some(config);
        self.loaded = true;
        self.state = FileState::Ready;
    }

    // MARK: - 迁移

    /// 把配置迁移到 `target`。调用方要先保存等待中的改动。失败时撤销已做的，仍用原来的位置。
    pub fn move_to(
        &mut self,
        target: &ConfigLocation,
        resolution: Resolution,
        config: &AppConfig,
        stamp: &str,
    ) -> Result<MoveOutcome, MoveError> {
        // 比文件夹而不比记法：同一个文件夹大小写或写法不同时，不能把正在用的配置当成「已有的」。
        if same_folder(&target.folder, &self.location.folder) {
            return Ok(MoveOutcome::AlreadyThere);
        }
        let store = JsonFileConfigStore::new(target.config_file());
        let read_error = |error| MoveError::Io(io_error(FileOperation::Read, target.config_file(), &error));
        let existing = match fs::read(store.path()) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(read_error(error)),
        };
        let adopted = match &existing {
            None => None,
            Some(bytes) => match self.settle(target.kind, resolution, bytes)? {
                Choice::Ask => return Ok(MoveOutcome::Conflict),
                Choice::Use(found) => Some(found),
                Choice::Overwrite => None,
            },
        };
        // 使用已有的：只换位置，那份文件一个字节都不动。
        if let Some(found) = adopted {
            self.rules.commit(target).map_err(|e| commit_error(target, &e))?;
            self.switch(target, store, existing.unwrap_or_default(), (*found).clone());
            return Ok(MoveOutcome::Switched(found));
        }
        if let Err(error) = self.write_target(&store, existing.as_deref(), config, stamp, target) {
            restore(store.path(), existing.as_deref());
            return Err(error);
        }
        self.switch(target, store, encode(config).into_bytes(), config.clone());
        Ok(MoveOutcome::Moved)
    }

    /// 目标文件夹里已有 config.json 时怎么办。
    fn settle(&self, kind: LocationKind, resolution: Resolution, bytes: &[u8]) -> Result<Choice, MoveError> {
        // 回默认位置不用问：那里的是迁出时留下的旧副本，覆盖它（先存一份）。
        // 但现在没有读到配置时，内存里只是默认值，那份旧副本反而是用户的设置，拿来用。
        let resolution = match (kind, self.loaded) {
            (LocationKind::Default, true) => Resolution::Overwrite,
            (LocationKind::Default, false) => Resolution::UseExisting,
            // 同样的道理：不拿默认值覆盖别处有效的设置。界面上这时没有「覆盖」这一项。
            (_, false) if resolution == Resolution::Overwrite => Resolution::Ask,
            _ => resolution,
        };
        // 不是本应用的文件：无论怎么选都不能用、不能动。默认文件夹是本应用自己的，那里的不用怀疑。
        if kind != LocationKind::Default && !is_ours(bytes) {
            return Err(MoveError::Foreign);
        }
        match (resolution, classify(bytes)) {
            // 版本太新的既读不了，也不能用旧版本的内容盖掉。
            (_, Content::Newer(found, supported)) => Err(MoveError::Newer { found, supported }),
            (Resolution::Ask, _) => Ok(Choice::Ask),
            (Resolution::Overwrite, _) => Ok(Choice::Overwrite),
            (Resolution::UseExisting, Content::Valid(config)) => Ok(Choice::Use(config)),
            (Resolution::UseExisting, Content::Invalid(detail)) => Err(MoveError::Invalid(detail)),
        }
    }

    /// 写目标文件并记下新位置：先存副本，再写入，读回核对，最后切换。
    fn write_target(
        &self,
        store: &JsonFileConfigStore,
        existing: Option<&[u8]>,
        config: &AppConfig,
        stamp: &str,
        target: &ConfigLocation,
    ) -> Result<(), MoveError> {
        let failed = |operation, path: &Path, error: &io::Error| {
            MoveError::Io(io_error(operation, path.to_owned(), error))
        };
        if existing.is_some() {
            let copy = store.unique_sibling("replaced", stamp);
            fs::copy(store.path(), &copy).map_err(|e| failed(FileOperation::Backup, &copy, &e))?;
        }
        store.save(config).map_err(MoveError::Io)?;
        // 读回核对：有的网络盘与重定向的文件夹写入「成功」却读不到，这时不能切换过去。
        let written = fs::read(store.path()).map_err(|e| failed(FileOperation::Read, store.path(), &e))?;
        if written != encode(config).as_bytes() {
            let error = io::Error::from(io::ErrorKind::InvalidData);
            return Err(failed(FileOperation::Read, store.path(), &error));
        }
        self.rules.commit(target).map_err(|e| commit_error(target, &e))
    }

    /// 换到新位置。写盘计数换新的，旧位置的后台线程送来的内容不会混进来（调用方应重建那个线程）。
    fn switch(
        &mut self,
        target: &ConfigLocation,
        store: JsonFileConfigStore,
        bytes: Vec<u8>,
        config: AppConfig,
    ) {
        self.location = target.clone();
        self.store = store;
        self.writes = Arc::default();
        self.remember(bytes, config);
    }
}

/// 目标里已有配置时的处理。
enum Choice {
    /// 问用户。
    Ask,
    /// 使用它。
    Use(Box<AppConfig>),
    /// 覆盖它。
    Overwrite,
}

/// 判断内容能不能用。
fn classify(bytes: &[u8]) -> Content {
    match decode_bytes(bytes) {
        Ok(decoded) => Content::Valid(Box::new(normalized(decoded.config).config)),
        Err(ConfigError::NewerSchema { found, supported }) => Content::Newer(found, supported),
        Err(ConfigError::Corrupt(reason)) => Content::Invalid(parser_detail(bytes).unwrap_or(reason)),
    }
}

/// 解析器给的原始说明，如 ``expected `,` or `}` at line 12 column 5``：行列号是改文件的人最需要的。
/// `ConfigError` 里的说明带中文前缀，只适合写日志。
fn parser_detail(bytes: &[u8]) -> Option<String> {
    let text = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    // 先按配置的结构解析，得到带行列号的说明；结构没问题（例如版本号不对）时没有更细的说明。
    let error = serde_json::from_slice::<AppConfig>(text).err()?;
    Some(error.to_string())
}

/// 是不是本应用的配置：有 schemaVersion 与 profiles 两个键。改坏了、解析不了的看原文里有没有这两个词。
fn is_ours(bytes: &[u8]) -> bool {
    let text = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    match serde_json::from_slice::<Value>(text) {
        Ok(value) => value.get("schemaVersion").is_some() && value.get("profiles").is_some(),
        Err(_) => {
            let text = String::from_utf8_lossy(text);
            text.contains("\"schemaVersion\"") && text.contains("\"profiles\"")
        }
    }
}

/// 迁移失败后把目标文件恢复原样：原来有就写回去，原来没有就删掉。恢复不了时没有别的办法，副本还在旁边。
fn restore(path: &Path, existing: Option<&[u8]>) {
    let _ = match existing {
        Some(bytes) => crate::atomic_file::write_atomic(path, bytes, "restore"),
        None => crate::config_location::remove_if_exists(path),
    };
}

/// 记录新位置失败。
fn commit_error(target: &ConfigLocation, error: &io::Error) -> MoveError {
    MoveError::Io(io_error(FileOperation::Write, target.folder.clone(), error))
}

/// 组装一个读写错误。
fn io_error(operation: FileOperation, path: PathBuf, error: &io::Error) -> StoreError {
    StoreError::Io {
        operation,
        path,
        reason: error.to_string(),
    }
}

#[cfg(test)]
#[path = "config_session_tests.rs"]
pub(crate) mod tests;
