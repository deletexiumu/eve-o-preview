// SPDX-License-Identifier: GPL-3.0-or-later
//
// mach 时间与秒、毫秒的换算。限帧线程按 mach 时间定时，进程的 CPU 时间在 Apple 芯片上也以它为单位
// （1 个单位是 125/3 纳秒，不是 1 纳秒）。

import Darwin

/// mach 时间的换算。
enum MachClock {
    /// 系统给出的换算比例，进程运行期间不变。
    private static let timebase: mach_timebase_info_data_t = {
        var info = mach_timebase_info_data_t()
        mach_timebase_info(&info)
        // 理论上不会失败；失败时按 1 比 1，避免除以 0。
        if info.numer == 0 || info.denom == 0 { info = mach_timebase_info_data_t(numer: 1, denom: 1) }
        return info
    }()

    /// 此刻的 mach 时间。
    static var now: UInt64 { mach_absolute_time() }

    /// 毫秒换成 mach 时间。
    static func ticks(milliseconds: Double) -> UInt64 {
        UInt64(max(0, milliseconds) * 1_000_000 * Double(timebase.denom) / Double(timebase.numer))
    }

    /// mach 时间换成秒。
    static func seconds(ticks: UInt64) -> Double {
        Double(ticks) * Double(timebase.numer) / Double(timebase.denom) / 1_000_000_000
    }
}
