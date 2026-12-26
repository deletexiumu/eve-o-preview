// SPDX-License-Identifier: GPL-3.0-or-later
//
// 后台客户端的脉冲暂停（docs/design-fps-limit.md 4.3 节）。
//
// 每个受限的客户端每 9 毫秒收到一次 SIGCONT，运行一小段后收到 SIGSTOP。不注入、不读写它的内存。
// 一条实时线程管理全部客户端，睡到「下一个到期的动作」为止；没有客户端受限时睡在信号量上，没有开销。
//
// 不让客户端停在暂停状态，靠四件事：
// 1. SIGSTOP 只在持锁时发出。放行也在同一把锁里移除条目并发 SIGCONT，所以放行返回之后不会再有迟到的 SIGSTOP。
// 2. 主线程要不断续期。超过 2 秒没有续期说明主线程卡住，前台可能换了却没处理，线程自己全部放行。
// 3. 守护进程（PacerGuard.swift）兜底本进程崩溃、被强制结束或被挂起的情形；它不可用时不限帧。
// 4. 进程已退出（kill 返回错误）时立即移除条目，不会误伤后来复用同一 PID 的进程。

import Darwin
import EVEOPreviewCore
import Foundation
import os

/// 可以临时放行客户端的对象。AX 读写用它：受限的客户端要等下一帧才回消息，会接近消息超时（事实 F4）。
protocol ProcessHolding: Sendable {
    /// 临时放行，直到配对的 `endHold`。没有受限的客户端也可以调用，没有影响。
    func beginHold(_ pid: Int32)
    /// 结束临时放行。
    func endHold(_ pid: Int32)
    /// 此刻是否在限帧名单里。
    func isPaced(_ pid: Int32) -> Bool
}

/// 用 SIGSTOP 与 SIGCONT 限帧。
public final class ProcessPacer: ProcessHolding {
    /// 一个受限的客户端。
    private struct Entry {
        /// 每个周期运行多久，mach 时间。
        var run: UInt64
        /// 我们是否已让它停下。
        var isStopped = false
        /// 下一个动作的时刻，mach 时间。
        var nextAt: UInt64
    }

    /// 锁内的状态。
    private struct State {
        /// PID → 受限的客户端。
        var entries: [Int32: Entry] = [:]
        /// PID → 正在进行的临时放行数。
        var holds: [Int32: Int] = [:]
        /// PID → 累计的临时放行数。
        var holdTotals: [Int32: Int] = [:]
        /// 续期到什么时刻。
        var leaseUntil: UInt64 = 0
        /// 守护进程；没有客户端受限时可以为 nil。
        var guardian: PacerGuard?
        /// 线程是否已建。
        var hasThread = false
    }

    /// 续期的有效时间。
    static let leaseMilliseconds = 2000.0
    /// 心跳的间隔。
    static let heartbeatMilliseconds = 100.0
    /// 线程每次最多睡多久：新加的客户端、续期与结束放行最迟这么久之后生效。
    static let maximumSleep = 5.0

    /// 做不下去时在主线程调用。
    @MainActor public var onFailure: (@MainActor () -> Void)?

    /// 状态与锁。os_unfair_lock 带优先级传递，主线程短暂持锁不会拖慢实时线程。
    private let state = OSAllocatedUnfairLock(uncheckedState: State())
    /// 从没有客户端变为有客户端时叫醒线程。
    private let wakeUp = DispatchSemaphore(value: 0)
    /// 一个周期的长度，mach 时间。
    private let period = MachClock.ticks(milliseconds: PulseMath.periodMilliseconds)
    /// 守护进程用的可执行文件；默认是本进程自己的。
    private let executable: String
    /// 日志。
    private let log = PlatformLog.logger("Pacer")

    /// 建一个限帧器，不立即起线程与守护进程。
    public init(executable: String? = nil) {
        self.executable = executable ?? Bundle.main.executablePath ?? CommandLine.arguments[0]
    }

    // MARK: - ProcessPacing

    @MainActor @discardableResult public func apply(_ runs: [Int32: Double]) -> Bool {
        let wanted = runs.filter { $0.key > 1 && $0.key != getpid() }
        let isStarting = !wanted.isEmpty && state.withLockUnchecked { $0.guardian == nil }
        if isStarting {
            guard let guardian = PacerGuard(executable: executable) else {
                log.error("限帧的守护进程没有起来，不限帧")
                return false
            }
            state.withLockUnchecked { $0.guardian = guardian }
        }
        let now = MachClock.now
        let lease = now + MachClock.ticks(milliseconds: Self.leaseMilliseconds)
        let outcome = state.withLockUnchecked { state -> (ok: Bool, startsThread: Bool, wakes: Bool) in
            // 不再受限的先放行。
            for pid in state.entries.keys where wanted[pid] == nil { Self.release(pid, in: &state) }
            state.holdTotals = state.holdTotals.filter { wanted[$0.key] != nil }
            guard !wanted.isEmpty else {
                _ = state.guardian?.setPIDs([])
                return (true, false, false)
            }
            // 先告诉守护进程，再把新客户端交给线程。
            guard state.guardian?.setPIDs(wanted.keys) == true else {
                Self.releaseEverything(in: &state)
                return (false, false, false)
            }
            let wasIdle = state.entries.isEmpty
            let added = wanted.keys.filter { state.entries[$0] == nil }.sorted()
            for (pid, milliseconds) in wanted {
                let run = min(MachClock.ticks(milliseconds: milliseconds), period - 1)
                state.entries[pid, default: Entry(run: run, nextAt: now)].run = run
            }
            // 新客户端的相位错开，免得几个客户端同时醒来抢同几个核心。
            for (index, pid) in added.enumerated() {
                state.entries[pid]?.nextAt = now + period * UInt64(index) / UInt64(max(added.count, 1))
            }
            state.leaseUntil = lease
            let startsThread = !state.hasThread
            state.hasThread = true
            return (true, startsThread, wasIdle)
        }
        if outcome.startsThread { startThread() }
        if outcome.wakes { wakeUp.signal() }
        if !outcome.ok { log.error("限帧的守护进程已断开，全部放行") }
        return outcome.ok
    }

    @MainActor public func renewLease() {
        let lease = MachClock.now + MachClock.ticks(milliseconds: Self.leaseMilliseconds)
        state.withLockUnchecked { $0.leaseUntil = lease }
    }

    @MainActor public func holdCount(_ pid: Int32) -> Int {
        state.withLockUnchecked { $0.holdTotals[pid] ?? 0 }
    }

    @MainActor public func releaseAll() {
        state.withLockUnchecked { Self.releaseEverything(in: &$0) }
    }

    @MainActor public func recover(_ pid: Int32) {
        // 已在名单里的由线程管，不用补。
        guard pid > 1, !isPaced(pid) else { return }
        kill(pid, SIGCONT)
    }

    // MARK: - ProcessHolding

    func beginHold(_ pid: Int32) {
        state.withLockUnchecked { state in
            state.holds[pid, default: 0] += 1
            guard var entry = state.entries[pid] else { return }
            state.holdTotals[pid, default: 0] += 1
            if entry.isStopped {
                kill(pid, SIGCONT)
                entry.isStopped = false
                state.entries[pid] = entry
            }
        }
    }

    func endHold(_ pid: Int32) {
        state.withLockUnchecked { state in
            let left = (state.holds[pid] ?? 1) - 1
            state.holds[pid] = left > 0 ? left : nil
        }
    }

    func isPaced(_ pid: Int32) -> Bool {
        state.withLockUnchecked { $0.entries[pid] != nil }
    }

    // MARK: - 锁内的动作

    /// 放行并移除一个客户端。
    private static func release(_ pid: Int32, in state: inout State) {
        // 不看 isStopped，一律补发：对没有停着的进程没有影响，换来的是不会漏。
        if state.entries.removeValue(forKey: pid) != nil { kill(pid, SIGCONT) }
    }

    /// 放行全部客户端并结束守护进程。
    private static func releaseEverything(in state: inout State) {
        for pid in Array(state.entries.keys) { release(pid, in: &state) }
        state.guardian = nil
    }

    // MARK: - 线程

    /// 线程一轮之后该做什么。
    private enum Next {
        /// 没有客户端受限，等叫醒。
        case idle
        /// 睡到这个时刻。
        case sleep(until: UInt64)
    }

    /// 起线程。线程与限帧器同寿命：限帧器由平台服务持有，存在到应用退出。
    private func startThread() {
        let thread = Thread { [self] in loop() }
        thread.name = "EVEOPreview.Pacer"
        thread.qualityOfService = .userInteractive
        thread.start()
    }

    /// 线程体。
    private func loop() {
        Self.makeRealtime()
        let heartbeat = MachClock.ticks(milliseconds: Self.heartbeatMilliseconds)
        var nextBeat: UInt64 = 0
        while true {
            switch step() {
            case .idle:
                wakeUp.wait()
            case .sleep(let until):
                let now = MachClock.now
                if now >= nextBeat {
                    nextBeat = now + heartbeat
                    beat()
                }
                mach_wait_until(until)
            }
        }
    }

    /// 执行全部到期的动作，返回下一次该什么时候醒。
    private func step() -> Next {
        state.withLockUnchecked { state in
            guard !state.entries.isEmpty else { return .idle }
            let limit = MachClock.now + MachClock.ticks(milliseconds: Self.maximumSleep)
            var next = limit
            let isExpired = MachClock.now > state.leaseUntil
            for pid in Array(state.entries.keys) {
                guard var entry = state.entries[pid] else { continue }
                // 主线程没有续期，或正在临时放行：保持运行。
                if isExpired || state.holds[pid] != nil {
                    // 0 号信号只探测：进程已退出就移除，免得 PID 被别的进程接着用时误发信号。
                    guard kill(pid, entry.isStopped ? SIGCONT : 0) == 0 else {
                        state.entries[pid] = nil
                        continue
                    }
                    // 没有续期时客户端是全速的，这段时间的帧数不能拿来校准，与临时放行一样记一次。
                    if isExpired { state.holdTotals[pid, default: 0] += 1 }
                    entry.isStopped = false
                    entry.nextAt = limit
                    state.entries[pid] = entry
                    continue
                }
                // 每个动作都取当时的时刻：线程醒晚了，也只是这一段变长，不会把两次暂停连在一起。
                let now = MachClock.now
                if now >= entry.nextAt {
                    let signal = entry.isStopped ? SIGCONT : SIGSTOP
                    guard kill(pid, signal) == 0 else {
                        state.entries[pid] = nil
                        continue
                    }
                    entry.isStopped.toggle()
                    entry.nextAt = now + (entry.isStopped ? period - entry.run : entry.run)
                    state.entries[pid] = entry
                }
                next = min(next, entry.nextAt)
            }
            return .sleep(until: next)
        }
    }

    /// 写一次心跳；守护进程不在了就全部放行，并通知主线程。
    private func beat() {
        let isAlive = state.withLockUnchecked { state -> Bool in
            guard let guardian = state.guardian else { return true }
            if guardian.beat() { return true }
            Self.releaseEverything(in: &state)
            return false
        }
        guard !isAlive else { return }
        log.error("限帧的守护进程已断开，全部放行")
        DispatchQueue.main.async { [weak self] in
            MainActor.assumeIsolated { self?.onFailure?() }
        }
    }

    /// 把当前线程设成实时线程：每 9 毫秒要准时醒两次，普通优先级在满载时会晚几毫秒，
    /// 暂停就会超过音频周期。每次醒来只发几个信号，1 毫秒的计算量足够。
    private static func makeRealtime() {
        var policy = thread_time_constraint_policy_data_t(
            period: UInt32(MachClock.ticks(milliseconds: 4)),
            computation: UInt32(MachClock.ticks(milliseconds: 0.5)),
            constraint: UInt32(MachClock.ticks(milliseconds: 1)),
            preemptible: 1)
        let count = MemoryLayout<thread_time_constraint_policy_data_t>.size / MemoryLayout<integer_t>.size
        _ = withUnsafeMutablePointer(to: &policy) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: count) {
                thread_policy_set(pthread_mach_thread_np(pthread_self()), thread_policy_flavor_t(THREAD_TIME_CONSTRAINT_POLICY),
                                  $0, mach_msg_type_number_t(count))
            }
        }
    }
}

/// 遵循写在扩展里：写在类的声明上时，编译器会把整个类当成主线程隔离，限帧线程就调用不了 `loop()`。
extension ProcessPacer: ProcessPacing {}
