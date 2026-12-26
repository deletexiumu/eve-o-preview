// SPDX-License-Identifier: GPL-3.0-or-later
//
// Windows 端补发的计时规则（docs/design-ime-follow.md 第 4 节）。时刻一律由调用方传入（单调时钟的毫秒数），
// 这里不读时钟，测试可以直接给数。
// EVE 切到前台后、文字框得到焦点时会再处理一遍输入法，把刚发的消息覆盖掉，所以隔一会儿要补发几次。

//! 补发的时刻表。

use crate::model::WindowId;

/// 切到前台后补发的延迟（毫秒）。
pub const FOREGROUND_DELAYS: [u64; 3] = [60, 180, 450];
/// 单击后补发的延迟（毫秒）。
pub const CLICK_DELAYS: [u64; 2] = [60, 180];
/// 两个补发时刻相距不到这么久就合并成一次。
const MERGE_WITHIN: u64 = 25;

/// 对一个客户端窗口的补发时刻表。
#[derive(Debug, Default)]
pub struct RearmSchedule {
    /// 要补发的窗口。
    target: Option<WindowId>,
    /// 还没到的时刻，从早到晚。
    deadlines: Vec<u64>,
}

impl RearmSchedule {
    /// 给 `window` 加上补发时刻。换了窗口时旧窗口的时刻作废。
    pub fn schedule(&mut self, window: WindowId, delays: &[u64], now: u64) {
        if self.target != Some(window) {
            self.target = Some(window);
            self.deadlines.clear();
        }
        for delay in delays {
            let at = now + delay;
            // 单击与切到前台常常同时发生，挨得很近的两次补发没有意义。
            if !self.deadlines.iter().any(|d| d.abs_diff(at) < MERGE_WITHIN) {
                self.deadlines.push(at);
            }
        }
        self.deadlines.sort_unstable();
    }

    /// 清空：客户端离开前台。
    pub fn clear(&mut self) {
        self.target = None;
        self.deadlines.clear();
    }

    /// 取走到点的时刻；至少有一个到点时返回要补发的窗口（几个同时到点也只补发一次）。
    pub fn take_due(&mut self, now: u64) -> Option<WindowId> {
        let due = self.deadlines.iter().take_while(|&&at| at <= now).count();
        self.deadlines.drain(..due);
        if due > 0 { self.target } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用的窗口。
    const A: WindowId = WindowId(1);
    const B: WindowId = WindowId(2);

    /// 到点后各补发一次，之后没有了。
    #[test]
    fn fires_each_deadline_once() {
        let mut schedule = RearmSchedule::default();
        schedule.schedule(A, &FOREGROUND_DELAYS, 1_000);
        assert_eq!(schedule.take_due(1_059), None);
        assert_eq!(schedule.take_due(1_060), Some(A));
        assert_eq!(schedule.take_due(1_061), None);
        // 主循环耽搁后两个时刻同时到点：只补发一次。
        assert_eq!(schedule.take_due(1_500), Some(A));
        assert_eq!(schedule.take_due(9_999), None);
    }

    /// 换窗口时旧窗口的时刻作废；清空后不再补发。
    #[test]
    fn switching_window_drops_old_deadlines() {
        let mut schedule = RearmSchedule::default();
        schedule.schedule(A, &FOREGROUND_DELAYS, 0);
        schedule.schedule(B, &CLICK_DELAYS, 10);
        assert_eq!(schedule.take_due(70), Some(B));
        assert_eq!(schedule.take_due(190), Some(B));
        assert_eq!(schedule.take_due(1_000), None);
        schedule.schedule(A, &CLICK_DELAYS, 2_000);
        schedule.clear();
        assert_eq!(schedule.take_due(3_000), None);
    }

    /// 挨得很近的两次合并。
    #[test]
    fn near_deadlines_are_merged() {
        let mut schedule = RearmSchedule::default();
        schedule.schedule(A, &[60], 0);
        schedule.schedule(A, &[60], 20);
        assert_eq!(schedule.take_due(60), Some(A));
        assert_eq!(schedule.take_due(200), None);
    }
}
