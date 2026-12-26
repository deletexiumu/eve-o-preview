// SPDX-License-Identifier: GPL-3.0-or-later
//
// 一个后台客户端的校准过程（docs/design-fps-limit.md 4.2 节），纯逻辑：什么时候测、哪些测量可信、
// 需要多高的捕获帧率。怎样由测到的帧数调整成本在 `FrameCostEstimator`。

/// 捕获流累计数到的帧数。
public struct FrameCounts: Sendable, Equatable {
    /// 捕获流交出的帧。系统每次合成都会交出一帧，客户端没画新画面时也一样，只说明流在工作。
    public var received: Int
    /// 内容与上一帧不同的帧，即客户端真正画出的新画面。
    public var rendered: Int

    /// 用两个累计值建一份计数。
    public init(received: Int, rendered: Int) {
        self.received = received
        self.rendered = rendered
    }
}

/// 一个后台客户端的校准。
public struct FrameCalibrator: Sendable {
    /// 某一时刻读到的数。
    public struct Reading: Sendable, Equatable {
        /// 累计帧数。
        public var counts: FrameCounts
        /// 累计的临时放行次数。
        public var holds: Int
        /// 每个周期运行多少毫秒。
        public var run: Double
        /// 捕获流的帧率上限。
        public var captureFPS: Int

        /// 用四个数建一份读数。
        public init(counts: FrameCounts, holds: Int, run: Double, captureFPS: Int) {
            self.counts = counts
            self.holds = holds
            self.run = run
            self.captureFPS = captureFPS
        }

        /// 能否与更早的一份读数相减：中途没有放行过，运行时间与捕获帧率没变，计数没有重来。
        func continues(_ begun: Reading) -> Bool {
            holds == begun.holds && run == begun.run && captureFPS == begun.captureFPS
                && counts.received >= begun.counts.received && counts.rendered >= begun.counts.rendered
        }
    }

    /// 一段测量多久，单位秒。加上推进间隔带来的误差后要短于 5 秒：限帧器每 5 秒左右会为读窗口标题
    /// 放行一次客户端，再长就等不到一段干净的测量。
    public static let windowSeconds = 3.5
    /// 一轮校准最多多久。期间捕获帧率提高，有额外开销，所以要有期限。
    public static let roundSeconds = 30.0
    /// 校准期间的捕获帧率。
    static let measuringFPS = 60
    /// 两轮校准之间隔多久。场景变了（出站、进入战斗）每帧成本会变，要定期重测。
    public static let recheckSeconds = 60.0

    /// 每周期运行不到这么多毫秒时，几秒里一帧都没画完是可能的。实测 0.54 毫秒时每秒约 1.3 帧。
    static let starvedRun = 1.0

    /// 每帧成本的估计。
    public private(set) var estimator = FrameCostEstimator()
    /// 本轮校准的截止时刻。
    private var roundEnds: Double
    /// 正在进行的一段测量。
    private var begun: (at: Double, reading: Reading)?
    /// 上次推进以来是否测不到过（放行、最小化、没有捕获流）。
    private var isInterrupted = false

    /// 客户端开始受限时建一个，立即开始第一轮。
    public init(now: Double) { roundEnds = now + Self.roundSeconds }

    /// 目标变了：成本沿用，重新开始一轮。
    public mutating func targetChanged(now: Double) {
        estimator.targetChanged()
        begun = nil
        roundEnds = now + Self.roundSeconds
    }

    /// 本轮校准是否还在进行。
    public func isMeasuring(now: Double) -> Bool { now < roundEnds }

    /// 本轮校准需要的捕获帧率；不在校准时返回 nil。
    ///
    /// 固定用 60：被限的客户端出帧时刻不均匀，两帧落进同一个捕获间隔就只数到一帧，
    /// 捕获帧率越低少数得越多。一轮通常几秒就结束，开销不大。
    public func captureFPS(now: Double) -> Int? { isMeasuring(now: now) ? Self.measuringFPS : nil }

    /// 客户端退出受限名单时立即调用：之后它全速运行，进行中的测量作废。
    public mutating func interrupt() {
        begun = nil
        isInterrupted = true
    }

    /// 用最新的读数推进一步。约每 0.5 秒调用一次；`reading` 为 nil 表示此刻测不到。
    ///
    /// 成本变了时，调用方要按新的成本重新算运行时间。
    public mutating func advance(_ reading: Reading?, target: Int, isAtFloor: Bool, now: Double) {
        guard let reading else { return interrupt() }
        // 刚重新受限，或离上一轮够久了：开始新的一轮。
        if !isMeasuring(now: now), isInterrupted || now >= roundEnds + Self.recheckSeconds {
            roundEnds = now + Self.roundSeconds
        }
        isInterrupted = false
        guard let start = begun, reading.continues(start.reading) else {
            begun = (now, reading)
            return
        }
        let elapsed = now - start.at
        guard elapsed >= Self.windowSeconds else { return }
        begun = (now, reading)
        // 收到的帧太少：流停了或时断时续（例如锁屏、显示器休眠），说明不了客户端画了多少。
        let received = Double(reading.counts.received - start.reading.counts.received)
        guard received >= elapsed * Double(reading.captureFPS) / 2, received > 0 else { return }
        let rendered = reading.counts.rendered - start.reading.counts.rendered
        // 运行时间不算短却一帧都没有变化：是画面静止，不是来不及画。当成偏低会把成本一路调到上限。
        guard rendered > 0 || reading.run < Self.starvedRun else { return }
        let isSettled = estimator.observe(actual: Double(rendered) / elapsed, target: target,
                                          captureFPS: reading.captureFPS, isAtFloor: isAtFloor)
        // 已经准了就提前结束本轮，把捕获帧率降回去。
        if isSettled, isMeasuring(now: now) { roundEnds = now }
    }
}
