// What the picker knows about TVs, and where it gets it: the `tv` CLI (or a fixture
// folder while developing), plus the TVs' own app icons over ECP.
import AppKit
import Foundation

// MARK: - The JSON contract

struct TV: Decodable, Identifiable, Equatable {
    let id: String
    var name: String
    var model: String?
    var host: String?
    var power: String?
    var online: Bool
    var lastUsed: Bool

    enum CodingKeys: String, CodingKey { case id, name, model, host, power, online, lastUsed = "last_used" }

    init(id: String, name: String, model: String? = nil, host: String? = nil, power: String? = nil,
         online: Bool = true, lastUsed: Bool = false) {
        (self.id, self.name, self.model, self.host, self.power, self.online, self.lastUsed)
            = (id, name, model, host, power, online, lastUsed)
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? id
        model = try c.decodeIfPresent(String.self, forKey: .model)
        host = try c.decodeIfPresent(String.self, forKey: .host)
        power = try c.decodeIfPresent(String.self, forKey: .power)
        online = try c.decodeIfPresent(Bool.self, forKey: .online) ?? true
        lastUsed = try c.decodeIfPresent(Bool.self, forKey: .lastUsed) ?? false
    }

    /// "PowerOn" is on; DisplayOff, Standby, Ready and the rest are off.
    var isOn: Bool { online && power == "PowerOn" }
}

struct Discovery: Decodable, Equatable {
    var network: String?
    var defaultID: String?
    var tvs: [TV]

    enum CodingKeys: String, CodingKey { case network, defaultID = "default", tvs }

    init(network: String?, defaultID: String?, tvs: [TV]) {
        (self.network, self.defaultID, self.tvs) = (network, defaultID, tvs)
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        network = try c.decodeIfPresent(String.self, forKey: .network)
        defaultID = try c.decodeIfPresent(String.self, forKey: .defaultID)
        tvs = try c.decodeIfPresent([TV].self, forKey: .tvs) ?? []
    }

    /// The network's name when it is one a person would recognize; the CLI keys
    /// networks by gateway MAC ("gw-mac:…"), which is not.
    var displayNetwork: String? {
        guard let network, !network.isEmpty, !network.hasPrefix("gw-"),
              network.range(of: "([0-9a-fA-F]{2}:){5}", options: .regularExpression) == nil else { return nil }
        return network
    }
}

struct AppItem: Decodable, Identifiable, Equatable {
    let id: String
    var name: String
    var kind: String

    init(id: String, name: String, kind: String) { (self.id, self.name, self.kind) = (id, name, kind) }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? id
        kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? "app"
    }
    private enum CodingKeys: String, CodingKey { case id, name, kind }

    var isInput: Bool { kind == "input" || id.hasPrefix("tvinput.") }
    var isPreset: Bool { kind == "preset" || id.hasPrefix("preset:") }

    /// The installed app whose icon stands for this entry; nil for inputs.
    var iconApp: String? {
        if isInput { return nil }
        guard isPreset else { return id }
        let name = id.hasPrefix("preset:") ? String(id.dropFirst(7)) : id
        if let known = AppItem.presetIcons[name] { return known }
        // "preset:54000-live" and the like: lead with the app id.
        let digits = name.prefix { $0.isNumber }
        return digits.isEmpty ? nil : String(digits)
    }

    static let presetIcons = ["bbtv": "54000", "bloomberg": "54000"]

    /// An SF Symbol for entries without an icon of their own.
    var symbol: String {
        let lower = name.lowercased()
        if isPreset { return "dot.radiowaves.left.and.right" }
        if lower.contains("xbox") || lower.contains("playstation") || lower.contains("switch")
            || lower.contains("nintendo") || lower.contains("ps5") || lower.contains("ps4") { return "gamecontroller.fill" }
        if id == "tvinput.dtv" || lower.contains("live tv") || lower.contains("antenna") { return "antenna.radiowaves.left.and.right" }
        if id.hasPrefix("tvinput.hdmi") { return "cable.connector.horizontal" }
        if id == "tvinput.cvbs" || lower == "av" { return "cable.coaxial" }
        if isInput { return "tv" }
        return "play.rectangle.fill"
    }
}

struct AppList: Decodable, Equatable {
    var tv: String?
    var host: String?
    var defaultApp: String?
    var apps: [AppItem]

    enum CodingKeys: String, CodingKey { case tv, host, defaultApp = "default_app", apps }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        tv = try c.decodeIfPresent(String.self, forKey: .tv)
        host = try c.decodeIfPresent(String.self, forKey: .host)
        defaultApp = try c.decodeIfPresent(String.self, forKey: .defaultApp)
        apps = try c.decodeIfPresent([AppItem].self, forKey: .apps) ?? []
    }
}

/// The network's session: what was last put on, where, and when.
struct Session: Decodable, Equatable {
    var tv: String
    var tvName: String?
    var app: String
    var appName: String?
    var playerApp: String?
    var started: Double?

    enum CodingKeys: String, CodingKey {
        case tv, app, started, tvName = "tv_name", appName = "app_name", playerApp = "player_app"
    }

    init(tv: String, tvName: String?, app: String, appName: String?, playerApp: String?, started: Double?) {
        (self.tv, self.tvName, self.app, self.appName, self.playerApp, self.started)
            = (tv, tvName, app, appName, playerApp, started)
    }

    var item: AppItem {
        AppItem(id: app, name: appName ?? app,
                kind: app.hasPrefix("preset:") ? "preset" : app.hasPrefix("tvinput.") ? "input" : "app")
    }

    /// The app whose icon stands for it: the player app for a preset.
    var iconApp: String? { item.isInput ? nil : playerApp ?? item.iconApp }
}

struct ActiveApp: Decodable, Equatable {
    var id: String?
    var name: String?
}

/// `tv --json session [--cached]`. Branch on `status` (ended answers session:null);
/// with no session everything is null.
struct SessionReply: Decodable, Equatable {
    var network: String?
    var session: Session?
    var status: String?
    var live: Bool?
    var power: String?
    var activeApp: ActiveApp?
    var endedSession: Session?

    enum CodingKeys: String, CodingKey {
        case network, session, status, live, power, activeApp = "active_app", endedSession = "ended_session"
    }
}

private struct Reply: Decodable {
    var ok: Bool?
    var error: String?
}

struct BackendError: Error, Equatable {
    let message: String
}

typealias Done<T> = (Result<T, BackendError>) -> Void

protocol Backend {
    func discover(_ done: @escaping Done<Discovery>)
    func apps(tv: String, _ done: @escaping Done<AppList>)
    /// Never cut short: a preset is a sequence of keys, and stopping it midway leaves
    /// the TV in a half state.
    func launch(tv: String, app: String, _ done: @escaping Done<Void>)
    /// A quick remote command: ["vol", "+1"], ["mute"], ["play"], ["home"], ["on"], ["off"].
    func control(tv: String, _ command: [String], _ done: @escaping Done<Void>)
    /// The cached session, no TV I/O. Blocks; call it off the main thread.
    func cachedSession() -> SessionReply?
    /// The session checked against its TV.
    func session(_ done: @escaping Done<SessionReply>)
}

// MARK: - The tv CLI

final class CLIBackend: Backend {
    let path: String

    init() {
        let env = ProcessInfo.processInfo.environment
        path = env["TV_PICKER_CLI"] ?? (NSHomeDirectory() as NSString).appendingPathComponent(".local/bin/tv")
    }

    func discover(_ done: @escaping Done<Discovery>) { decode(["discover"], timeout: 20, done) }
    func apps(tv: String, _ done: @escaping Done<AppList>) { decode(["--tv", tv, "apps"], timeout: 20, done) }
    func session(_ done: @escaping Done<SessionReply>) { decode(["session"], timeout: 20, done) }
    /// In a session of its own: a restart of the app (build.py's kickstart takes the
    /// job's process group) never cuts a preset's key sequence short.
    func launch(tv: String, app: String, _ done: @escaping Done<Void>) {
        act(["--tv", tv, "app", app], timeout: nil, detached: true, done)
    }
    func control(tv: String, _ command: [String], _ done: @escaping Done<Void>) {
        act(["--tv", tv] + command, timeout: 15, done)
    }

    func cachedSession() -> SessionReply? {
        guard case .success(let data) = CLIBackend.execute(path, ["--json", "session", "--cached"], timeout: 3) else { return nil }
        return try? JSONDecoder().decode(SessionReply.self, from: data)
    }

    private func act(_ arguments: [String], timeout: TimeInterval?, detached: Bool = false, _ done: @escaping Done<Void>) {
        run(arguments, timeout: timeout, detached: detached) { result in
            done(result.flatMap { _ in .success(()) })
        }
    }

    private func decode<T: Decodable>(_ arguments: [String], timeout: TimeInterval, _ done: @escaping Done<T>) {
        run(arguments, timeout: timeout) { result in
            done(result.flatMap { data in
                do { return .success(try JSONDecoder().decode(T.self, from: data)) } catch {
                    return .failure(BackendError(message: "tv gave an answer the picker can’t read."))
                }
            })
        }
    }

    /// Runs `tv --json …` off the main thread; answers on the main thread with stdout,
    /// or the error the CLI reported.
    private func run(_ arguments: [String], timeout: TimeInterval?, detached: Bool = false, _ done: @escaping Done<Data>) {
        let path = self.path
        DispatchQueue.global(qos: .userInitiated).async {
            let result = detached ? CLIBackend.spawnDetached(path, ["--json"] + arguments)
                : CLIBackend.execute(path, ["--json"] + arguments, timeout: timeout)
            DispatchQueue.main.async { done(result) }
        }
    }

    /// Started by launchd, a hotkey or Finder, the PATH is the bare system one.
    private static var environment: [String: String] {
        var env = ProcessInfo.processInfo.environment
        let home = NSHomeDirectory()
        env["PATH"] = "\(home)/.local/bin:/opt/homebrew/bin:/usr/local/bin:" + (env["PATH"] ?? "/usr/bin:/bin:/usr/sbin:/sbin")
        return env
    }

    /// `timeout` nil: wait as long as it takes.
    private static func execute(_ path: String, _ arguments: [String], timeout: TimeInterval?) -> Result<Data, BackendError> {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: path)
        process.arguments = arguments
        process.environment = environment
        let out = Pipe(), err = Pipe()
        process.standardOutput = out
        process.standardError = err
        process.standardInput = FileHandle.nullDevice
        do { try process.run() } catch {
            return .failure(BackendError(message: "Couldn’t run \(path): \(error.localizedDescription)"))
        }
        let timer = DispatchWorkItem { if process.isRunning { process.terminate() } }
        if let timeout { DispatchQueue.global().asyncAfter(deadline: .now() + timeout, execute: timer) }
        let (data, errData) = drain(out, err)
        process.waitUntilExit()
        timer.cancel()
        return interpret(data, errData, status: process.terminationStatus,
                         signaled: process.terminationReason == .uncaughtSignal)
    }

    /// Like `execute` with no timeout, but the child gets a session (and process group)
    /// of its own, so it outlives this process if launchd stops the job meanwhile.
    private static func spawnDetached(_ path: String, _ arguments: [String]) -> Result<Data, BackendError> {
        let out = Pipe(), err = Pipe()
        var actions: posix_spawn_file_actions_t?
        var attributes: posix_spawnattr_t?
        posix_spawn_file_actions_init(&actions)
        posix_spawnattr_init(&attributes)
        defer {
            posix_spawn_file_actions_destroy(&actions)
            posix_spawnattr_destroy(&attributes)
        }
        posix_spawn_file_actions_addopen(&actions, 0, "/dev/null", O_RDONLY, 0)
        posix_spawn_file_actions_adddup2(&actions, out.fileHandleForWriting.fileDescriptor, 1)
        posix_spawn_file_actions_adddup2(&actions, err.fileHandleForWriting.fileDescriptor, 2)
        // Its own session, and only 0-2 inherited (nothing else of ours leaks into it).
        posix_spawnattr_setflags(&attributes, Int16(POSIX_SPAWN_SETSID | POSIX_SPAWN_CLOEXEC_DEFAULT))
        let argv = ([path] + arguments).map { strdup($0) } + [nil]
        let envp = environment.map { strdup("\($0.key)=\($0.value)") } + [nil]
        defer {
            argv.forEach { free($0) }
            envp.forEach { free($0) }
        }
        var pid: pid_t = 0
        let spawned = posix_spawn(&pid, path, &actions, &attributes, argv, envp)
        try? out.fileHandleForWriting.close()
        try? err.fileHandleForWriting.close()
        guard spawned == 0 else {
            return .failure(BackendError(message: "Couldn’t run \(path): \(String(cString: strerror(spawned)))"))
        }
        let (data, errData) = drain(out, err)
        var status: Int32 = 0
        while waitpid(pid, &status, 0) == -1, errno == EINTR {}
        let signal = status & 0x7f
        return interpret(data, errData, status: (status >> 8) & 0xff, signaled: signal != 0 && signal != 0x7f)
    }

    /// Reads stdout and stderr together so neither pipe can fill and stall the CLI.
    private static func drain(_ out: Pipe, _ err: Pipe) -> (Data, Data) {
        var errData = Data()
        let group = DispatchGroup()
        group.enter()
        DispatchQueue.global().async {
            errData = err.fileHandleForReading.readDataToEndOfFile()
            group.leave()
        }
        let data = out.fileHandleForReading.readDataToEndOfFile()
        group.wait()
        return (data, errData)
    }

    private static func interpret(_ data: Data, _ errData: Data, status: Int32, signaled: Bool) -> Result<Data, BackendError> {
        let reply = try? JSONDecoder().decode(Reply.self, from: data)
        if signaled { return .failure(BackendError(message: "The TV took too long to answer.")) }
        if status == 0, reply?.ok != false { return .success(data) }
        if let message = reply?.error, !message.isEmpty { return .failure(BackendError(message: message)) }
        let stderr = String(decoding: errData, as: UTF8.self)
            .split(separator: "\n").last.map { String($0).trimmingCharacters(in: .whitespaces) } ?? ""
        let message = stderr.hasPrefix("tv: ") ? String(stderr.dropFirst(4)) : stderr
        return .failure(BackendError(message: message.isEmpty ? "tv failed (exit \(status))." : message))
    }
}

// MARK: - Fixtures

/// TV_PICKER_FIXTURE=<dir> (or --fixture <dir>): discover.json and apps.json (or
/// apps-<tv id>.json) stand in for the CLI, and launches are only pretended. A
/// launch.json there ({"ok":false,"error":"…"}) makes every launch answer with it.
/// session.json is the live session answer (its session alone is the cached one);
/// without it there is no session.
final class FixtureBackend: Backend {
    let directory: URL
    var delay: TimeInterval = 0.5

    init(_ directory: URL) { self.directory = directory }

    func load<T: Decodable>(_ name: String) -> Result<T, BackendError> {
        let file = directory.appendingPathComponent(name)
        guard let data = try? Data(contentsOf: file) else { return .failure(BackendError(message: "No fixture \(file.path)")) }
        if let reply = try? JSONDecoder().decode(Reply.self, from: data), reply.ok == false {
            return .failure(BackendError(message: reply.error ?? "Fixture failure"))
        }
        do { return .success(try JSONDecoder().decode(T.self, from: data)) } catch {
            return .failure(BackendError(message: "Bad fixture \(name): \(error)"))
        }
    }

    func appsNow(tv: String) -> Result<AppList, BackendError> {
        let specific = "apps-\(tv).json"
        return FileManager.default.fileExists(atPath: directory.appendingPathComponent(specific).path)
            ? load(specific) : load("apps.json")
    }

    private func later<T>(_ factor: Double = 1, _ done: @escaping Done<T>, _ value: @escaping () -> Result<T, BackendError>) {
        DispatchQueue.main.asyncAfter(deadline: .now() + delay * factor) { done(value()) }
    }

    func discover(_ done: @escaping Done<Discovery>) { later(1.6, done) { self.load("discover.json") } }
    func apps(tv: String, _ done: @escaping Done<AppList>) { later(0.6, done) { self.appsNow(tv: tv) } }

    func cachedSession() -> SessionReply? {
        guard case .success(let reply) = load("session.json") as Result<SessionReply, BackendError> else { return nil }
        return SessionReply(network: reply.network, session: reply.status == "ended" ? nil : reply.session)
    }

    func session(_ done: @escaping Done<SessionReply>) {
        later(0.4, done) {
            let reply: Result<SessionReply, BackendError> = self.load("session.json")
            if case .failure = reply { return .success(SessionReply()) }
            return reply
        }
    }

    func launch(tv: String, app: String, _ done: @escaping Done<Void>) {
        FileHandle.standardError.write(Data("fixture: would launch \(app) on \(tv)\n".utf8))
        later(app.hasPrefix("preset:") ? 4 : 0.8, done) { self.fakeAction() }
    }

    func control(tv: String, _ command: [String], _ done: @escaping Done<Void>) {
        FileHandle.standardError.write(Data("fixture: would send \(command.joined(separator: " ")) to \(tv)\n".utf8))
        later(0.25, done) { .success(()) }
    }

    private func fakeAction() -> Result<Void, BackendError> {
        guard let data = try? Data(contentsOf: directory.appendingPathComponent("launch.json")),
              let reply = try? JSONDecoder().decode(Reply.self, from: data), reply.ok == false else { return .success(()) }
        return .failure(BackendError(message: reply.error ?? "Fixture failure"))
    }
}

// MARK: - Icons

/// App icons straight from the TV (`/query/icon/<id>`, addressed by IP: the TV
/// refuses hostname Host headers), cached on disk across runs.
enum Icons {
    static let directory: URL = {
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
        return caches.appendingPathComponent("tv-picker", isDirectory: true)
    }()
    static let staleAfter: TimeInterval = 7 * 24 * 3600

    private static let session: URLSession = {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = 4
        configuration.timeoutIntervalForResource = 6
        configuration.httpMaximumConnectionsPerHost = 4
        return URLSession(configuration: configuration)
    }()

    static func file(_ app: String) -> URL {
        let safe = String(app.map { $0.isLetter || $0.isNumber || $0 == "." || $0 == "-" ? $0 : "_" })
        return directory.appendingPathComponent("app-\(safe).img")
    }

    /// The cached icon and whether it is due a refresh.
    static func cached(_ app: String) -> (NSImage?, Bool) {
        let url = file(app)
        guard let image = NSImage(contentsOf: url) else { return (nil, true) }
        let modified = (try? url.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate ?? .distantPast
        return (image, Date().timeIntervalSince(modified) > staleAfter)
    }

    /// Fetches from the TV; answers on the main thread, only with a usable image.
    static func fetch(host: String, app: String, _ done: @escaping (NSImage) -> Void) {
        guard let encoded = app.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed),
              let url = URL(string: "http://\(host):8060/query/icon/\(encoded)") else { return }
        session.dataTask(with: url) { data, response, _ in
            guard let data, !data.isEmpty, (response as? HTTPURLResponse)?.statusCode == 200,
                  let image = NSImage(data: data), image.size.width > 1 else { return }
            try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            try? data.write(to: file(app), options: .atomic)
            DispatchQueue.main.async { done(image) }
        }.resume()
    }
}
