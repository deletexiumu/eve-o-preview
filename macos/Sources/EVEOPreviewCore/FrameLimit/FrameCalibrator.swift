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

    /// 一段测量多久，单位秒。
    public static let windowSeconds = 4.0
    /// 一轮校准最多多久。期间捕获帧率提高，有额外开销，所以要有期限。
    public static let roundSeconds = 30.0
    /// 校准期间的捕获帧率。
    static let measuringFPS = 60
    /// 两轮校准之间隔多久。场景变了（出站、进入战斗）每帧成本会变，要定期重测。
    public static let recheckSeconds = 60.0

    /// 每帧成本的估计。
    public private(set) var estimator = FrameCostEstimator()
    /// 本轮校准的截止时刻。
    private var roundEnds: Double
    /// 正在进行的一段测量。
    private var begun: (at: Double, reading: Reading)?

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

    /// 用最新的读数推进一步。约每 0.5 秒调用一次；`reading` 为 nil 表示此刻测不到。
    ///
    /// 成本变了时，调用方要按新的成本重新算运行时间。
    public mutating func advance(_ reading: Reading?, target: Int, isAtFloor: Bool, now: Double) {
        if now >= roundEnds + Self.recheckSeconds { roundEnds = now + Self.roundSeconds }
        guard let reading else {
            begun = nil
            return
        }
        guard let start = begun, reading.continues(start.reading) else {
            begun = (now, reading)
            return
        }
        let elapsed = now - start.at
        guard elapsed >= Self.windowSeconds else { return }
        begun = (now, reading)
        // 一帧都没收到：流停了（例如锁屏），说明不了客户端画了多少。
        guard reading.counts.received > start.reading.counts.received else { return }
        let actual = Double(reading.counts.rendered - start.reading.counts.rendered) / elapsed
        let isSettled = estimator.observe(actual: actual, target: target, captureFPS: reading.captureFPS,
                                          isAtFloor: isAtFloor)
        // 已经准了就提前结束本轮，把捕获帧率降回去。
        if isSettled, isMeasuring(now: now) { roundEnds = now }
    }
}
