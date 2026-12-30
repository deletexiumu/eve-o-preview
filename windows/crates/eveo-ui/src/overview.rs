// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「总览」页的数据：把清单、开关与核对的结果填进 OverviewModel。总览与标签的名字取自清单，
// 说明按顺序对应文字表（清单增减时单元测试会失败，提醒补上说明）。读写文件不在这里，见 eveo_app_core::overview。

//! 「总览」页。

use std::rc::Rc;

use eveo_core::overview::{Manifest, OverviewStatus};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::{OverviewItem, OverviewModel, SettingsWindow};

/// 填开关。
pub fn show_install(ui: &SettingsWindow, install: bool) {
    ui.global::<OverviewModel>().set_install(install);
}

/// 读回开关。
pub fn read_install(ui: &SettingsWindow) -> bool {
    ui.global::<OverviewModel>().get_install()
}

/// 填自带总览的名字、版本与标签。打开窗口与换语言时调用。
pub fn show_manifest(ui: &SettingsWindow, manifest: &Manifest) {
    let model = ui.global::<OverviewModel>();
    let text = eveo_l10n::overview(crate::language());
    let packs = [text.pack_steady(), text.pack_flashing()];
    let tabs = [
        text.tab_travel(),
        text.tab_skirmish(),
        text.tab_fleet(),
        text.tab_tackle(),
        text.tab_capital(),
        text.tab_hostile_logi(),
        text.tab_logi(),
        text.tab_pod(),
        text.tab_ratting(),
        text.tab_special(),
    ];
    model.set_version(manifest.version.as_str().into());
    model.set_packs(items(manifest.packs.iter().map(|p| p.name.as_str()), &packs));
    model.set_tabs(items(manifest.tabs.iter().map(String::as_str), &tabs));
}

/// 名字与说明按顺序配成一列；没有说明的名字照常显示，说明留空。
fn items<'a>(names: impl Iterator<Item = &'a str>, details: &[&str]) -> ModelRc<OverviewItem> {
    let rows: Vec<OverviewItem> = names
        .enumerate()
        .map(|(index, name)| OverviewItem {
            name: name.into(),
            detail: details.get(index).copied().unwrap_or_default().into(),
        })
        .collect();
    ModelRc::from(Rc::new(VecModel::from(rows)))
}

/// 填文件夹与状态。`report` 是核对的结果与相关那一份总览的名字，还在核对时为 `None`。
pub fn show_status(ui: &SettingsWindow, folder: &str, report: Option<(OverviewStatus, &str)>) {
    let model = ui.global::<OverviewModel>();
    let text = eveo_l10n::overview(crate::language());
    let status = match report {
        None => text.status_checking().to_owned(),
        Some((OverviewStatus::Current, _)) => text.status_current().to_owned(),
        Some((OverviewStatus::Missing, _)) => text.status_missing().to_owned(),
        Some((OverviewStatus::Outdated, _)) => text.status_outdated().to_owned(),
        Some((OverviewStatus::Modified, name)) => text.status_modified(name),
        Some((OverviewStatus::NoEveFolder, _)) => text.status_no_folder().to_owned(),
        // Windows 上读「文档」不需要授权，不会出现「没有权限」；真出现时按读写失败说明。
        Some((OverviewStatus::Failed | OverviewStatus::NoAccess, _)) => text.status_failed().to_owned(),
    };
    model.set_folder(folder.into());
    model.set_status(status.into());
}

#[cfg(test)]
pub(crate) mod tests {
    use slint::Model;

    use super::*;

    /// 仓库里的清单：名字与说明一一对应，开关能读回，状态换成文字。
    /// 由 bind 的界面测试调用（Slint 的平台每个线程只能装一次）。
    pub(crate) fn check_page(ui: &SettingsWindow) {
        let manifest = eveo_core::overview::manifest();
        show_manifest(ui, manifest);
        let model = ui.global::<OverviewModel>();
        assert_eq!(model.get_packs().row_count(), manifest.packs.len());
        assert_eq!(model.get_tabs().row_count(), manifest.tabs.len());
        // 清单里多出来的总览或标签没有说明时，这里会失败。
        assert!(model.get_packs().iter().all(|item| !item.detail.is_empty()));
        assert!(model.get_tabs().iter().all(|item| !item.detail.is_empty()));

        show_install(ui, false);
        assert!(!read_install(ui));

        show_status(ui, "D", None);
        let checking = model.get_status();
        show_status(ui, "D", Some((OverviewStatus::Modified, "某一份")));
        assert_ne!(model.get_status(), checking);
        assert!(model.get_status().contains("某一份"));
        assert_eq!(model.get_folder(), "D");
    }
}
