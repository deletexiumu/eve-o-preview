// SPDX-License-Identifier: GPL-3.0-or-later
//
// 角色列表的手动顺序，对应 macOS 的 Model/CharacterOrder.swift（架构文档 5.2 节）。
// 顺序存在配置方案的 `characterOrder`：列出的角色按它排在前面，没列出的跟在后面，按名称排序。
// 名单里可能有「当前不认识」的名字（例如没有任何设置、又离线的角色）：不显示，但保留它的位置，
// 角色再上线时回到原来的地方。用例在 shared/fixtures/character-order，两端共用。
//
// 移动按「放到哪个角色前面」表达，不用下标：列表每秒随轮询刷新，下标可能已经指向别的角色。

use std::collections::HashSet;

/// 把一个角色移到哪里。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CharacterDestination {
    /// 放到这个角色前面。
    Before(String),
    /// 放到最后。
    End,
}

/// 按手动顺序排列已知角色。`known` 已按名称排好且不重复；`order` 是配置里的顺序。
///
/// `order` 里不在 `known` 的名字不出现在结果里，重复的名字只算第一次。
pub fn arranged(known: &[String], order: &[String]) -> Vec<String> {
    let known_set: HashSet<&String> = known.iter().collect();
    full_order(known, order)
        .into_iter()
        .filter(|name| known_set.contains(name))
        .collect()
}

/// 把 `name` 移到 `destination`，返回新的 `characterOrder`（包含全部已知角色与原来保留的名字）。
///
/// 移到自己前面、或目标角色已经不存在时，原样返回 `order`，不会把「按名称排序」变成手动顺序。
pub fn moving(
    name: &str,
    destination: &CharacterDestination,
    known: &[String],
    order: &[String],
) -> Vec<String> {
    let mut full = full_order(known, order);
    full.retain(|n| n != name);
    // 先去掉要移动的名字再找目标：目标是它自己时找不到，正好当作没有移动。
    let index = match destination {
        CharacterDestination::Before(anchor) => full.iter().position(|n| n == anchor),
        CharacterDestination::End => Some(full.len()),
    };
    match index {
        Some(index) => {
            full.insert(index, name.to_owned());
            full
        }
        None => order.to_vec(),
    }
}

/// 把 `name` 在显示的列表里移动 `offset` 位（负数向上），越过两端时停在最前或最后。
/// 「移到最前」「移到最后」用不小于列表长度的偏移表达。位置不变或角色不在列表里时原样返回 `order`。
pub fn stepping(name: &str, offset: i32, known: &[String], order: &[String]) -> Vec<String> {
    let shown = arranged(known, order);
    let Some(index) = shown.iter().position(|n| n == name) else {
        return order.to_vec();
    };
    let last = shown.len() as i64 - 1;
    let target = (index as i64 + i64::from(offset)).clamp(0, last) as usize;
    if target == index {
        return order.to_vec();
    }
    // 向下移时目标位置的角色要让到上面，所以插在它的后一个角色前面；后面没有角色就是放到最后。
    let anchor = if target > index { target + 1 } else { target };
    let destination = match shown.get(anchor) {
        Some(anchor) => CharacterDestination::Before(anchor.clone()),
        None => CharacterDestination::End,
    };
    moving(name, &destination, known, order)
}

/// 拖动时指针落在哪条缝上：0 是第一行上方，`count` 是最后一行下方。
///
/// `pointer_y` 从列表顶端算起，`row_pitch` 是相邻两行的间距。过了一行的中线就算到下一条缝。
pub fn insertion_slot(pointer_y: f64, row_pitch: f64, count: usize) -> usize {
    // 行高还没量出来（或指针位置不是数）时没有可用的位置，按第一条缝处理。
    if !pointer_y.is_finite() || !row_pitch.is_finite() || row_pitch <= 0.0 {
        return 0;
    }
    (pointer_y / row_pitch + 0.5).floor().clamp(0.0, count as f64) as usize
}

/// 在第 `slot` 条缝松手时，被拖的角色该放到哪里；`shown` 是拖动时显示的列表。
/// 落在自己上方或下方的缝里等于没有移动，返回 `None`。
pub fn destination(slot: usize, dragging: &str, shown: &[String]) -> Option<CharacterDestination> {
    let index = shown.iter().position(|n| n == dragging)?;
    if slot == index || slot == index + 1 {
        return None;
    }
    Some(match shown.get(slot) {
        Some(anchor) => CharacterDestination::Before(anchor.clone()),
        None => CharacterDestination::End,
    })
}

/// 完整的顺序：`order` 去掉重复项，再接上没列出的已知角色（保持 `known` 里的先后）。
fn full_order(known: &[String], order: &[String]) -> Vec<String> {
    let mut seen: HashSet<&String> = HashSet::new();
    order
        .iter()
        .chain(known)
        .filter(|name| seen.insert(name))
        .cloned()
        .collect()
}
