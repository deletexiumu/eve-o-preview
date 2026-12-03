// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的语言菜单（docs/design-reply-translation.md 7.4 节）：点了输入条右侧的语言按钮时弹出，
// 与频道切换菜单同款的原生菜单。第一项「自动（<自动取到的语言名>）」，分隔线，然后是 8 种常用语言；
// 当前生效的一项打勾。选中后由应用层调 set_reply_target 改配置（自动是删掉这个频道键的记录）。

//! 回复翻译的语言菜单。

use eveo_app_core::translation::reply::ReplyLanguageMenu;
use eveo_core::model::AppLanguage;
use eveo_core::translation::reply::target::display_name;
use eveo_platform_win::menu::MenuEntry;

/// 语言菜单「自动」。
const LANGUAGE_AUTO: u32 = 500;
/// 语言菜单里第一种语言的编号，其余按 LANGUAGES 的顺序往后排。
const LANGUAGE_BASE: u32 = 501;
/// 列表外的手动选择（例如配置里手写的 `fi`）：单独列在最后，免得打勾的一项不在菜单里。
const LANGUAGE_EXTRA: u32 = 520;

/// 菜单里的语言，顺序同设计 7.4 节：English、Русский、简体中文、日本語、한국어、Français、Deutsch、Español。
const LANGUAGES: [&str; 8] = ["en", "ru", "zh", "ja", "ko", "fr", "de", "es"];

/// 语言菜单选中的一项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplyLanguageChoice {
    /// 「自动」：删掉当前频道的手动选择。
    Automatic,
    /// 手动选这种语言（代码）。
    Language(String),
}

/// 语言菜单的各项。menu 是控制器给的数据：自动规则取到的语言与当前频道手动选的语言。
pub fn reply_language_menu(menu: &ReplyLanguageMenu, language: AppLanguage) -> Vec<MenuEntry> {
    let text = eveo_l10n::translation(language);
    let chosen = menu.chosen.as_deref();
    let item = |id: u32, label: String, checked: bool| MenuEntry::Item {
        id,
        // 语言名是固定的自称，不含 `&`；仍按菜单的规矩转义，免得将来的名字被当成快捷键标记。
        text: label.replace('&', "&&"),
        enabled: true,
        checked,
    };
    let mut entries = vec![
        item(
            LANGUAGE_AUTO,
            text.reply_language_auto(&display_name(&menu.automatic)),
            chosen.is_none(),
        ),
        MenuEntry::Separator,
    ];
    for (index, code) in LANGUAGES.iter().enumerate() {
        entries.push(item(
            LANGUAGE_BASE + index as u32,
            display_name(code),
            chosen == Some(*code),
        ));
    }
    if let Some(code) = chosen.filter(|code| !LANGUAGES.contains(code)) {
        entries.push(item(LANGUAGE_EXTRA, display_name(code), true));
    }
    entries
}

/// 语言菜单的编号换回选项。menu 必须是弹菜单时用的同一份（列表外的那一项要按它换回代码）。
pub fn reply_language_choice(id: u32, menu: &ReplyLanguageMenu) -> Option<ReplyLanguageChoice> {
    match id {
        LANGUAGE_AUTO => Some(ReplyLanguageChoice::Automatic),
        LANGUAGE_EXTRA => menu.chosen.clone().map(ReplyLanguageChoice::Language),
        _ => {
            let index = id.checked_sub(LANGUAGE_BASE)? as usize;
            LANGUAGES
                .get(index)
                .map(|code| ReplyLanguageChoice::Language((*code).to_owned()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 菜单的文字、勾选与编号：自动一项带自动取到的语言名，手动选的语言打勾，列表外的手动选择补在最后。
    #[test]
    fn language_menu_and_choices() {
        let checked = |entries: &[MenuEntry]| -> Vec<u32> {
            entries
                .iter()
                .filter_map(|e| match e {
                    MenuEntry::Item {
                        id, checked: true, ..
                    } => Some(*id),
                    _ => None,
                })
                .collect()
        };
        let automatic = ReplyLanguageMenu {
            automatic: "ru".to_owned(),
            chosen: None,
        };
        let entries = reply_language_menu(&automatic, AppLanguage::En);
        // 自动、分隔线与 8 种语言。
        assert_eq!(entries.len(), 10);
        assert!(matches!(&entries[0], MenuEntry::Item { text, .. } if text == "Auto (Русский)"));
        assert_eq!(checked(&entries), [LANGUAGE_AUTO]);
        assert_eq!(
            reply_language_choice(LANGUAGE_AUTO, &automatic),
            Some(ReplyLanguageChoice::Automatic)
        );
        assert_eq!(
            reply_language_choice(LANGUAGE_BASE + 2, &automatic),
            Some(ReplyLanguageChoice::Language("zh".to_owned()))
        );
        assert_eq!(reply_language_choice(LANGUAGE_BASE + 8, &automatic), None);

        let chosen = ReplyLanguageMenu {
            automatic: "en".to_owned(),
            chosen: Some("de".to_owned()),
        };
        assert_eq!(
            checked(&reply_language_menu(&chosen, AppLanguage::En)),
            [LANGUAGE_BASE + 6]
        );

        let extra = ReplyLanguageMenu {
            automatic: "en".to_owned(),
            chosen: Some("fi".to_owned()),
        };
        let entries = reply_language_menu(&extra, AppLanguage::En);
        assert_eq!(entries.len(), 11);
        assert_eq!(checked(&entries), [LANGUAGE_EXTRA]);
        assert_eq!(
            reply_language_choice(LANGUAGE_EXTRA, &extra),
            Some(ReplyLanguageChoice::Language("fi".to_owned()))
        );
    }
}
