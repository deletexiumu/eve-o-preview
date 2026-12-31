// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「配置方案」页里「配置文件」一节与窗口顶部提示的绑定。应用把状态整理成 ConfigFileView（与平台、存储无关的几个值），
// 这里换成界面上的话填进 ConfigFileModel。每处理一个事件都会调一次，Slint 只重画变了的属性。
// 设计见 docs/design-config-location.md。

//! 「配置文件」一节。

use slint::ComponentHandle;

use crate::{ConfigFileModel, SettingsWindow};

/// 应用所在的文件夹能不能放配置。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AppFolder {
    /// 没有这种位置，不显示这一行。
    #[default]
    Hidden,
    /// 可以迁移过去。
    Available,
    /// 配置已经在那里。
    InUse,
    /// 不能写入。
    NotWritable,
    /// 在临时文件夹里（直接从压缩包里运行）。
    Temporary,
}

/// 配置文件的问题。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// 自选文件夹里的配置文件不在；`running_default` 的含义与 `Newer` 相同。
    Missing {
        /// 文件的路径。
        path: String,
        /// 现在用的是默认设置。
        running_default: bool,
    },
    /// 被改坏了，关联值是解析器的说明。
    Invalid(String),
    /// 来自更新的版本；`running_default` 表示启动时就没读到，现在用的是默认设置。
    Newer {
        /// 文件里的版本。
        found: i64,
        /// 本版本支持的最高版本。
        supported: i64,
        /// 现在用的是默认设置。
        running_default: bool,
    },
    /// 启动时读不了。
    LoadFailed(FileProblem),
    /// 保存失败，会自动重试。
    SaveFailed(FileProblem),
    /// 启动时文件已损坏，隔离到了关联值这个位置。
    Quarantined(String),
}

/// 读写失败的一步，对应文字表里 `configFileFailure` 的分支。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileProblem {
    /// 出错的那一步。
    pub operation: eveo_l10n::ConfigFileOperation,
    /// 涉及的文件。
    pub path: String,
    /// 系统给出的说明。
    pub reason: String,
}

/// 上一次操作的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// 已迁移到关联值这个位置。
    Moved(String),
    /// 已改用关联值这个位置的配置。
    Switched(String),
    /// 改坏的文件另存成了关联值这个文件。
    BrokenCopyKept(String),
    /// 没有迁移。
    MoveFailed(MoveFailure),
}

/// 没有迁移的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveFailure {
    /// 那里的 config.json 是别的软件的。
    Foreign,
    /// 那里的配置读不懂。
    Invalid,
    /// 那里的配置来自更新的版本。
    Newer {
        /// 文件里的版本。
        found: i64,
        /// 本版本支持的最高版本。
        supported: i64,
    },
    /// 读写失败。
    File(FileProblem),
}

/// 一节的全部内容。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigFileView {
    /// 配置文件的完整路径。
    pub path: String,
    /// 应用所在的文件夹。
    pub app_folder: AppFolder,
    /// 不在默认位置（可以恢复）。
    pub away_from_default: bool,
    /// 选择文件夹的窗口开着。
    pub choosing: bool,
    /// 可以用当前设置覆盖文件。没有读到过配置时不行：当前设置只是默认值。
    pub can_overwrite: bool,
    /// 选中的文件夹里已有配置，等用户选。
    pub conflict: Option<String>,
    /// 问题。
    pub notice: Option<Notice>,
    /// 上一次操作的结果。
    pub outcome: Option<Outcome>,
}

/// 填一节与窗口顶部的提示。
pub fn show(ui: &SettingsWindow, view: &ConfigFileView) {
    let model = ui.global::<ConfigFileModel>();
    let text = eveo_l10n::config_file(crate::language());
    model.set_path(view.path.as_str().into());
    model.set_has_app_folder(view.app_folder != AppFolder::Hidden);
    model.set_in_app_folder(view.app_folder == AppFolder::InUse);
    let problem = match view.app_folder {
        AppFolder::NotWritable => text.app_folder_not_writable(),
        AppFolder::Temporary => text.app_folder_temporary(),
        AppFolder::Hidden | AppFolder::Available | AppFolder::InUse => "",
    };
    model.set_app_folder_problem(problem.into());
    // 已在默认位置时没有「恢复默认位置」这一行。
    model.set_in_default_folder(!view.away_from_default);
    model.set_choosing(view.choosing);
    model.set_conflict_folder(view.conflict.as_deref().unwrap_or_default().into());
    model.set_notice(view.notice.as_ref().map(notice_text).unwrap_or_default().into());
    // 只有改坏的文件能覆盖：不在的、版本太新的与读写失败的，覆盖不是办法。
    let is_invalid = matches!(view.notice, Some(Notice::Invalid(_)));
    model.set_notice_overwritable(is_invalid && view.can_overwrite);
    model.set_conflict_overwritable(view.can_overwrite);
    model.set_message(view.outcome.as_ref().map(outcome_text).unwrap_or_default().into());
    // 失败用提醒的颜色，成功用普通的说明文字颜色。
    model.set_message_failed(matches!(view.outcome, Some(Outcome::MoveFailed(_))));
}

/// 问题的说法。
fn notice_text(notice: &Notice) -> String {
    let text = eveo_l10n::config_file(crate::language());
    let settings = eveo_l10n::settings(crate::language());
    match notice {
        Notice::Missing {
            path,
            running_default: true,
        } => text.missing_notice(path),
        // 运行中断开的，用的还是原来的设置。
        Notice::Missing { path, .. } => text.missing_held_notice(path),
        Notice::Invalid(detail) => text.invalid_notice(detail),
        // 两句的区别是现在用的是默认设置还是原来的设置。
        Notice::Newer {
            found,
            supported,
            running_default: true,
        } => settings.newer_schema_notice(*found, *supported),
        Notice::Newer { found, supported, .. } => text.newer_notice(*found, *supported),
        Notice::LoadFailed(problem) => settings.load_failed_notice(&problem_text(problem)),
        Notice::SaveFailed(problem) => text.save_failed_notice(&problem_text(problem)),
        Notice::Quarantined(path) => settings.quarantined_notice(path),
    }
}

/// 上一次操作结果的说法。
fn outcome_text(outcome: &Outcome) -> String {
    let text = eveo_l10n::config_file(crate::language());
    match outcome {
        Outcome::Moved(path) => text.moved(path),
        Outcome::Switched(path) => text.switched(path),
        Outcome::BrokenCopyKept(path) => text.broken_copy_kept(path),
        Outcome::MoveFailed(failure) => text.move_failed(&match failure {
            MoveFailure::Foreign => text.foreign_file().to_owned(),
            MoveFailure::Invalid => eveo_l10n::settings(crate::language())
                .config_content_invalid()
                .to_owned(),
            MoveFailure::Newer { found, supported } => text.newer_notice(*found, *supported),
            MoveFailure::File(problem) => problem_text(problem),
        }),
    }
}

/// 读写失败的说法，与 macOS 用同一句。
fn problem_text(problem: &FileProblem) -> String {
    eveo_l10n::settings(crate::language()).config_file_failure(
        problem.operation,
        &problem.path,
        &problem.reason,
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 默认状态什么提示都没有；改坏的文件可以覆盖，保存失败的不行；失败的结果用提醒的颜色。
    /// 由 bind 的 Slint 用例调用。
    pub(crate) fn check_page(ui: &SettingsWindow) {
        let model = ui.global::<ConfigFileModel>();
        let mut view = ConfigFileView {
            path: r"C:\config.json".into(),
            app_folder: AppFolder::Available,
            ..Default::default()
        };
        show(ui, &view);
        assert_eq!(model.get_path(), r"C:\config.json");
        assert!(model.get_has_app_folder() && !model.get_in_app_folder());
        assert!(model.get_in_default_folder());
        assert!(model.get_notice().is_empty() && model.get_message().is_empty());

        // 没读到过配置时不提供覆盖：盖上去的只是默认值。
        view.notice = Some(Notice::Invalid("line 3".into()));
        show(ui, &view);
        assert!(!model.get_notice_overwritable() && !model.get_conflict_overwritable());

        view.can_overwrite = true;
        view.app_folder = AppFolder::NotWritable;
        view.outcome = Some(Outcome::MoveFailed(MoveFailure::Foreign));
        show(ui, &view);
        assert!(!model.get_app_folder_problem().is_empty());
        assert!(model.get_notice().contains("line 3") && model.get_notice_overwritable());
        assert!(model.get_message_failed());

        // 读写失败的说明带上文件与系统给的原因。
        view.notice = Some(Notice::SaveFailed(FileProblem {
            operation: eveo_l10n::ConfigFileOperation::Write,
            path: r"E:\config.json".into(),
            reason: "disk full".into(),
        }));
        view.outcome = Some(Outcome::Moved(r"D:\app\config.json".into()));
        show(ui, &view);
        assert!(model.get_notice().contains("disk full") && !model.get_notice_overwritable());
        assert!(model.get_message().contains(r"D:\app") && !model.get_message_failed());
    }
}
