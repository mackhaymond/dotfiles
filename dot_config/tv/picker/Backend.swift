// What the picker knows about TVs, and where it gets it: the `tv` CLI (or a fixture
// folder while developing), plus the TVs' own app icons over ECP.
import AppKit
import CryptoKit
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
    /// The app has a page of its own in the picker (`tv browse <id>`).
    var browse: Bool

    init(id: String, name: String, kind: String, browse: Bool = false) {
        (self.id, self.name, self.kind, self.browse) = (id, name, kind, browse)
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? id
        kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? "app"
        browse = try c.decodeIfPresent(Bool.self, forKey: .browse) ?? false
    }
    private enum CodingKeys: String, CodingKey { case id, name, kind, browse }

    /// The id it is pinned under: a preset's own, else app:<id>.
    var pinID: String { isPreset ? id : "app:\(id)" }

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
    /// What was played inside the app (`tv play`): "Bloomberg Business News Live".
    var itemTitle: String?

    enum CodingKeys: String, CodingKey {
        case tv, app, started, title, tvName = "tv_name", appName = "app_name", playerApp = "player_app",
             itemTitle = "item_title"
    }

    init(tv: String, tvName: String?, app: String, appName: String?, playerApp: String?, started: Double?,
         itemTitle: String? = nil) {
        (self.tv, self.tvName, self.app, self.appName, self.playerApp, self.started, self.itemTitle)
            = (tv, tvName, app, appName, playerApp, started, itemTitle)
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        tv = try c.decode(String.self, forKey: .tv)
        tvName = try c.decodeIfPresent(String.self, forKey: .tvName)
        app = try c.decode(String.self, forKey: .app)
        appName = try c.decodeIfPresent(String.self, forKey: .appName)
        playerApp = try c.decodeIfPresent(String.self, forKey: .playerApp)
        started = try c.decodeIfPresent(Double.self, forKey: .started)
        itemTitle = try c.decodeIfPresent(String.self, forKey: .itemTitle)
            ?? c.decodeIfPresent(String.self, forKey: .title)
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

// MARK: - Items: app pages, search, pins

struct Provider: Decodable, Equatable, Hashable {
    var app: String
    var name: String?
}

/// Anything playable: a video, a game, a show, an app, a Roku search.
struct Item: Decodable, Identifiable, Equatable {
    var id: String
    var title: String
    var subtitle: String?
    var badge: String?
    var thumb: String?
    var kind: String
    var providers: [Provider]
    var play: Bool
    var pinned: Bool
    /// The app that plays it, when the backend says (pins do).
    var app: String?

    init(id: String, title: String, subtitle: String? = nil, badge: String? = nil, thumb: String? = nil,
         kind: String = "video", providers: [Provider] = [], app: String? = nil, pinned: Bool = false) {
        (self.id, self.title, self.subtitle, self.badge, self.thumb, self.kind, self.providers, self.app, self.pinned)
            = (id, title, subtitle, badge, thumb, kind, providers, app, pinned)
        play = true
    }

    enum CodingKeys: String, CodingKey { case id, title, subtitle, badge, thumb, kind, providers, play, pinned, app }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? id
        subtitle = try c.decodeIfPresent(String.self, forKey: .subtitle)
        badge = try c.decodeIfPresent(String.self, forKey: .badge)
        thumb = try c.decodeIfPresent(String.self, forKey: .thumb)
        kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? "video"
        providers = try c.decodeIfPresent([Provider].self, forKey: .providers) ?? []
        play = try c.decodeIfPresent(Bool.self, forKey: .play) ?? true
        pinned = try c.decodeIfPresent(Bool.self, forKey: .pinned) ?? false
        app = try c.decodeIfPresent(String.self, forKey: .app)
    }

    /// An app (or preset) as a pinnable item.
    static func of(_ app: AppItem) -> Item {
        Item(id: app.pinID, title: app.name, kind: "app", app: app.iconApp)
    }

    var isLive: Bool { badge?.uppercased() == "LIVE" || id.hasPrefix("preset:") || id.hasPrefix("ytlive:") }
    /// Started with `tv app` (an app or a preset) rather than `tv play`.
    var launchesApp: Bool { id.hasPrefix("app:") || id.hasPrefix("preset:") }
    var launchID: String { id.hasPrefix("app:") ? String(id.dropFirst(4)) : id }
    var isTitle: Bool { kind == "title" || id.hasPrefix("title:") }
    var isTVSearch: Bool { id.hasPrefix("roku-search:") }

    /// The app that plays it, as far as anything says; nil when it isn't known.
    var playerApp: String? {
        if let app { return app }
        if providers.count == 1 { return providers[0].app }
        if id.hasPrefix("app:") { return String(id.dropFirst(4)) }
        if id.hasPrefix("preset:") { return AppItem(id: id, name: title, kind: "preset").iconApp }
        if id.hasPrefix("yt:") || id.hasPrefix("ytlive:") { return "837" }
        if id.hasPrefix("espn:") { return "34376" }
        return nil
    }

    var symbol: String {
        switch kind {
        case "game": "sportscourt.fill"
        case "title": "film.fill"
        case "search": "magnifyingglass"
        case "app": "app.fill"
        default: "play.rectangle.fill"
        }
    }
}

struct BrowseSection: Decodable, Identifiable, Equatable {
    var id: String
    var title: String
    /// rows, tiles or posters.
    var layout: String
    var sourceApp: String?
    var items: [Item]

    enum CodingKeys: String, CodingKey { case id, title, layout, items, sourceApp = "source_app" }

    init(id: String, title: String, layout: String = "rows", sourceApp: String? = nil, items: [Item]) {
        (self.id, self.title, self.layout, self.sourceApp, self.items) = (id, title, layout, sourceApp, items)
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? id
        layout = try c.decodeIfPresent(String.self, forKey: .layout) ?? "rows"
        sourceApp = try c.decodeIfPresent(String.self, forKey: .sourceApp)
        items = try c.decodeIfPresent([Item].self, forKey: .items) ?? []
    }
}

struct AppRef: Decodable, Equatable {
    var id: String
    var name: String?
}

/// `tv browse <app> [--query q]`.
struct BrowsePage: Decodable, Equatable {
    var app: AppRef?
    var sections: [BrowseSection]
    var searchPlaceholder: String?

    enum CodingKeys: String, CodingKey { case app, sections, searchPlaceholder = "search_placeholder" }
}

/// `tv search <q> [--source s]`.
struct SearchResult: Decodable, Equatable {
    var query: String?
    var sections: [BrowseSection]
}

private struct PinsReply: Decodable {
    var pins: [Item]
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
    /// An app's page; with a query, the app's own search.
    func browse(tv: String, app: String, query: String?, _ done: @escaping Done<BrowsePage>)
    /// Search everywhere, or in one source (youtube, titles, games, tv).
    func search(tv: String, query: String, source: String?, _ done: @escaping Done<SearchResult>)
    /// Plays an item; `app` picks among a title's providers. Never cut short, like launch.
    func play(tv: String, item: String, app: String?, _ done: @escaping Done<Void>)
    func pins(_ done: @escaping Done<[Item]>)
    func pin(_ item: Item, _ done: @escaping Done<[Item]>)
    func unpin(_ id: String, _ done: @escaping Done<[Item]>)
    func orderPins(_ ids: [String], _ done: @escaping Done<[Item]>)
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

    func browse(tv: String, app: String, query: String?, _ done: @escaping Done<BrowsePage>) {
        decode(["--tv", tv, "browse", app] + (query.map { ["--query", $0] } ?? []), timeout: 30, done)
    }
    func search(tv: String, query: String, source: String?, _ done: @escaping Done<SearchResult>) {
        decode(["--tv", tv, "search", query] + (source.map { ["--source", $0] } ?? []), timeout: 30, done)
    }
    func play(tv: String, item: String, app: String?, _ done: @escaping Done<Void>) {
        act(["--tv", tv, "play", item] + (app.map { ["--app", $0] } ?? []), timeout: nil, detached: true, done)
    }
    func pins(_ done: @escaping Done<[Item]>) { pinsCall(["pins"], done) }
    func pin(_ item: Item, _ done: @escaping Done<[Item]>) {
        var arguments = ["pin", item.id, "--title", item.title]
        if let thumb = item.thumb { arguments += ["--thumb", thumb] }
        if let app = item.playerApp { arguments += ["--app", app] }
        pinsCall(arguments, done)
    }
    func unpin(_ id: String, _ done: @escaping Done<[Item]>) { pinsCall(["unpin", id], done) }
    func orderPins(_ ids: [String], _ done: @escaping Done<[Item]>) {
        pinsCall(["pins", "--order", ids.joined(separator: ",")], done)
    }

    private func pinsCall(_ arguments: [String], _ done: @escaping Done<[Item]>) {
        decode(arguments, timeout: 15) { (result: Result<PinsReply, BackendError>) in done(result.map(\.pins)) }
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

    init(_ directory: URL) {
        self.directory = directory
        Thumbs.fixtureRoot = directory
    }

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

    static let pages = ["837": "youtube", "34376": "espn", "12": "netflix"]

    func browse(tv: String, app: String, query: String?, _ done: @escaping Done<BrowsePage>) {
        later(query == nil ? 1 : 0.8, done) {
            let name = "browse-\(FixtureBackend.pages[app] ?? app).json"
            let loaded: Result<BrowsePage, BackendError> = self.load(name)
            guard let query, case .success(var page) = loaded else { return loaded }
            // The app's search, faked: the page's items that mention the query.
            let found = page.sections.flatMap(\.items).filter {
                ($0.title + " " + ($0.subtitle ?? "")).localizedCaseInsensitiveContains(query)
            }
            page.sections = found.isEmpty ? [] : [BrowseSection(id: "results", title: "Results", items: found)]
            return .success(page)
        }
    }

    func search(tv: String, query: String, source: String?, _ done: @escaping Done<SearchResult>) {
        let pace = ["youtube": 0.6, "titles": 1.4, "games": 1.0, "tv": 1.8][source ?? ""] ?? 1
        later(pace, done) {
            let slug = query.lowercased().map { $0.isLetter || $0.isNumber ? String($0) : "-" }.joined()
            let loaded: Result<SearchResult, BackendError> = self.load("search-\(slug).json")
            guard case .success(var result) = loaded else { return .success(SearchResult(query: query, sections: [])) }
            if let source { result.sections = result.sections.filter { $0.id == source } }
            return .success(result)
        }
    }

    func play(tv: String, item: String, app: String?, _ done: @escaping Done<Void>) {
        FileHandle.standardError.write(Data("fixture: would play \(item)\(app.map { " in \($0)" } ?? "") on \(tv)\n".utf8))
        later(2, done) { self.fakeAction() }
    }

    private lazy var pinned: [Item] = {
        guard case .success(let reply) = load("pins.json") as Result<PinsReply, BackendError> else { return [] }
        return reply.pins
    }()

    func pins(_ done: @escaping Done<[Item]>) { later(0.3, done) { .success(self.pinned) } }
    func pinsNow() -> [Item] { pinned }

    func pin(_ item: Item, _ done: @escaping Done<[Item]>) {
        var item = item
        item.pinned = true
        pinned.removeAll { $0.id == item.id }
        pinned.append(item)
        later(0.2, done) { .success(self.pinned) }
    }

    func unpin(_ id: String, _ done: @escaping Done<[Item]>) {
        pinned.removeAll { $0.id == id }
        later(0.2, done) { .success(self.pinned) }
    }

    func orderPins(_ ids: [String], _ done: @escaping Done<[Item]>) {
        pinned = ids.compactMap { id in pinned.first { $0.id == id } } + pinned.filter { !ids.contains($0.id) }
        later(0.2, done) { .success(self.pinned) }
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

// MARK: - Thumbnails

/// Remote artwork for items (https), cached on disk by URL hash in
/// ~/Library/Caches/tv-picker/thumbs and in memory. Loads are always asynchronous, so
/// they never hold up a frame. `fixture://path` names a file in the fixture folder.
enum Thumbs {
    static var fixtureRoot: URL?
    static let directory = Icons.directory.appendingPathComponent("thumbs", isDirectory: true)
    private static let memory = NSCache<NSString, NSImage>()
    private static let queue = DispatchQueue(label: "tv-picker.thumbs", qos: .utility, attributes: .concurrent)
    private static let session: URLSession = {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = 8
        configuration.timeoutIntervalForResource = 15
        configuration.httpMaximumConnectionsPerHost = 6
        return URLSession(configuration: configuration)
    }()

    static func file(_ url: String) -> URL {
        let digest = SHA256.hash(data: Data(url.utf8)).map { String(format: "%02x", $0) }.joined()
        return directory.appendingPathComponent(String(digest.prefix(40)))
    }

    static func inMemory(_ url: String) -> NSImage? { memory.object(forKey: url as NSString) }

    /// Synchronous, from disk or the fixture folder only (renders).
    static func loadNow(_ url: String) -> NSImage? {
        if let image = inMemory(url) { return image }
        let image: NSImage?
        if url.hasPrefix("fixture://"), let root = fixtureRoot {
            image = NSImage(contentsOf: root.appendingPathComponent(String(url.dropFirst(10))))
        } else {
            image = NSImage(contentsOf: file(url))
        }
        if let image { memory.setObject(image, forKey: url as NSString) }
        return image
    }

    /// Answers on the main thread, only with a usable image.
    static func load(_ url: String, _ done: @escaping (NSImage) -> Void) {
        if let image = inMemory(url) { return done(image) }
        queue.async {
            if let image = loadNow(url) {
                DispatchQueue.main.async { done(image) }
                return
            }
            guard url.hasPrefix("https://") || url.hasPrefix("http://"), let remote = URL(string: url) else { return }
            session.dataTask(with: remote) { data, response, _ in
                guard let data, !data.isEmpty, ((response as? HTTPURLResponse)?.statusCode ?? 0) / 100 == 2,
                      let image = NSImage(data: data), image.size.width > 1 else { return }
                try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
                try? data.write(to: file(url), options: .atomic)
                memory.setObject(image, forKey: url as NSString)
                DispatchQueue.main.async { done(image) }
            }.resume()
        }
    }
}
