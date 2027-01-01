// SPDX-License-Identifier: GPL-3.0-or-later
//
// 配置文件与应用之间的连接（docs/design-config-location.md）：启动时读入、延迟写盘、读回外部改动，
// 以及「配置方案」页里「配置文件」一节的编辑与迁移。规则都在 eveo_app_core::config_session，
// 这里管计时、后台看文件的线程、选择文件夹的窗口，并把结果交给协调器与界面。
// 换上别处来的配置（外部改动、使用目标文件夹里已有的）与用户在设置窗口里改一样，都以 ConfigEdited 交给协调器。

//! 配置文件的读写、编辑与迁移。

use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use eveo_app_core::Event;
use eveo_app_core::config_location::{AppFolderProblem, ConfigLocation, LocationKind, LocationRules};
use eveo_app_core::config_session::{
    ConfigSession, FileState, MoveError, MoveOutcome, Opened, Resolution, SaveOutcome,
};
use eveo_app_core::config_store::{ConfigWarning, FileOperation, StoreError};
use eveo_app_core::config_watch::ConfigWatcher;
use eveo_app_core::log::{self, Logger};
use eveo_app_core::paths::DataPaths;
use eveo_app_core::state_store::StateStore;
use eveo_core::config::one_time_defaults;
use eveo_core::model::AppConfig;
use eveo_l10n::ConfigFileOperation;
use eveo_platform_win::events::local_timestamp;
use eveo_platform_win::folder_dialog::FolderDialog;
use eveo_platform_win::update::folder_writable;
use eveo_ui::config_file::{AppFolder, ConfigFileView, FileProblem, MoveFailure, Notice, Outcome};
use slint::ComponentHandle;

use super::{App, Input, Runtime, logging, post, shell, window_hwnd};

/// 日志的类别。路径都去掉用户目录再写。
const LOG: Logger = Logger::new("Config");
/// 配置改动后延迟多久写盘，连续改动合并成一次（与 macOS 的 ConfigController 相同）。
const SAVE_DELAY: Duration = Duration::from_millis(500);
/// 写盘失败后多久重试。
const RETRY_DELAY: Duration = Duration::from_secs(5);

/// 「配置文件」一节发给应用的输入。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ConfigFileInput {
    /// 用记事本打开。
    Edit,
    /// 在资源管理器里显示。
    Reveal,
    /// 迁移到应用所在文件夹。
    MoveToAppFolder,
    /// 选择一个文件夹再迁移。
    ChooseFolder,
    /// 恢复默认位置。
    RestoreDefault,
    /// 选中的文件夹里已有配置时的选择。
    Resolve(Resolution),
    /// 取消迁移。
    CancelConflict,
    /// 用当前设置覆盖改坏的文件。
    OverwriteBroken,
}

/// 配置文件的运行状态。
#[derive(Debug)]
pub(super) struct ConfigFile {
    /// 位置、内容与规则。
    session: ConfigSession,
    /// 后台看着文件的线程；建不出来时为 `None`，只是不会自动读回外部改动。
    watcher: Option<ConfigWatcher>,
    /// 下次写盘的时刻。
    save_at: Option<Instant>,
    /// 最近一次写盘失败的原因；写成功后清掉。
    save_error: Option<StoreError>,
    /// 启动时文件已损坏，隔离到了这里。
    quarantined: Option<PathBuf>,
    /// 开着的选择窗口。
    dialog: Option<FolderDialog>,
    /// 等用户决定的迁移目标：那里已有配置。
    conflict: Option<ConfigLocation>,
    /// 上一次操作的结果。
    outcome: Option<Outcome>,
    /// 应用所在的文件夹能不能放配置。要真的写一次文件才知道，第一次显示时试一次。
    app_folder_problem: OnceCell<Option<AppFolderProblem>>,
}

impl ConfigFile {
    /// 启动时确定位置并读入。返回配置与是不是第一次运行。
    pub(super) fn open(paths: &DataPaths) -> (Self, AppConfig, bool) {
        let app_folder = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_owned));
        // 取不到 exe 的位置时（极少见）只是没有「应用所在文件夹」这一项，其余照常。
        let rules = LocationRules::new(paths.roaming.clone(), app_folder);
        let Opened {
            session,
            config,
            warnings,
        } = ConfigSession::open(rules, &local_timestamp());
        LOG.info(format_args!(
            "配置文件：{:?}，{}",
            session.location().kind,
            path_text(session.path())
        ));
        log_state(session.state());
        warnings.iter().for_each(logging::config_warning);
        // 文件不存在时读入会给出这条警告；协调器据它决定要不要打开设置窗口。
        let first_run = warnings.contains(&ConfigWarning::CreatedDefault);
        // 其余警告（迁移旧版本、改正越界的值）只写日志，不打扰用户。
        let quarantined = warnings.into_iter().find_map(|warning| match warning {
            ConfigWarning::CorruptFileQuarantined(path) => Some(path),
            _ => None,
        });
        let file = Self {
            watcher: watch(&session),
            session,
            // 第一次运行时把默认配置写下来，用户能在文件夹里找到它。
            save_at: first_run.then(Instant::now),
            save_error: None,
            quarantined,
            dialog: None,
            conflict: None,
            outcome: None,
            app_folder_problem: OnceCell::new(),
        };
        (file, config, first_run)
    }

    /// 把还没补过的一次性默认值补进刚读入的配置，补过的项记进 state.json，对应 macOS 的 `applyOneTimeDefaults`。
    ///
    /// 没有读到配置时什么也不做，也不记下：等能读到配置的那次启动再补。
    /// 要在 `App` 读 state.json 之前调用，两份状态不会互相覆盖。
    pub(super) fn apply_one_time_defaults(&mut self, config: AppConfig, paths: &DataPaths) -> AppConfig {
        if !self.session.is_loaded() {
            return config;
        }
        let mut store = StateStore::load(paths.state_file());
        let pending = one_time_defaults::pending_at_startup(&store.state().applied_defaults);
        if pending.is_empty() {
            return config;
        }
        let updated = one_time_defaults::apply(&pending, &config);
        if updated != config {
            self.save_soon();
        }
        // 记不下来时下次启动会再补一次，只影响又手动改回旧默认值的人。
        if let Err(error) = store.add_applied_defaults(&pending) {
            LOG.error(format_args!("写 state.json 失败：{:?}", error.kind()));
        }
        LOG.info(format_args!("已补上一次性默认值：{}", pending.join(", ")));
        updated
    }

    /// 配置变了：推迟写盘，连续改动只写一次。没有要写的（例如刚读入外部改动）时，到点后什么也不做。
    pub(super) fn save_soon(&mut self) {
        self.save_at = Some(Instant::now() + SAVE_DELAY);
    }

    /// 整理成界面要的几个值。
    fn view(&self) -> ConfigFileView {
        let location = self.session.location();
        ConfigFileView {
            path: self.session.path().display().to_string(),
            app_folder: self.app_folder(),
            away_from_default: location.kind != LocationKind::Default,
            choosing: self.dialog.is_some(),
            can_overwrite: self.session.is_loaded(),
            conflict: self
                .conflict
                .as_ref()
                .map(|target| target.folder.display().to_string()),
            notice: self.notice(),
            outcome: self.outcome.clone(),
        }
    }

    /// 「迁移到应用所在文件夹」一行的状态。
    fn app_folder(&self) -> AppFolder {
        let rules = self.session.rules();
        if rules.app_location().is_none() {
            return AppFolder::Hidden;
        }
        // 已经在那里时不用再试能不能写。
        if self.session.location().kind == LocationKind::AppFolder {
            return AppFolder::InUse;
        }
        let problem = self.app_folder_problem.get_or_init(|| {
            let writable = std::env::current_exe().is_ok_and(|exe| folder_writable(&exe));
            rules.app_folder_problem(writable, &std::env::temp_dir())
        });
        match problem {
            None => AppFolder::Available,
            Some(AppFolderProblem::NotWritable) => AppFolder::NotWritable,
            Some(AppFolderProblem::Temporary) => AppFolder::Temporary,
        }
    }

    /// 窗口顶部的提示：先看文件的状态，再看写盘，最后是启动时的隔离。
    fn notice(&self) -> Option<Notice> {
        match self.session.state() {
            FileState::Missing => {
                return Some(Notice::Missing {
                    path: self.session.path().display().to_string(),
                    running_default: !self.session.is_loaded(),
                });
            }
            FileState::Invalid(detail) => return Some(Notice::Invalid(detail.clone())),
            FileState::Newer { found, supported } => {
                // 界面要区分「一直没读到」与「运行中被换成了更新版本的文件」，两句话不同。
                return Some(Notice::Newer {
                    found: *found,
                    supported: *supported,
                    running_default: !self.session.is_loaded(),
                });
            }
            FileState::Unreadable(error) => return problem(error).map(Notice::LoadFailed),
            FileState::Ready => {}
        }
        if let Some(error) = &self.save_error {
            return problem(error).map(Notice::SaveFailed);
        }
        let quarantined = self.quarantined.as_ref()?;
        Some(Notice::Quarantined(quarantined.display().to_string()))
    }
}

/// 接上「配置文件」一节的回调：都转成输入排队，不在 Slint 的事件处理中途借用应用。
pub(super) fn connect(window: &eveo_ui::SettingsWindow, runtime: &Rc<Runtime>) {
    let model = window.global::<eveo_ui::ConfigFileModel>();
    // 每个回调持有自己的弱引用。
    let sender = |input: ConfigFileInput| {
        let weak = Rc::downgrade(runtime);
        move || post(&weak, Input::ConfigFile(input))
    };
    model.on_edit(sender(ConfigFileInput::Edit));
    model.on_reveal(sender(ConfigFileInput::Reveal));
    model.on_move_to_app_folder(sender(ConfigFileInput::MoveToAppFolder));
    model.on_choose_folder(sender(ConfigFileInput::ChooseFolder));
    model.on_restore_default(sender(ConfigFileInput::RestoreDefault));
    model.on_cancel_conflict(sender(ConfigFileInput::CancelConflict));
    model.on_overwrite_broken(sender(ConfigFileInput::OverwriteBroken));
    let weak = Rc::downgrade(runtime);
    model.on_resolve_conflict(move |use_existing| {
        let resolution = if use_existing {
            Resolution::UseExisting
        } else {
            Resolution::Overwrite
        };
        post(&weak, Input::ConfigFile(ConfigFileInput::Resolve(resolution)));
    });
}

impl App {
    /// 处理「配置文件」一节的操作。
    pub(super) fn config_file_input(&mut self, input: ConfigFileInput, runtime: &Rc<Runtime>) {
        match input {
            ConfigFileInput::Edit => {
                // 先把等待中的改动写下来，记事本里看到的才是现在的设置。
                self.save_config(runtime);
                let path = self.config_file.session.path();
                if path.is_file() {
                    shell::edit_text(path);
                } else {
                    // 文件不在（U 盘没插）时记事本会问要不要新建，改为打开最近的文件夹。
                    shell::reveal(path);
                }
            }
            ConfigFileInput::Reveal => shell::reveal(self.config_file.session.path()),
            ConfigFileInput::MoveToAppFolder => {
                // 按钮置灰时点不到这里；仍取一次位置，取不到就什么也不做。
                if let Some(target) = self.config_file.session.rules().app_location() {
                    self.move_config(target, Resolution::Ask, runtime);
                }
            }
            ConfigFileInput::ChooseFolder => self.choose_config_folder(),
            ConfigFileInput::RestoreDefault => {
                let target = self.config_file.session.rules().default_location();
                self.move_config(target, Resolution::Ask, runtime);
            }
            ConfigFileInput::Resolve(resolution) => {
                if let Some(target) = self.config_file.conflict.take() {
                    self.move_config(target, resolution, runtime);
                }
            }
            // 两边的文件都没有动过，忘掉目标就行。
            ConfigFileInput::CancelConflict => self.config_file.conflict = None,
            ConfigFileInput::OverwriteBroken => {
                let config = self.coordinator.config().clone();
                let saved = self
                    .config_file
                    .session
                    .overwrite_invalid(&config, &local_timestamp());
                self.config_saved(saved, runtime);
            }
        }
        self.refresh_config_file();
    }

    /// 定时器里调用：外部改动、选好的文件夹、到点的写盘。
    pub(super) fn config_file_tick(&mut self, runtime: &Rc<Runtime>) {
        if let Some(change) = self.config_file.watcher.as_ref().and_then(ConfigWatcher::latest) {
            // 状态变了才记日志：同一个错误的文件每次保存都会再送一次内容。
            let before = self.config_file.session.state().clone();
            let adopted = self.config_file.session.external(change.writes, change.bytes);
            if *self.config_file.session.state() != before {
                log_state(self.config_file.session.state());
            }
            if let Some(config) = adopted {
                self.adopt_config(config, runtime);
            } else if self.config_file.session.is_dirty(self.coordinator.config()) {
                // 文件恢复了（自选文件夹又连上、改坏的改回了原样）：补上这期间没能写的改动。
                self.config_file.save_soon();
            }
            self.refresh_config_file();
        }
        if let Some(chosen) = self.config_file.dialog.as_ref().and_then(FolderDialog::poll) {
            // 先清掉再迁移：迁移失败时按钮要能再按。
            self.config_file.dialog = None;
            if let Some(folder) = chosen {
                let target = self.config_file.session.rules().classify(&folder);
                self.move_config(target, Resolution::Ask, runtime);
            }
            self.refresh_config_file();
        }
        // 期间又有改动时 save_at 已被推后，这里只写最后一份。
        if self.config_file.save_at.is_some_and(|at| Instant::now() >= at) {
            self.save_config(runtime);
            self.refresh_config_file();
        }
    }

    /// 退出时把还没保存的写下来。之后不再处理输入，所以这时发现的外部改动不用换上，留给下次启动读。
    pub(super) fn config_file_quit(&mut self) {
        let config = self.coordinator.config();
        let mut outcome = self.config_file.session.save(config, &local_timestamp());
        // 刚发现文件读不懂时会先等一等；要退出了，没有下一次，当场再试。
        if outcome == SaveOutcome::Held {
            outcome = self.config_file.session.save(config, &local_timestamp());
        }
        if let SaveOutcome::Failed(error) = outcome {
            LOG.error(format_args!("写配置失败：{}", log::redact(&error.to_string())));
        }
    }

    /// 立即保存等待中的改动。
    fn save_config(&mut self, runtime: &Rc<Runtime>) {
        self.config_file.save_at = None;
        let saved = self
            .config_file
            .session
            .save(self.coordinator.config(), &local_timestamp());
        self.config_saved(saved, runtime);
    }

    /// 处理一次保存的结果。
    fn config_saved(&mut self, outcome: SaveOutcome, runtime: &Rc<Runtime>) {
        match outcome {
            // 不能写时状态已经变了，提示由 notice 给出；文件恢复后由后台线程送来的内容接着处理。
            SaveOutcome::Unchanged | SaveOutcome::Held => {}
            SaveOutcome::Saved(kept) => {
                self.config_file.save_error = None;
                if let Some(copy) = kept {
                    LOG.notice(format_args!(
                        "配置文件被改坏了，原文件另存为 {}",
                        path_text(&copy)
                    ));
                    self.config_file.outcome = Some(Outcome::BrokenCopyKept(copy.display().to_string()));
                }
            }
            SaveOutcome::Adopted(config) => {
                self.config_file.save_error = None;
                self.adopt_config(*config, runtime);
            }
            SaveOutcome::Failed(error) => {
                LOG.error(format_args!("写配置失败：{}", log::redact(&error.to_string())));
                self.config_file.save_error = Some(error);
                self.config_file.save_at = Some(Instant::now() + RETRY_DELAY);
            }
        }
    }

    /// 换上别处来的配置（外部改动或迁移目标里已有的）。
    fn adopt_config(&mut self, config: AppConfig, runtime: &Rc<Runtime>) {
        LOG.info("读入了配置文件里的改动");
        // 写盘失败的提示说的是旧内容，已经不用写了。
        self.config_file.save_error = None;
        self.send(Event::ConfigEdited(config), runtime);
    }

    /// 弹出选择文件夹的窗口，选完由定时器接着处理。
    fn choose_config_folder(&mut self) {
        // 已经开着时不再开第二个。
        if self.config_file.dialog.is_some() {
            return;
        }
        // 挂在设置窗口上：选择期间设置窗口不能点，也不会盖住选择窗口。
        let owner = self.settings.as_ref().and_then(|w| window_hwnd(w.window()));
        let title = eveo_l10n::config_file(self.language).choose_folder();
        match FolderDialog::open(owner, title) {
            Ok(dialog) => self.config_file.dialog = Some(dialog),
            Err(error) => LOG.error(format_args!("打不开选择文件夹的窗口：{error}")),
        }
    }

    /// 迁移到一个位置。
    fn move_config(&mut self, target: ConfigLocation, resolution: Resolution, runtime: &Rc<Runtime>) {
        self.config_file.conflict = None;
        self.config_file.outcome = None;
        // 先保存：可能因此读入外部改动，迁移的就是读入后的配置。保存失败也继续，迁走正是一种解决办法。
        self.save_config(runtime);
        let moved = self.config_file.session.move_to(
            &target,
            resolution,
            self.coordinator.config(),
            &local_timestamp(),
        );
        // 提示里用完整路径，用户可能选过好几个文件夹。
        let path = target.config_file().display().to_string();
        match moved {
            Ok(MoveOutcome::AlreadyThere) => {}
            Ok(MoveOutcome::Conflict) => self.config_file.conflict = Some(target),
            Ok(MoveOutcome::Moved) => {
                self.config_relocated(&target);
                self.config_file.outcome = Some(Outcome::Moved(path));
            }
            Ok(MoveOutcome::Switched(config)) => {
                self.config_relocated(&target);
                self.config_file.outcome = Some(Outcome::Switched(path));
                self.adopt_config(*config, runtime);
            }
            Err(error) => {
                // 解析器的说明不写进日志，理由同 log_state。
                let reason = match &error {
                    MoveError::Foreign => "目标里的文件不是本应用的".to_owned(),
                    MoveError::Invalid(_) => "目标里的配置读不懂".to_owned(),
                    MoveError::Newer { found, .. } => format!("目标里的配置版本是 {found}，太新"),
                    MoveError::Io(error) => log::redact(&error.to_string()),
                };
                LOG.error(format_args!("没有迁移配置：{reason}"));
                self.config_file.outcome = move_failure(error).map(Outcome::MoveFailed);
            }
        }
    }

    /// 位置换好之后：清掉旧位置的提示，改看新位置的文件。
    fn config_relocated(&mut self, target: &ConfigLocation) {
        LOG.info(format_args!(
            "配置已迁移：{:?}，{}",
            target.kind,
            path_text(&target.folder)
        ));
        let file = &mut self.config_file;
        file.save_at = None;
        file.save_error = None;
        file.quarantined = None;
        // 旧线程随旧的 watcher 一起停下，它还没取走的内容也跟着丢掉。
        file.watcher = watch(&file.session);
    }

    /// 设置窗口开着时刷新「配置文件」一节与顶部的提示。
    fn refresh_config_file(&self) {
        if let Some(window) = &self.settings {
            self.show_config_file(window);
        }
    }

    /// 填「配置文件」一节与顶部的提示。
    pub(super) fn show_config_file(&self, window: &eveo_ui::SettingsWindow) {
        eveo_ui::config_file::show(window, &self.config_file.view());
    }
}

/// 开始看现在位置上的文件。
fn watch(session: &ConfigSession) -> Option<ConfigWatcher> {
    ConfigWatcher::start(session.path().to_owned(), session.writes())
        .inspect_err(|error| LOG.error(format_args!("建不了看配置文件的线程：{error}")))
        .ok()
}

/// 文件的状态记一行日志；正常时不记。解析器的说明可能带出文件里的内容（如角色名），只显示在界面上，不写进日志。
fn log_state(state: &FileState) {
    match state {
        FileState::Ready => {}
        FileState::Missing => LOG.notice("自选文件夹里没有配置文件，等它出现；这之前不写盘"),
        FileState::Invalid(_) => LOG.notice("配置文件内容有错误，没有读入"),
        FileState::Newer { found, supported } => {
            LOG.notice(format_args!(
                "配置文件的版本 {found} 比支持的 {supported} 新，没有读入"
            ));
        }
        FileState::Unreadable(error) => LOG.error(format_args!(
            "读配置失败，本次不写盘：{}",
            log::redact(&error.to_string())
        )),
    }
}

/// 路径写进日志前去掉用户目录。
fn path_text(path: &Path) -> String {
    log::redact(&path.display().to_string())
}

/// 读写错误换成界面要的样子。版本太新不是读写错误，另有说法。
fn problem(error: &StoreError) -> Option<FileProblem> {
    let StoreError::Io {
        operation,
        path,
        reason,
    } = error
    else {
        return None;
    };
    Some(FileProblem {
        operation: match operation {
            FileOperation::Read => ConfigFileOperation::Read,
            FileOperation::Write => ConfigFileOperation::Write,
            FileOperation::Quarantine => ConfigFileOperation::Quarantine,
            FileOperation::Backup => ConfigFileOperation::Backup,
        },
        path: path.display().to_string(),
        reason: reason.clone(),
    })
}

/// 迁移失败的原因换成界面要的样子。
fn move_failure(error: MoveError) -> Option<MoveFailure> {
    Some(match error {
        MoveError::Foreign => MoveFailure::Foreign,
        MoveError::Invalid(_) => MoveFailure::Invalid,
        MoveError::Newer { found, supported } => MoveFailure::Newer { found, supported },
        MoveError::Io(error) => MoveFailure::File(problem(&error)?),
    })
}
