// SPDX-License-Identifier: GPL-3.0-or-later
//
// 浮窗截图的示例内容：几条典型的预警消息，覆盖各种样式（时间的三档、安全等级、跳数、舰船、人名、数量、
// 安全与未见），以及一条红色强调、一条绿色强调的行。星系与角色名取自游戏里常见的地名与虚构的名字。
// 翻译浮窗另有回复翻译的几种状态（docs/design-reply-translation.md 7.2 节）：待机、编辑中、翻译中、已复制、失败。

//! 浮窗截图的示例内容。

use eveo_core::model::AppLanguage;
use eveo_core::overlay::{
    OverlayContent, OverlayEmphasis, OverlayLine, OverlayReplyBar, OverlayReplyCard, OverlaySpan,
    OverlaySpanStyle as S,
};
use eveo_core::translation::reply::target::{chip_label, display_name};

/// 一段文字。
fn span(text: &str, style: S) -> OverlaySpan {
    OverlaySpan::new(text, style)
}

/// 一条消息：第一行是要点，第二行是「说话人 > 原文」。
fn line(
    id: u64,
    primary: Vec<OverlaySpan>,
    speaker: &str,
    raw: &str,
    emphasis: OverlayEmphasis,
) -> OverlayLine {
    OverlayLine {
        id,
        primary,
        secondary: vec![span(speaker, S::Speaker), span(" > ", S::Dim), span(raw, S::Dim)],
        emphasis,
        copy_text: raw.to_owned(),
        links: Vec::new(),
        source_language: None,
    }
}

/// 预警浮窗的示例内容，最新的在最后。
///
/// 四条从旧到新：绿色的「安全」、两条普通消息（一条有数量与船型、一条在虫洞里算不出跳数），
/// 最后一条是 1 跳外 5 个敌对，红色强调。时间分别落在「较早」「近期」「刚刚」三档，颜色都能在图上看到。
pub(super) fn content() -> OverlayContent {
    let none = OverlayEmphasis::None;
    // 各部分之间的分隔符与呈现器一致：暗色的中点，两边各一个空格。
    let sep = || span(" · ", S::Dim);
    let lines = vec![
        line(
            1,
            vec![
                span("14m", S::AgeOld),
                sep(),
                span("Amamake", S::SystemLow),
                sep(),
                span("9j", S::JumpsFar),
                sep(),
                span("clear", S::Clear),
            ],
            "Scout Two",
            "Amamake clr",
            OverlayEmphasis::Clear,
        ),
        line(
            2,
            vec![
                span("4m", S::AgeRecent),
                sep(),
                span("Tama", S::SystemLow),
                sep(),
                span("4j", S::JumpsMid),
                sep(),
                span("2", S::Count),
                span(" ", S::Plain),
                span("Loki", S::Ship),
            ],
            "Kestrel Nine",
            "Tama gate 2x loki",
            none,
        ),
        line(
            3,
            vec![
                span("2m", S::AgeRecent),
                sep(),
                span("J105433", S::SystemUnknown),
                sep(),
                span("?j", S::JumpsUnknown),
                sep(),
                span("no visual", S::NoVisual),
            ],
            "Aria Voss",
            "J105433 nv",
            none,
        ),
        line(
            4,
            vec![
                span("38s", S::AgeFresh),
                sep(),
                span("Nourvukaiken", S::SystemLow),
                sep(),
                span("1j", S::JumpsNear),
                sep(),
                span("5", S::Count),
                span(" ", S::Plain),
                span("Sabre", S::Ship),
                span(", ", S::Dim),
                span("Hecate", S::Ship),
                sep(),
                span("Red Baron", S::Pilot),
            ],
            "Scout One",
            "Nourvukaiken 5 sabre hecate Red Baron",
            OverlayEmphasis::Alert,
        ),
    ];
    OverlayContent {
        context_key: "intel:Aria Voss".to_owned(),
        title: "Intel · Aria Voss".to_owned(),
        channel_label: None,
        status: None,
        lines,
        reply: None,
    }
}

/// 翻译浮窗的回复翻译截图要画的状态（docs/design-reply-translation.md 7.2 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplySample {
    /// 待机：输入条显示占位文字，没有卡片。
    Idle,
    /// 编辑中：输入条高亮（文字由应用层的编辑窗口显示，截图里没有）。
    Editing,
    /// 翻译中：输入条里是暗色的原文，卡片只有「翻译中…」与「×」。
    Pending,
    /// 已复制：结果卡片带行话的颜色、核对行与绿色的「已复制 ✓」。
    Copied,
    /// 失败：红色系卡片与「重试」。
    Failed,
}

impl ReplySample {
    /// 全部状态与文件名里用的名字，按截图工具输出的顺序。
    pub const ALL: [(Self, &'static str); 5] = [
        (Self::Idle, "idle"),
        (Self::Editing, "editing"),
        (Self::Pending, "pending"),
        (Self::Copied, "copied"),
        (Self::Failed, "failed"),
    ];
}

/// 翻译浮窗的一条消息：时间、说话人、译文，第二行是原文。
fn translated(id: u64, time: &str, speaker: &str, text: &str, raw: &str) -> OverlayLine {
    OverlayLine {
        id,
        primary: vec![
            span(time, S::Dim),
            span(" ", S::Plain),
            span(speaker, S::Speaker),
            span(": ", S::Dim),
            span(text, S::Translated),
        ],
        secondary: vec![span(raw, S::Dim)],
        emphasis: OverlayEmphasis::None,
        copy_text: raw.to_owned(),
        links: Vec::new(),
        source_language: Some("ru".to_owned()),
    }
}

/// 翻译浮窗的示例内容：三条俄语消息的中文译文，底部是 sample 状态的回复输入条。
/// 界面文字（占位、按钮、核对前缀）按 language 取，示例消息与回复的内容固定是中文与俄语。
pub(super) fn translation(language: AppLanguage, sample: ReplySample) -> OverlayContent {
    let text = eveo_l10n::translation(language);
    let lines = vec![
        translated(
            1,
            "21:04",
            "Ivan Petrov",
            "有人去 Tama 吗？",
            "кто-нибудь в Таму?",
        ),
        translated(
            2,
            "21:05",
            "Olga K",
            "门口两个拦截，小心",
            "на гейте два дикта, аккуратно",
        ),
        translated(3, "21:05", "Ivan Petrov", "收到，我等一下", "понял, жду"),
    ];
    // 原文是用户要回的话；翻译中时它留在输入条里（暗色）。
    let source = "谢谢，我换条路走";
    let (draft, is_editing, card) = match sample {
        ReplySample::Idle => (String::new(), false, None),
        ReplySample::Editing => (source.to_owned(), true, None),
        ReplySample::Pending => (
            source.to_owned(),
            false,
            Some(OverlayReplyCard::Pending(text.reply_pending().to_owned())),
        ),
        ReplySample::Copied => (
            String::new(),
            false,
            Some(OverlayReplyCard::Result {
                spans: vec![
                    span("Спасибо, обойду ", S::Translated),
                    span("дикт", S::Slang),
                    span(" другим путём", S::Translated),
                ],
                back: Some(text.reply_back_check("谢谢，我绕开拦截走别的路")),
                button: text.reply_copied().to_owned(),
                is_copied: true,
            }),
        ),
        ReplySample::Failed => (
            source.to_owned(),
            false,
            Some(OverlayReplyCard::Failure {
                text: text.reply_failed("HTTP 429"),
                button: text.reply_retry().to_owned(),
            }),
        ),
    };
    OverlayContent {
        context_key: "translation:Aria Voss".to_owned(),
        title: text.overlay_title("Aria Voss"),
        channel_label: Some("Local".to_owned()),
        status: None,
        lines,
        reply: Some(OverlayReplyBar {
            placeholder: text.reply_placeholder(&display_name("ru")),
            language_label: chip_label("ru"),
            draft,
            is_editing,
            card,
        }),
    }
}
