// SPDX-License-Identifier: GPL-3.0-or-later
//
// 限制哪些客户端（docs/design-fps-limit.md 4.1 节），纯逻辑。
// 原则是「用户正在用或马上要用的客户端绝不暂停」，其余的都限。

import Foundation

/// 规划限帧所需的一个客户端。
public struct PacingClient: Sendable, Equatable {
    /// 进程 PID。
    public var pid: Int32
    /// 进程已经运行了多少秒；读不到时为 nil。
    public var age: Double?

    /// 用 PID 与运行时长建一个客户端。
    public init(pid: Int32, age: Double?) {
        self.pid = pid
        self.age = age
    }
}

/// 规划的输入。
public struct PacingInput: Sendable, Equatable {
    /// 全部在线的客户端。
    public var clients: [PacingClient]
    /// 当前前台。
    public var frontmost: FrontmostContext
    /// 最近一个在前台的客户端。
    public var lastActivePID: Int32?
    /// 鼠标正悬停在哪个客户端的缩略图上。
    public var hoveredPID: Int32?
    /// 临时放行的客户端与到期时刻（单调时钟秒数）。
    public var grants: [Int32: Double]
    /// 当前时刻。
    public var now: Double

    /// 用各字段建输入。
    public init(clients: [PacingClient], frontmost: FrontmostContext, lastActivePID: Int32?, hoveredPID: Int32?,
                grants: [Int32: Double], now: Double) {
        self.clients = clients
        self.frontmost = frontmost
        self.lastActivePID = lastActivePID
        self.hoveredPID = hoveredPID
        self.grants = grants
        self.now = now
    }
}

/// 限帧对象的规划器。
public enum PacingPlanner {
    /// 进程启动后多久之内不限：正在加载资源与连接服务器，限了会慢很多。
    public static let startupExemption = 60.0
    /// 要求切换到某个客户端后，放行多久。正常情况下它几十毫秒后就到前台了，之后由前台规则接管。
    public static let activationGrant = 1.0

    /// 要限帧的 PID。
    public static func pacedPIDs(_ input: PacingInput) -> Set<Int32> {
        // 前台不是客户端时（设置窗口、浏览器），最近用的那个客户端仍算正在用：它通常还看得见。
        let active: Int32?
        if case .client(let pid) = input.frontmost { active = pid } else { active = input.lastActivePID }
        return Set(input.clients.lazy.filter { client in
            if client.pid == active || client.pid == input.hoveredPID { return false }
            if let until = input.grants[client.pid], until > input.now { return false }
            // 读不到运行时长时照常限：宁可加载慢一点，也不能让限制永远不生效。
            if let age = client.age, age < startupExemption { return false }
            return true
        }.map(\.pid))
    }
}
