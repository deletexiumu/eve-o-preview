// SPDX-License-Identifier: GPL-3.0-or-later
//
// Windows 端的两个计时规则（docs/design-ime-follow.md 第 4 节）。时刻一律由调用方传入（单调时钟的毫秒数），
// 这里不读时钟，测试可以直接给数。
// - RearmSchedule：EVE 切到前台后会再处理一遍焦点，把刚发的「显示候选框」覆盖掉，所以隔一会儿要补发几次。
// - MoveGuard：别的程序也在移动候选框时两边会互相拉扯，移动过于频繁就停一会儿。

//! 补发的时刻表与防争抢。

use crate::model::WindowId;

/// 切到前台后补发的延迟（毫秒）。
pub const FOREGROUND_DELAYS: [u64; 3] = [60, 180, 450];
/// 单击后补发的延迟（毫秒）。
pub const CLICK_DELAYS: [u64; 1] = [60];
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

/// 一个计数周期的长度（毫秒）。
const GUARD_WINDOW: u64 = 1_000;
/// 一个周期里最多移动几次。真机上每个按键约 2 次（输入法放回几次就移动几次），连打时每秒几十次，离上限还远。
const GUARD_LIMIT: u32 = 240;
/// 判定为争抢后停多久（毫秒）。
const GUARD_PAUSE: u64 = 5_000;

/// 这一次移动能不能做。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovePermit {
    /// 可以移动。
    Allowed,
    /// 刚刚判定为争抢，从现在起停一会儿；调用方记一条日志。
    JustPaused,
    /// 仍在停手期间。
    Paused,
}

/// 防止与别的程序无休止地互相移动。
#[derive(Debug, Default)]
pub struct MoveGuard {
    /// 当前计数周期的起点。
    window_start: u64,
    /// 当前周期里已移动的次数。
    count: u32,
    /// 停手到这个时刻为止。
    paused_until: Option<u64>,
}

impl MoveGuard {
    /// 准备移动一次：返回能不能移动，并计数。
    pub fn request(&mut self, now: u64) -> MovePermit {
        if let Some(until) = self.paused_until {
            if now < until {
                return MovePermit::Paused;
            }
            // 停够了，从头计数。
            self.paused_until = None;
            self.count = 0;
        }
        if self.count == 0 || now.saturating_sub(self.window_start) >= GUARD_WINDOW {
            self.window_start = now;
            self.count = 0;
        }
        self.count += 1;
        if self.count > GUARD_LIMIT {
            self.paused_until = Some(now + GUARD_PAUSE);
            return MovePermit::JustPaused;
        }
        MovePermit::Allowed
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

    /// 1 秒内超过上限就停 5 秒，之后恢复。
    #[test]
    fn guard_pauses_when_fighting() {
        let mut guard = MoveGuard::default();
        for i in 0..240 {
            assert_eq!(guard.request(i), MovePermit::Allowed);
        }
        assert_eq!(guard.request(240), MovePermit::JustPaused);
        assert_eq!(guard.request(5_239), MovePermit::Paused);
        assert_eq!(guard.request(5_240), MovePermit::Allowed);
    }

    /// 正常打字：次数分散在几个周期里，不会停。
    #[test]
    fn guard_allows_normal_typing() {
        let mut guard = MoveGuard::default();
        for i in 0..1_000 {
            assert_eq!(guard.request(i * 20), MovePermit::Allowed);
        }
    }
}
