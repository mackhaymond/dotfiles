// bind-runner: runs the command of a hotkey when Karabiner says it was pressed.
//
// Why it exists: Karabiner's `shell_command` starts the command from its
// Console-User-Server, which launchd runs at priority 20 (its plist has no
// ProcessType). Everything it starts is stuck there, below any build or
// simulator: under load a yabai bind took 0.7-1 s, against ~50 ms at normal
// priority (measured 2026-12-23). Karabiner has no setting for it, so it sends
// the bind here instead (`send_user_command`) and this process, started as an
// Interactive LaunchAgent, runs it. If Karabiner ever ships that one line
// (ProcessType = Interactive on the Console-User-Server), delete this and let
// skhd-to-karabiner.py emit shell_command again.
//
// A message is {"bind": "<command>"}. It is run only if exactly that command is
// one of the send_user_command payloads in karabiner.json, so the socket is not
// a way for some other (say, sandboxed) process to run what it likes.
//
// launchd owns the socket (Sockets in the plist): a press while this process
// restarts waits in it instead of being lost.
//
// Needs Accessibility: what it starts inherits it, and yabai_workspace.sh's
// yabai-axfocus has to have it (else it falls back to yabai's own focus, which
// breaks hover in Zen). `kill -USR1` asks for the permission on screen.
// Signed with a fixed identity, so a rebuild keeps the grant.

import ApplicationServices
import Foundation

let home = NSHomeDirectory()
let config = ProcessInfo.processInfo.environment["BIND_RUNNER_CONFIG"] ?? home + "/.config/karabiner/karabiner.json"

func log(_ s: String) {
    let f = DateFormatter()
    f.locale = Locale(identifier: "en_US_POSIX")
    f.dateFormat = "yyyy-MM-dd HH:mm:ss.SSS"
    print("\(f.string(from: Date())) \(s)")
    fflush(stdout)
}

// ─── the commands karabiner.json may ask for ────────────────────────────────

var allowed = Set<String>()
var stamp = timespec()
var ranOne = false

func collect(_ node: Any, into out: inout Set<String>) {
    if let list = node as? [Any] {
        for v in list { collect(v, into: &out) }
    } else if let dict = node as? [String: Any] {
        if let cmd = dict["send_user_command"] as? [String: Any],
           let payload = cmd["payload"] as? [String: Any], let bind = payload["bind"] as? String {
            out.insert(bind)
        }
        for v in dict.values { collect(v, into: &out) }
    }
}

/// Re-read karabiner.json if it changed. A file caught half-written keeps the
/// previous set, and is read again at the next press.
func refresh() {
    var st = stat()
    guard stat(config, &st) == 0 else { return }
    if st.st_mtimespec.tv_sec == stamp.tv_sec && st.st_mtimespec.tv_nsec == stamp.tv_nsec { return }
    guard let data = FileManager.default.contents(atPath: config),
          let json = try? JSONSerialization.jsonObject(with: data) else {
        log("karabiner.json could not be read; keeping \(allowed.count) binds")
        return
    }
    var found = Set<String>()
    collect(json, into: &found)
    allowed = found
    stamp = st.st_mtimespec
    log("\(allowed.count) binds from karabiner.json")
}

// ─── running one ────────────────────────────────────────────────────────────

func run(_ command: String) {
    var attr: posix_spawnattr_t?
    var files: posix_spawn_file_actions_t?
    posix_spawnattr_init(&attr)
    posix_spawn_file_actions_init(&files)
    defer { posix_spawnattr_destroy(&attr); posix_spawn_file_actions_destroy(&files) }
    // We ignore SIGCHLD (nobody waits for a bind). The command must not inherit that.
    var all = sigset_t(), none = sigset_t()
    sigfillset(&all)
    sigemptyset(&none)
    posix_spawnattr_setsigdefault(&attr, &all)
    posix_spawnattr_setsigmask(&attr, &none)
    posix_spawnattr_setflags(&attr, Int16(POSIX_SPAWN_SETSIGDEF | POSIX_SPAWN_SETSIGMASK |
                                          POSIX_SPAWN_CLOEXEC_DEFAULT | POSIX_SPAWN_SETSID))
    posix_spawn_file_actions_addopen(&files, 0, "/dev/null", O_RDONLY, 0)
    posix_spawn_file_actions_addopen(&files, 1, "/dev/null", O_WRONLY, 0)
    posix_spawn_file_actions_addopen(&files, 2, "/dev/null", O_WRONLY, 0)
    let argv: [UnsafeMutablePointer<CChar>?] = ["/bin/sh", "-c", command].map { strdup($0) } + [nil]
    defer { argv.forEach { free($0) } }
    var pid: pid_t = 0
    let err = posix_spawn(&pid, "/bin/sh", &files, &attr, argv, environ)
    if err != 0 { log("could not start (\(String(cString: strerror(err)))): \(command)") }
}

func handle(_ data: Data) {
    guard let msg = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
          let bind = msg["bind"] as? String else {
        log("ignored a message that is not a bind (\(data.count) bytes)")
        return
    }
    refresh()
    guard allowed.contains(bind) else {
        log("refused, not in karabiner.json: \(bind.prefix(200))")
        return
    }
    run(bind)
    if !ranOne { ranOne = true; log("first bind since the start ran") }
}

func receive(_ fd: Int32) -> Data? {
    var buf = [UInt8](repeating: 0, count: 65536)
    let n = recv(fd, &buf, buf.count, MSG_DONTWAIT)
    return n >= 0 ? Data(buf[0..<n]) : nil
}

// ─── start ──────────────────────────────────────────────────────────────────

@_silgen_name("launch_activate_socket")
func launch_activate_socket(_ name: UnsafePointer<CChar>, _ fds: UnsafeMutablePointer<UnsafeMutablePointer<Int32>?>,
                            _ count: UnsafeMutablePointer<Int>) -> Int32

signal(SIGCHLD, SIG_IGN)
var fds: UnsafeMutablePointer<Int32>?
var count = 0
let err = launch_activate_socket("bind", &fds, &count)
guard err == 0, count == 1, let fd = fds?[0] else {
    log("no socket from launchd (\(String(cString: strerror(err)))): run it as com.mackhaymond.bind-runner")
    exit(1)
}
refresh()
log("started, accessibility: \(AXIsProcessTrusted() ? "yes" : "NO")")

let queue = DispatchQueue(label: "binds", qos: .userInteractive)
let source = DispatchSource.makeReadSource(fileDescriptor: fd, queue: queue)
// Also what was pressed while we were down: it is still in the socket.
source.setEventHandler { while let d = receive(fd) { handle(d) } }
source.resume()

signal(SIGUSR1, SIG_IGN)
let ask = DispatchSource.makeSignalSource(signal: SIGUSR1, queue: .main)
ask.setEventHandler {
    let prompt = [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary
    log("accessibility: \(AXIsProcessTrustedWithOptions(prompt) ? "yes" : "NO, asking")")
}
ask.resume()
dispatchMain()
