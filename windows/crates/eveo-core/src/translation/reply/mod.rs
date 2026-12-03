// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的 Core 部分（docs/design-reply-translation.md）：用户在翻译浮窗底部写自己的语言，应用译成对方的语言
// 放进剪贴板。这里只有纯函数与值类型，请求的收发、剪贴板与编辑窗口在应用层（控制器在后续步骤接入）。
// 对应 macOS 的 EVEOPreviewCore/Translation/Reply*.swift（命名镜像，Rust 用蛇形）：
// - target：回复语言的代码、显示名、语言按钮的文字、频道键与自动取语言的规则（3 节、2 节），
//   对应 ReplyTargetRules。
// - prompt：系统提示、用户消息与答复的解析（4 节），对应 ReplyPrompt。
// - terms：候选术语与译文的标色（5.4 节、5.6 节），对应 ReplyTerms。
// - 这里：答复（ReplyAnswer）、候选术语（ReplyTerm）、状态（ReplyState）与结果（ReplyResult）（4.3 节、6.1 节）。
//
// 回复语言用小写的语言代码（String）表示，不限于界面支持的 8 种：模型报告的原文语言可以是任何语言。
// 源语言（用户写的语言）是翻译设置里的目标语言，传进来的是 AppLanguage 的原始值。

//! 回复翻译：回复语言、提示词、候选术语与状态。

pub mod prompt;
pub mod target;
pub mod terms;

use super::Failure;
use crate::overlay::{OverlaySpan, OverlaySpanStyle};

/// 模型的答复解析后的结果（4.3 节）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyAnswer {
    /// 译文，一行，非空。
    pub text: String,
    /// 把译文直译回源语言的核对行；模型没给或为空时为 None。
    pub back: Option<String>,
}

/// 一个候选术语（5.4 节）：原文里的写法 → 译文里应使用的写法，另带标色用的样式。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyTerm {
    /// 原文里的写法（官方名已去掉末尾的 `*`）。
    pub source: String,
    /// 译文里应使用的写法。
    pub target: String,
    /// 在译文里命中时的样式：舰船、按安全等级的星系、情报用语或行话。
    pub style: OverlaySpanStyle,
}

/// 一次成功的回复翻译（6.1 节）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyResult {
    /// 用户写的原文（提交时去掉首尾空白后的文字）。
    pub source: String,
    /// 译文。
    pub text: String,
    /// 核对行（不带「核对：」前缀）；没有时为 None。
    pub back: Option<String>,
    /// 回复语言的代码。
    pub target: String,
    /// 译文按候选术语分段后的样式（`terms::highlight`）。
    pub spans: Vec<OverlaySpan>,
    /// 已放进剪贴板。
    pub is_copied: bool,
}

/// 回复翻译的状态（6.1 节）。草稿（draft）与编辑窗口是否开着（is_editing）与状态无关，由控制器另存。
#[derive(Debug, Clone, PartialEq, Default)]
pub enum ReplyState {
    /// 没有卡片。
    #[default]
    Idle,
    /// 请求在途。
    Translating {
        /// 送去翻译的原文。
        source: String,
    },
    /// 有结果。
    Done(ReplyResult),
    /// 失败，原文保留，可以重试或改了再提交。
    Failed {
        /// 送去翻译的原文。
        source: String,
        /// 失败的原因，分类同正向翻译。
        failure: Failure,
    },
}

impl ReplyState {
    /// 状态里的原文：Translating、Done、Failed 有，Idle 没有。
    pub fn source(&self) -> Option<&str> {
        match self {
            Self::Idle => None,
            Self::Translating { source } | Self::Failed { source, .. } => Some(source),
            Self::Done(result) => Some(&result.source),
        }
    }

    /// 是否没有卡片。
    pub fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    /// 是否有请求在途。
    pub fn is_translating(&self) -> bool {
        matches!(self, Self::Translating { .. })
    }
}
