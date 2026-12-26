// SPDX-License-Identifier: GPL-3.0-or-later
//
// 限帧的守护进程（docs/design-fps-limit.md 4.3 节）。
//
// 限帧时客户端大部分时间处于 SIGSTOP 状态。本应用崩溃、被强制结束或被调试器挂起的那一刻，客户端很可能正停着，
// 没有人再叫醒它，看起来就是游戏死机。所以限帧之前先起一个子进程，把「可能被暂停的 PID」告诉它：
// - 主进程的限帧线程每 100 毫秒写一次心跳；子进程 500 毫秒没收到就给名单里的客户端发 SIGCONT，然后继续等。
// - 主进程不论怎样结束，管道都会关闭；子进程发一遍 SIGCONT 后退出。
// 子进程用的是同一个可执行文件加参数 `--pacer-guard`，在建 NSApplication 之前就进入 `runIfRequested()`，
// 不出现在 Dock 与菜单栏，也不碰窗口服务。
//
// 管道上的协议，每条以换行结束：`S 12,34` 换名单，`H` 心跳。主进程一侧只在持有限帧器的锁时写，不会交错。

import Darwin
import EVEOPreviewCore
import Foundation

/// 守护进程的主进程一侧：起子进程、写名单与心跳。
final class PacerGuard: Sendable {
    /// 让可执行文件以守护进程运行的参数。
    static let argument = "--pacer-guard"
    /// 子进程多久没收到心跳就放行。
    static let heartbeatTimeoutMilliseconds: Int32 = 500

    /// 管道的写端。
    private let writeEnd: Int32
    /// 子进程的 PID。
    private let pid: pid_t

    /// 起一个子进程；失败时返回 nil。
    init?(executable: String) {
        var fds: [Int32] = [-1, -1]
        guard pipe(&fds) == 0 else { return nil }
        // 写端只留在本进程：被别的子进程继承的话，本进程结束后管道不会关闭。
        // 对方不在时写入返回错误而不是用 SIGPIPE 结束本进程；对方卡住时返回错误而不是卡住限帧线程。
        _ = fcntl(fds[1], F_SETFD, FD_CLOEXEC)
        _ = fcntl(fds[1], F_SETNOSIGPIPE, 1)
        _ = fcntl(fds[1], F_SETFL, O_NONBLOCK)
        guard let child = Self.spawn(executable: executable, readEnd: fds[0]) else {
            close(fds[0])
            close(fds[1])
            return nil
        }
        close(fds[0])
        writeEnd = fds[1]
        pid = child
    }

    deinit {
        // 关闭写端就是让子进程收尾退出；另开一个线程等它，避免留下僵尸进程，也不卡住主线程。
        close(writeEnd)
        let child = pid
        DispatchQueue.global(qos: .utility).async {
            var status: Int32 = 0
            waitpid(child, &status, 0)
        }
    }

    /// 换名单。必须在第一次暂停新客户端之前调用。返回假表示守护进程已不可用。
    func setPIDs(_ pids: some Sequence<Int32>) -> Bool {
        write("S " + pids.map(String.init).joined(separator: ",") + "\n")
    }

    /// 写一次心跳。返回假表示守护进程已不可用。
    func beat() -> Bool {
        write("H\n")
    }

    /// 写一条消息。管道写端是非阻塞的，写不完整（对方长时间没读）也算失败。
    private func write(_ text: String) -> Bool {
        var bytes = Array(text.utf8)
        return Darwin.write(writeEnd, &bytes, bytes.count) == bytes.count
    }

    /// 起子进程：标准输入接管道的读端，其余文件描述符不继承，并脱离当前会话。
    private static func spawn(executable: String, readEnd: Int32) -> pid_t? {
        var actions: posix_spawn_file_actions_t?
        var attributes: posix_spawnattr_t?
        posix_spawn_file_actions_init(&actions)
        posix_spawnattr_init(&attributes)
        defer {
            posix_spawn_file_actions_destroy(&actions)
            posix_spawnattr_destroy(&attributes)
        }
        posix_spawn_file_actions_adddup2(&actions, readEnd, STDIN_FILENO)
        posix_spawn_file_actions_addopen(&actions, STDOUT_FILENO, "/dev/null", O_WRONLY, 0)
        posix_spawn_file_actions_addopen(&actions, STDERR_FILENO, "/dev/null", O_WRONLY, 0)
        // 脱离会话：在终端里运行时，Ctrl+C 不会把两个进程一起结束。
        posix_spawnattr_setflags(&attributes, Int16(POSIX_SPAWN_CLOEXEC_DEFAULT | POSIX_SPAWN_SETSID))
        var argv: [UnsafeMutablePointer<CChar>?] = [strdup(executable), strdup(argument), nil]
        defer { argv.forEach { free($0) } }
        var child: pid_t = 0
        return posix_spawn(&child, executable, &actions, &attributes, &argv, environ) == 0 ? child : nil
    }
}

/// 守护进程的子进程一侧。
public enum PacerGuardProcess {
    /// 本进程是以守护进程方式启动的话，运行到主进程结束后退出，不返回；否则什么都不做。
    /// 要在建 NSApplication 之前调用。
    public static func runIfRequested() {
        guard CommandLine.arguments.dropFirst().first == PacerGuard.argument else { return }
        // 只由管道决定何时退出；被一起发来的结束信号带走的话，就没有人放行客户端了。
        for signalNumber in [SIGINT, SIGTERM, SIGHUP] { signal(signalNumber, SIG_IGN) }
        run(input: STDIN_FILENO)
        exit(0)
    }

    /// 读管道，直到它关闭。
    private static func run(input: Int32) {
        var pids: [pid_t] = []
        var pending: [UInt8] = []
        var buffer = [UInt8](repeating: 0, count: 4096)
        while true {
            var descriptor = pollfd(fd: input, events: Int16(POLLIN), revents: 0)
            // 没有客户端受限时也没有心跳，一直睡到有消息为止，不空转。
            let ready = poll(&descriptor, 1, pids.isEmpty ? -1 : PacerGuard.heartbeatTimeoutMilliseconds)
            if ready == 0 {
                // 心跳断了：放行，然后继续等，主进程可能只是被调试器停住了。
                resume(pids)
                continue
            }
            if ready < 0 {
                if errno == EINTR { continue }
                break
            }
            let count = read(input, &buffer, buffer.count)
            if count < 0, errno == EINTR { continue }
            // 0 是管道关闭：主进程已经结束，或正常停用了限帧。
            guard count > 0 else { break }
            pending.append(contentsOf: buffer[0..<count])
            while let newline = pending.firstIndex(of: UInt8(ascii: "\n")) {
                let line = String(decoding: pending[..<newline], as: UTF8.self)
                pending.removeSubrange(...newline)
                guard line.hasPrefix("S") else { continue }
                pids = line.dropFirst(2).split(separator: ",").compactMap { pid_t($0) }.filter { $0 > 1 }
            }
        }
        resume(pids)
    }

    /// 给名单里的进程发 SIGCONT。对没有停着的进程没有影响。
    private static func resume(_ pids: [pid_t]) {
        for pid in pids { kill(pid, SIGCONT) }
    }
}
