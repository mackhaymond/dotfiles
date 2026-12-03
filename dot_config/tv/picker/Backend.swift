// What the picker knows about TVs, and where it gets it: the `tv` CLI (or a fixture
// folder while developing), plus the Bloomberg app's icon from the TV over ECP.
import AppKit
import Foundation

// MARK: - The JSON contract

/// A Roku that also takes AirPlay: `"airplay": {"id": "<deviceid>", "paired": bool}`.
/// Paired, Bloomberg goes to it over AirPlay first (the Roku app is the fallback).
struct AirPlayTarget: Decodable, Equatable {
    var id: String
    var paired: Bool
}

struct TV: Decodable, Identifiable, Equatable {
    let id: String
    var name: String
    var model: String?
    var host: String?
    var power: String?
    var online: Bool
    var lastUsed: Bool
    /// "roku", "firetv" or "airplay" (a TV that is only an AirPlay receiver; id "ap-…").
    var kind: String
    /// Fire TVs and AirPlay TVs must be paired (a PIN on the TV) before anything works;
    /// nil for Rokus.
    var paired: Bool?
    /// "pair" while that is still to do.
    var needs: String?
    /// Fire TV with ADB: the picker can tell what is playing. nil for Rokus.
    var adb: Bool?
    /// A Roku's own AirPlay receiver, when it has one.
    var airplay: AirPlayTarget?
    /// Starred on this network: listed first.
    var favorite = false
    /// Hidden on this network: still listed, but only in the folded "Hidden" group, and
    /// never the default.
    var hidden = false

    enum CodingKeys: String, CodingKey {
        case id, name, model, host, power, online, kind, paired, needs, adb, airplay, favorite, hidden, lastUsed = "last_used"
    }

    init(id: String, name: String, model: String? = nil, host: String? = nil, power: String? = nil,
         online: Bool = true, lastUsed: Bool = false, kind: String = "roku") {
        (self.id, self.name, self.model, self.host, self.power, self.online, self.lastUsed, self.kind)
            = (id, name, model, host, power, online, lastUsed, kind)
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
        kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? "roku"
        paired = try c.decodeIfPresent(Bool.self, forKey: .paired)
        needs = try c.decodeIfPresent(String.self, forKey: .needs)
        adb = try c.decodeIfPresent(Bool.self, forKey: .adb)
        airplay = try c.decodeIfPresent(AirPlayTarget.self, forKey: .airplay)
        favorite = try c.decodeIfPresent(Bool.self, forKey: .favorite) ?? false
        hidden = try c.decodeIfPresent(Bool.self, forKey: .hidden) ?? false
    }

    /// The CLI's rule: favoriting unhides, hiding unfavorites.
    mutating func apply(_ flag: TVFlag, _ on: Bool) {
        switch flag {
        case .favorite:
            favorite = on
            if on { hidden = false }
        case .hidden:
            hidden = on
            if on { favorite = false }
        }
    }

    var isFireTV: Bool { kind == "firetv" }
    /// Only an AirPlay receiver: no power, no volume, no home; the cast is all there is.
    var isAirPlay: Bool { kind == "airplay" }
    /// An Apple TV (id "atv-…"): `paired`/`needs` are its Companion pairing (the remote and
    /// the Bloomberg app); its `airplay` block is the AirPlay pairing (a cast, and what it
    /// is playing). No level to read, no mute; volume only if its TV takes it.
    var isAppleTV: Bool { kind == "appletv" }
    var isRoku: Bool { !isFireTV && !isAirPlay && !isAppleTV }
    var needsPairing: Bool { needs == "pair" }
    var kindName: String { isFireTV ? "Fire TV" : isAirPlay ? "AirPlay" : isAppleTV ? "Apple TV" : "Roku" }
    /// Bloomberg can go to it two ways: its own app (the default) or AirPlay (A).
    var twoWays: Bool { (isRoku || isAppleTV) && airplay != nil }
    /// Where "via app" plays: a Roku's channel, or the Apple TV's Bloomberg app.
    var appName: String { isAppleTV ? "Bloomberg app" : "Roku app" }
    /// A Roku or Apple TV whose AirPlay could be paired (key A) for instant starts.
    var airplayToPair: Bool { twoWays && airplay?.paired == false }
    /// A Roku or Apple TV that can start Bloomberg over AirPlay.
    var airplayPaired: Bool { twoWays && airplay?.paired == true }
    /// Can show the full-screen feed (V): only over AirPlay, so a Roku or Apple TV that
    /// takes it (paired, or pairable the way A pairs it) or a pure AirPlay TV. Never a
    /// Fire TV, never a Roku without AirPlay.
    var takesFullScreen: Bool { twoWays || isAirPlay }

    /// "PowerOn" (Roku) or "on" is on; DisplayOff, Standby, Ready, "off" and the rest
    /// are off. A Fire TV or AirPlay TV with no power is unknown (it often can't say);
    /// a Roku with none counts as off, as it always has.
    var isOn: Bool { online && (power == "PowerOn" || power == "on") }
    var powerKnown: Bool { power != nil || isRoku }
    /// Known to be off: the only case for "Turn on". Unknown (a Fire TV) counts as maybe on.
    var isOff: Bool { online && powerKnown && !isOn }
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

/// Which Bloomberg TV feed: BTV+ (the layout with market panels round a boxed video,
/// what the Roku and Apple TV apps show) or the plain full-screen channel, which only
/// AirPlay can show (`tv b --feed full`).
enum Feed: String, Equatable {
    case plus, full

    /// The CLI's field; missing (older records, older CLI) or unknown reads as plus.
    init(_ raw: String?) { self = raw == "full" ? .full : .plus }

    var label: String { self == .full ? "Full screen" : "BTV+" }
    var other: Feed { self == .full ? .plus : .full }
}

/// The network's session: what was last put on, where, and when.
struct Session: Decodable, Equatable {
    var tv: String
    var tvName: String?
    var app: String
    var appName: String?
    var playerApp: String?
    var started: Double?
    /// "airplay" (cast from this Mac) or "app" (the TV's own app); nil from older records.
    var via: String?
    /// The Roku app took over from an AirPlay cast (it failed or dropped, or a handoff
    /// before sleep).
    var fallback: Bool?
    /// "plus" or "full"; nil from older records (plus).
    var feed: String?

    enum CodingKeys: String, CodingKey {
        case tv, app, started, via, fallback, feed, tvName = "tv_name", appName = "app_name", playerApp = "player_app"
    }

    init(tv: String, tvName: String?, app: String, appName: String?, playerApp: String?, started: Double?,
         via: String? = nil, fallback: Bool? = nil, feed: String? = nil) {
        (self.tv, self.tvName, self.app, self.appName, self.playerApp, self.started, self.via, self.fallback, self.feed)
            = (tv, tvName, app, appName, playerApp, started, via, fallback, feed)
    }

    /// The feed on screen: plus unless the record says full.
    var shownFeed: Feed { Feed(feed) }

    /// What it is called on the card: "Bloomberg TV Live".
    var title: String { appName ?? Bloomberg.title }
    /// The installed app whose icon stands for it.
    var iconApp: String { playerApp ?? Bloomberg.app }
    var viaAirPlay: Bool { via == "airplay" }
    /// On the Roku app because a cast fell back to it.
    var fellBack: Bool { via == "app" && fallback == true }
    /// A pure AirPlay TV's id ("ap-<deviceid>"): known from the id alone, before discovery.
    var onAirPlayTV: Bool { tv.hasPrefix("ap-") }
    /// An Apple TV's id ("atv-<deviceid>").
    var onAppleTV: Bool { tv.hasPrefix("atv-") }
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

/// The one thing the picker starts: `tv b`, Bloomberg TV Live.
enum Bloomberg {
    static let preset = "preset:bbtv"
    static let app = "54000"
    static let title = "Bloomberg TV Live"
}

/// `tv --json --tv <id> b`: {"ok":true,"live":true[,"already":true],"via":"airplay"|"app",
/// "feed":"plus"|"full"[,"fallback":true]}. fallback: AirPlay failed, so the Roku app took
/// over (and the feed is plus).
struct Started: Decodable, Equatable {
    var live: Bool?
    var already: Bool?
    var via: String?
    var fallback: Bool?
    var feed: String?

    init(live: Bool? = nil, already: Bool? = nil, via: String? = nil, fallback: Bool? = nil, feed: String? = nil) {
        (self.live, self.already, self.via, self.fallback, self.feed) = (live, already, via, fallback, feed)
    }
}

/// `tv --json handoff`: {"ok":true,"via":"app"} (switched to the Roku app) or
/// {"ok":true,"noop":true}.
struct HandoffReply: Decodable, Equatable {
    var via: String?
    var noop: Bool?
}

/// `tv --json --tv <id> fav|hide on|off`, stored per network.
enum TVFlag: String {
    case favorite = "fav"
    case hidden = "hide"
}

/// Its answer: {"ok":true,"tv":…,"name":…,"favorite":bool,"hidden":bool}.
struct FlagReply: Decodable, Equatable {
    var tv: String?
    var favorite: Bool
    var hidden: Bool
}

/// `tv --json --tv <id> pair [--pin N]`. An Apple TV pairs twice in a row: `step`
/// "companion" then "airplay" (each its own PIN). A PIN that leaves a second one on the
/// TV answers {"paired":false,"pin_shown":true,"step":"airplay"}; the last answers
/// {"paired":true,"airplay_paired":bool}.
struct PairReply: Decodable, Equatable {
    var pinShown: Bool?
    var paired: Bool?
    var step: String?
    var airplayPaired: Bool?
    enum CodingKeys: String, CodingKey { case paired, step, pinShown = "pin_shown", airplayPaired = "airplay_paired" }

    init(pinShown: Bool? = nil, paired: Bool? = nil, step: String? = nil, airplayPaired: Bool? = nil) {
        (self.pinShown, self.paired, self.step, self.airplayPaired) = (pinShown, paired, step, airplayPaired)
    }

    /// The PIN went through and the TV now shows the next one (an Apple TV's AirPlay).
    var nextPIN: Bool { paired == false && pinShown == true && step != nil }
}

private struct Reply: Decodable {
    var ok: Bool?
    var error: String?
    var code: String?
}

struct BackendError: Error, Equatable {
    let message: String
    /// The CLI's machine-readable reason: pair_required, bad_pin, …
    var code: String?

    init(message: String, code: String? = nil) { (self.message, self.code) = (message, code) }

    var pairRequired: Bool { code == "pair_required" }
}

typealias Done<T> = (Result<T, BackendError>) -> Void

/// The TV's speaker level (0-100) and mute, from a Roku's `/query/audio-device`. Fire
/// TVs don't say.
struct Audio: Equatable {
    var volume: Int
    var muted: Bool
}

protocol Backend {
    func discover(_ done: @escaping Done<Discovery>)
    /// Bloomberg TV Live on `tv` (`tv b`: wakes the TV, installs the app if missing,
    /// then the live stream). Never cut short: it is a sequence of keys, and stopping it
    /// midway leaves the TV in a half state.
    /// `airplay` (`tv b --airplay`): a Roku's AirPlay instead of its own app; pair_required
    /// while that isn't paired. A pure AirPlay TV casts either way.
    /// `feed` (`--feed full|plus`): nil asks for nothing (plus, as always); full implies
    /// AirPlay (`b --feed full`), and a TV without AirPlay answers unsupported.
    /// `restart` (`b --restart`): a Fire TV picked from the list starts for real even if
    /// its recent session would answer "already" (one without ADB can't tell it stopped).
    func startBloomberg(tv: String, airplay: Bool, feed: Feed?, restart: Bool, _ done: @escaping Done<Started>)
    /// A quick remote command: ["vol", "+1"], ["mute"], ["play"], ["home"], ["on"], ["off"].
    func control(tv: String, _ command: [String], _ done: @escaping Done<Void>)
    /// Volume (["vol", "±N"]) or ["mute"], answering with the level it left; nil when the
    /// TV can't say. Answers on the main thread.
    func adjust(tv: TV, _ command: [String], _ done: @escaping Done<Audio?>)
    /// The level now; nil when the TV can't say or doesn't answer. Answers on the main thread.
    func audio(tv: TV, _ done: @escaping (Audio?) -> Void)
    /// Fire TV / AirPlay pairing (a Roku's id pairs its AirPlay): without a PIN the TV
    /// shows one; with it, pairs.
    func pair(tv: String, pin: String?, _ done: @escaping Done<PairReply>)
    /// Favorite or hide a TV on this network (`tv fav|hide on|off`): the TV's flags as
    /// they now are. Answers on the main thread.
    func mark(tv: String, _ flag: TVFlag, _ on: Bool, _ done: @escaping Done<FlagReply>)
    /// The Mac is about to sleep: an AirPlay cast on a Roku moves to the Roku app so it
    /// keeps playing. Answers on the main thread.
    func handoff(_ done: @escaping Done<HandoffReply>)
    /// The cached session, no TV I/O. Blocks; call it off the main thread.
    func cachedSession() -> SessionReply?
    /// `app`'s icon from the Roku at `host` (ECP), answered on the main thread only with
    /// a usable image. The only way the model reaches for an icon: a fixture never
    /// does (renders and fixture runs keep the cached icon or the placeholder).
    func fetchIcon(host: String, app: String, _ done: @escaping (NSImage) -> Void)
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
    func session(_ done: @escaping Done<SessionReply>) { decode(["session"], timeout: 20, done) }
    /// In a session of its own: a restart of the app (build.py's kickstart takes the
    /// job's process group) never cuts the key sequence short.
    func startBloomberg(tv: String, airplay: Bool, feed: Feed?, restart: Bool, _ done: @escaping Done<Started>) {
        decode(CLIBackend.startArguments(tv: tv, airplay: airplay, feed: feed, restart: restart),
               timeout: nil, detached: true, done)
    }

    /// `--tv X b [--airplay] [--feed full|plus] [--restart]`. Full needs no `--airplay`
    /// (it implies it); plus over AirPlay is `--airplay --feed plus`.
    static func startArguments(tv: String, airplay: Bool, feed: Feed?, restart: Bool = false) -> [String] {
        ["--tv", tv, "b"] + (airplay && feed != .full ? ["--airplay"] : []) + (feed.map { ["--feed", $0.rawValue] } ?? [])
            + (restart ? ["--restart"] : [])
    }
    func control(tv: String, _ command: [String], _ done: @escaping Done<Void>) {
        act(["--tv", tv] + command, timeout: 15, done)
    }
    func pair(tv: String, pin: String?, _ done: @escaping Done<PairReply>) {
        decode(["--tv", tv, "pair"] + (pin.map { ["--pin", $0] } ?? []), timeout: 30, done)
    }
    func mark(tv: String, _ flag: TVFlag, _ on: Bool, _ done: @escaping Done<FlagReply>) {
        decode(["--tv", tv, flag.rawValue, on ? "on" : "off"], timeout: 10, done)
    }
    /// Detached and never timed out, like a start: cutting it short would leave the TV
    /// between AirPlay and the app. The sleep watcher stops waiting on its own.
    func handoff(_ done: @escaping Done<HandoffReply>) {
        decode(["handoff"], timeout: nil, detached: true, done)
    }

    /// A Roku is driven straight over ECP (~40 ms a key, no process to start), so held
    /// volume keeps up; what ECP couldn't send (a new IP, a TV gone quiet) goes through
    /// the CLI, which finds the TV again. A Fire TV (or AirPlay TV) always goes through the CLI.
    func adjust(tv: TV, _ command: [String], _ done: @escaping Done<Audio?>) {
        guard tv.isRoku, let host = tv.host, let keys = ECP.keys(for: command) else {
            return control(tv: tv.id, command) { done($0.map { nil }) }
        }
        let (key, count) = keys
        ECP.press(host: host, key, count: count) { sent in
            let left = count - sent
            guard left > 0 else {
                return ECP.audio(host: host) { audio in DispatchQueue.main.async { done(.success(audio)) } }
            }
            let rest = key == "VolumeMute" ? ["mute"] : ["vol", (key == "VolumeUp" ? "+" : "-") + String(left)]
            DispatchQueue.main.async { self.control(tv: tv.id, rest) { done($0.map { nil }) } }
        }
    }

    func audio(tv: TV, _ done: @escaping (Audio?) -> Void) {
        guard tv.isRoku, let host = tv.host else { return DispatchQueue.main.async { done(nil) } }
        ECP.audio(host: host) { audio in DispatchQueue.main.async { done(audio) } }
    }

    func fetchIcon(host: String, app: String, _ done: @escaping (NSImage) -> Void) {
        Icons.fetch(host: host, app: app, done)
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

    private func decode<T: Decodable>(_ arguments: [String], timeout: TimeInterval?, detached: Bool = false,
                                      _ done: @escaping Done<T>) {
        run(arguments, timeout: timeout, detached: detached) { result in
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
        // Signals: this runs on a GCD worker thread, which blocks most signals, and a child
        // inherits the spawning thread's mask, so a tv (and the AirPlay cast daemon it starts)
        // would never see SIGTERM/SIGHUP/SIGUSR1/2. Start it with nothing blocked and the
        // dispositions we ignore here (SIGPIPE, SIGUSR1) back at their defaults.
        var none = sigset_t(), ours = sigset_t()
        sigemptyset(&none)
        sigemptyset(&ours)
        sigaddset(&ours, SIGPIPE)
        sigaddset(&ours, SIGUSR1)
        posix_spawnattr_setsigmask(&attributes, &none)
        posix_spawnattr_setsigdefault(&attributes, &ours)
        posix_spawnattr_setflags(&attributes, Int16(POSIX_SPAWN_SETSID | POSIX_SPAWN_CLOEXEC_DEFAULT
                                                     | POSIX_SPAWN_SETSIGMASK | POSIX_SPAWN_SETSIGDEF))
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
        if let message = reply?.error, !message.isEmpty { return .failure(BackendError(message: message, code: reply?.code)) }
        let stderr = String(decoding: errData, as: UTF8.self)
            .split(separator: "\n").last.map { String($0).trimmingCharacters(in: .whitespaces) } ?? ""
        let message = stderr.hasPrefix("tv: ") ? String(stderr.dropFirst(4)) : stderr
        return .failure(BackendError(message: message.isEmpty ? "tv failed (exit \(status))." : message))
    }
}

// MARK: - Fixtures

/// TV_PICKER_FIXTURE=<dir> (or --fixture <dir>): discover.json stands in for the CLI,
/// and starting Bloomberg is only pretended. A launch.json there ({"ok":false,
/// "error":"…"}) makes every start answer with it.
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
            return .failure(BackendError(message: reply.error ?? "Fixture failure", code: reply.code))
        }
        do { return .success(try JSONDecoder().decode(T.self, from: data)) } catch {
            return .failure(BackendError(message: "Bad fixture \(name): \(error)"))
        }
    }

    private func later<T>(_ factor: Double = 1, _ done: @escaping Done<T>, _ value: @escaping () -> Result<T, BackendError>) {
        DispatchQueue.main.asyncAfter(deadline: .now() + delay * factor) { done(value()) }
    }

    /// Paired here (in memory), so discovery reports them paired from then on: the TV
    /// itself (a Fire TV, an AirPlay TV, an Apple TV's Companion) and a Roku's or Apple
    /// TV's AirPlay.
    private var paired = Set<String>()
    private var pairedAirPlay = Set<String>()
    /// Favorites and hidden TVs changed here (in memory), over the fixture's own.
    private var flags: [String: (favorite: Bool, hidden: Bool)] = [:]

    func discover(_ done: @escaping Done<Discovery>) {
        later(1.6, done) { self.load("discover.json").map(self.withPairing) }
    }

    func withPairing(_ found: Discovery) -> Discovery {
        var found = found
        for i in found.tvs.indices {
            let id = found.tvs[i].id
            if paired.contains(id) {
                found.tvs[i].paired = true
                found.tvs[i].needs = nil
            }
            if pairedAirPlay.contains(id) { found.tvs[i].airplay?.paired = true }
            if let flag = flags[id] { (found.tvs[i].favorite, found.tvs[i].hidden) = flag }
        }
        // Like the CLI: favorites first, otherwise in the fixture's order.
        found.tvs = found.tvs.filter(\.favorite) + found.tvs.filter { !$0.favorite }
        return found
    }

    /// A fixture with mark.json ({"ok":false,"error":…}) refuses every change.
    func mark(tv: String, _ flag: TVFlag, _ on: Bool, _ done: @escaping Done<FlagReply>) {
        FileHandle.standardError.write(Data("fixture: would \(flag.rawValue) \(on ? "on" : "off") \(tv)\n".utf8))
        later(0.3, done) {
            if case .failure(let error) = self.load("mark.json") as Result<FlagReply, BackendError>,
               FileManager.default.fileExists(atPath: self.directory.appendingPathComponent("mark.json").path) {
                return .failure(error)
            }
            guard var match = self.find(tv) else { return .failure(BackendError(message: "No TV \(tv) in the fixture")) }
            match.apply(flag, on)
            self.flags[tv] = (match.favorite, match.hidden)
            return .success(FlagReply(tv: tv, favorite: match.favorite, hidden: match.hidden))
        }
    }

    private func find(_ tv: String) -> TV? {
        (try? (load("discover.json") as Result<Discovery, BackendError>).get()).map(withPairing)?.tvs.first { $0.id == tv }
    }

    /// An Apple TV's next PIN: its Companion pairing first, then its AirPlay.
    private func appleTVStep(_ tv: TV) -> String { tv.needsPairing ? "companion" : "airplay" }

    /// TVs whose AirPlay pairing helper is waiting for a PIN (`tv pair` started it).
    private var helperWaiting = Set<String>()
    /// When Bloomberg was last started on each Fire TV without ADB, and how long such a
    /// start counts as the session still on (another `b` answers already).
    private var startedAt: [String: Date] = [:]
    var recentStart: TimeInterval = 15 * 60

    /// The PIN is 1234 (each of an Apple TV's two); anything else is a bad PIN. Like the
    /// CLI: a Fire TV checks each PIN on its own (a retype works), while AirPlay pairing
    /// (an AirPlay TV, a Roku's AirPlay, an Apple TV) goes through a helper that a wrong
    /// PIN ends, so the next PIN without a new `pair` answers pair_expired. An Apple TV's
    /// new `pair` starts again from the step that missed.
    func pair(tv: String, pin: String?, _ done: @escaping Done<PairReply>) {
        FileHandle.standardError.write(Data("fixture: would pair \(tv)\(pin.map { " with PIN \($0)" } ?? "")\n".utf8))
        later(pin == nil ? 1.2 : 1, done) {
            let match = self.find(tv)
            let helper = match.map { !$0.isFireTV } ?? false
            guard let pin else {
                if helper { self.helperWaiting.insert(tv) }
                return .success(PairReply(pinShown: true, step: match.flatMap { $0.isAppleTV ? self.appleTVStep($0) : nil }))
            }
            if helper, !self.helperWaiting.contains(tv) {
                return .failure(BackendError(message: "No AirPlay pairing in progress with \(match?.name ?? tv) (the PIN expired).",
                                             code: "pair_expired"))
            }
            guard pin == "1234" else {
                self.helperWaiting.remove(tv)
                return .failure(BackendError(message: "That PIN didn’t match the one on the TV.", code: "bad_pin"))
            }
            self.helperWaiting.remove(tv)
            guard let match else { return .success(PairReply(paired: true)) }
            if match.isAppleTV {
                if match.needsPairing {
                    self.paired.insert(tv)
                    if match.airplay?.paired == false {
                        self.helperWaiting.insert(tv)  // The same helper goes on to the AirPlay PIN.
                        return .success(PairReply(pinShown: true, paired: false, step: "airplay"))
                    }
                } else {
                    self.pairedAirPlay.insert(tv)
                }
                let now = self.find(tv)
                return .success(PairReply(paired: true, airplayPaired: now?.airplay.map(\.paired) ?? false))
            }
            if match.isRoku { self.pairedAirPlay.insert(tv) } else { self.paired.insert(tv) }
            return .success(PairReply(paired: true))
        }
    }

    private func unpaired(_ tv: String) -> Bool { find(tv)?.needsPairing == true }

    private func pairRequired(_ tv: String) -> BackendError {
        BackendError(message: "Pair with this \(find(tv)?.kindName ?? "Fire TV") first.", code: "pair_required")
    }

    /// Always answers as if an AirPlay cast moved to the Roku app.
    func handoff(_ done: @escaping Done<HandoffReply>) {
        FileHandle.standardError.write(Data("fixture: would hand off to the Roku app\n".utf8))
        later(0.5, done) { .success(HandoffReply(via: "app")) }
    }

    /// Never: a fixture's hosts may be real TVs on this network, and a render or a
    /// fixture run must not touch the LAN. The cached icon (or the placeholder) stands.
    func fetchIcon(host: String, app: String, _ done: @escaping (NSImage) -> Void) {}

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

    /// Live on a Roku, a Fire TV with ADB or an Apple TV; on a Fire TV without (or an
    /// AirPlay TV), started but unverified. Over AirPlay on an AirPlay TV, or a Roku or
    /// Apple TV asked for it (`airplay`) whose AirPlay is paired (here or in the fixture;
    /// else pair_required); otherwise the TV's own app. A launch.json
    /// {"ok":true,"fallback":true} makes such an AirPlay start fall back to the app;
    /// {"ok":false,"error":…,"code":"app_missing"} fails every start with that message.
    /// `feed` full casts over AirPlay (asked or not); a TV without AirPlay answers
    /// unsupported. A fallback lands on the app, so on plus.
    /// Like the CLI, a Fire TV without ADB started again within `recentStart` answers
    /// already (no relaunch) unless `restart`.
    func startBloomberg(tv: String, airplay: Bool, feed: Feed?, restart: Bool, _ done: @escaping Done<Started>) {
        let full = feed == .full, asked = airplay || full
        FileHandle.standardError.write(Data(("fixture: would start Bloomberg TV Live\(full ? " full screen" : "") on \(tv)"
                                             + "\(asked ? " over AirPlay" : "")\(restart ? " (restart)" : "")\n").utf8))
        if unpaired(tv) { return later(0.5, done) { .failure(self.pairRequired(tv)) } }
        let match = find(tv)
        if let match, match.isFireTV, match.adb != true {
            if !restart, let last = startedAt[tv], Date().timeIntervalSince(last) < recentStart {
                return later(0.3, done) { .success(Started(live: nil, already: true, feed: Feed.plus.rawValue)) }
            }
            startedAt[tv] = Date()  // A real start (the first, or forced).
        }
        let verifiable = match.map { $0.isRoku || $0.isAppleTV || $0.adb == true } ?? true
        let twoWays = match.map { $0.isRoku || $0.isAppleTV } ?? false
        if full, let match, !match.takesFullScreen {
            return later(0.3, done) {
                .failure(BackendError(message: "Full screen needs AirPlay, and \(match.name) doesn’t take it.", code: "unsupported"))
            }
        }
        if asked, let match, twoWays {
            guard match.airplay != nil else {
                return later(0.3, done) { .failure(BackendError(message: "\(match.name) doesn’t take AirPlay.")) }
            }
            if !match.airplayPaired {
                return later(0.5, done) {
                    .failure(BackendError(message: "Pair AirPlay on \(match.name) first.", code: "pair_required"))
                }
            }
        }
        let cast = match.map { $0.isAirPlay || (twoWays && asked) } ?? false
        later(4, done) {
            self.fakeAction().map { fallback in
                if cast, fallback, twoWays { return Started(live: true, via: "app", fallback: true, feed: Feed.plus.rawValue) }
                return Started(live: verifiable ? true : nil, via: match?.isFireTV == true ? nil : cast ? "airplay" : "app",
                               feed: (full ? Feed.full : .plus).rawValue)
            }
        }
    }

    func control(tv: String, _ command: [String], _ done: @escaping Done<Void>) {
        FileHandle.standardError.write(Data("fixture: would send \(command.joined(separator: " ")) to \(tv)\n".utf8))
        if unpaired(tv) { return later(0.3, done) { .failure(self.pairRequired(tv)) } }
        if let match = find(tv), match.isAirPlay, ["vol", "mute", "home"].contains(command.first ?? "") {
            return later(0.3, done) {
                .failure(BackendError(message: "\(command.first == "home" ? "Home" : "Volume") isn’t available over AirPlay on \(match.name)",
                                      code: "unsupported"))
            }
        }
        // An Apple TV has no mute; its volume works only if its TV takes it (a fixture
        // with volume-unsupported.json says it doesn't).
        if let match = find(tv), match.isAppleTV, command.first == "mute"
            || (command.first == "vol" && FileManager.default.fileExists(atPath: directory.appendingPathComponent("volume-unsupported.json").path)) {
            return later(0.3, done) {
                .failure(BackendError(message: command.first == "mute" ? "Mute isn’t available on \(match.name)"
                                      : "Volume isn’t available on \(match.name) (its TV doesn’t take it over HDMI-CEC)",
                                      code: "unsupported"))
            }
        }
        later(0.25, done) { .success(()) }
    }

    /// A Roku's level starts at 19; a Fire TV can't say.
    private var level = Audio(volume: 19, muted: false)

    func adjust(tv: TV, _ command: [String], _ done: @escaping Done<Audio?>) {
        FileHandle.standardError.write(Data("fixture: would send \(command.joined(separator: " ")) to \(tv.id)\n".utf8))
        if unpaired(tv.id) { return later(0.3, done) { .failure(self.pairRequired(tv.id)) } }
        // Like the CLI backend: only a Roku is driven (and read) directly.
        if !tv.isRoku { return control(tv: tv.id, command) { done($0.map { nil }) } }
        later(0.06, done) {
            guard tv.isRoku, let keys = ECP.keys(for: command) else { return .success(nil) }
            let (key, count) = keys
            switch key {
            case "VolumeMute": self.level.muted.toggle()
            default:
                self.level.volume = max(0, min(100, self.level.volume + (key == "VolumeUp" ? count : -count)))
                self.level.muted = false
            }
            return .success(self.level)
        }
    }

    /// --render sets the level itself: the fixture's reads stay unanswered.
    var answersAudio = true

    func audio(tv: TV, _ done: @escaping (Audio?) -> Void) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) {
            guard self.answersAudio else { return }
            done(tv.isRoku ? self.level : nil)
        }
    }

    /// launch.json: {"ok":false,"error":…} fails every start; {"ok":true,"fallback":true}
    /// answers true (an AirPlay start falls back to the app).
    private func fakeAction() -> Result<Bool, BackendError> {
        guard let data = try? Data(contentsOf: directory.appendingPathComponent("launch.json")),
              let reply = try? JSONDecoder().decode(Reply.self, from: data) else { return .success(false) }
        guard reply.ok == false else {
            return .success((try? JSONDecoder().decode(Started.self, from: data))?.fallback == true)
        }
        return .failure(BackendError(message: reply.error ?? "Fixture failure", code: reply.code))
    }
}

// MARK: - Roku ECP, direct

/// The few Roku calls the picker makes itself, for speed. Addressed by IP (the TV refuses
/// hostname Host headers). Answers on a background queue.
enum ECP {
    private static let session: URLSession = {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = 1.5
        configuration.timeoutIntervalForResource = 3
        return URLSession(configuration: configuration)
    }()

    /// ["vol", "+3"] → ("VolumeUp", 3); ["mute"] → ("VolumeMute", 1); else nil.
    static func keys(for command: [String]) -> (String, Int)? {
        if command == ["mute"] { return ("VolumeMute", 1) }
        guard command.count == 2, command[0] == "vol", let n = Int(command[1]), n != 0 else { return nil }
        return (n > 0 ? "VolumeUp" : "VolumeDown", abs(n))
    }

    /// Presses `key` `count` times in order, stopping at the first refusal; answers how
    /// many went through.
    static func press(host: String, _ key: String, count: Int, sent: Int = 0, _ done: @escaping (Int) -> Void) {
        guard sent < count, let url = URL(string: "http://\(host):8060/keypress/\(key)") else { return done(sent) }
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        session.dataTask(with: request) { _, response, error in
            guard error == nil, (response as? HTTPURLResponse)?.statusCode == 200 else { return done(sent) }
            press(host: host, key, count: count, sent: sent + 1, done)
        }.resume()
    }

    static func audio(host: String, _ done: @escaping (Audio?) -> Void) {
        guard let url = URL(string: "http://\(host):8060/query/audio-device") else { return done(nil) }
        session.dataTask(with: url) { data, response, _ in
            guard let data, (response as? HTTPURLResponse)?.statusCode == 200 else { return done(nil) }
            done(parseAudio(String(decoding: data, as: UTF8.self)))
        }.resume()
    }

    /// The <global> block's volume and mute (the speakers'; the others are pass-through).
    static func parseAudio(_ xml: String) -> Audio? {
        guard let start = xml.range(of: "<global>"), let end = xml.range(of: "</global>", range: start.upperBound..<xml.endIndex)
        else { return nil }
        let global = xml[start.upperBound..<end.lowerBound]
        func tag(_ name: String) -> String? {
            guard let open = global.range(of: "<\(name)>"),
                  let close = global.range(of: "</\(name)>", range: open.upperBound..<global.endIndex) else { return nil }
            return global[open.upperBound..<close.lowerBound].trimmingCharacters(in: .whitespaces)
        }
        guard let volume = tag("volume").flatMap(Int.init) else { return nil }
        return Audio(volume: max(0, min(100, volume)), muted: tag("muted") == "true")
    }
}

// MARK: - Icons

/// App icons (here, just Bloomberg's) straight from the TV (`/query/icon/<id>`, addressed by IP: the TV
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
