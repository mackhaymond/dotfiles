// The picker's state and everything the keys and clicks do to it. The window
// (Window.swift) only routes events here; the card (Card.swift) only draws it.
//
// Two screens: the TVs on this network (pick one and Bloomberg TV Live starts on it),
// and Now playing (what is on, with a remote).
import AppKit
import Foundation

/// ~/.local/state/tv/picker.busy ("<pid> <epoch>") exists while a start is out, so
/// build.py holds off restarting the resident copy in the middle of one.
enum Busy {
    static let file = URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent(".local/state/tv/picker.busy")

    static func mark() {
        try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        let line = "\(ProcessInfo.processInfo.processIdentifier) \(Int(Date().timeIntervalSince1970))\n"
        try? line.write(to: file, atomically: true, encoding: .utf8)
    }

    static func clear() { try? FileManager.default.removeItem(at: file) }
}

enum Loading<T: Equatable>: Equatable {
    case loading
    case loaded(T)
    case failed(String)

    var value: T? { if case .loaded(let value) = self { value } else { nil } }
}

/// Which TV, or what is playing on it. Also sets the window's height.
enum Step: Equatable { case tvs, playing }

enum Activity: Equatable {
    case idle
    /// Bloomberg is being started; the label says how far along.
    case working(String)
    case failed(String)

    var busy: Bool { if case .working = self { true } else { false } }
}

/// The network's session as the picker shows it: cached at first, then checked.
struct NowPlaying: Equatable {
    var session: Session
    /// nil until the TV has been asked; then playing, paused or unreachable. "starting"
    /// while the picker itself is putting it on.
    var status: String?
    var live: Bool?

    var unreachable: Bool { status == "unreachable" }
    var starting: Bool { status == "starting" }
    /// Bloomberg TV Live is live until the TV says otherwise.
    var showsLive: Bool { status == nil ? true : (live == true && status == "playing") }
}

/// The control bar: remote buttons that act and keep the picker open.
enum Remote: String, CaseIterable, Identifiable {
    case power, mute, volumeDown, volumeUp, play, home
    var id: String { rawValue }

    var command: [String] {
        switch self {
        case .power: ["on"]
        case .mute: ["mute"]
        case .volumeDown: ["vol", "-1"]
        case .volumeUp: ["vol", "+1"]
        case .play: ["play"]
        case .home: ["home"]
        }
    }

    var symbol: String {
        switch self {
        case .power: "power"
        case .mute: "speaker.slash.fill"
        case .volumeDown: "speaker.minus.fill"
        case .volumeUp: "speaker.plus.fill"
        case .play: "playpause.fill"
        case .home: "house.fill"
        }
    }

    var label: String {
        switch self {
        case .power: "Power"
        case .mute: "Mute"
        case .volumeDown: "Vol −"
        case .volumeUp: "Vol +"
        case .play: "Play"
        case .home: "Home"
        }
    }

    var shortcut: String {
        switch self {
        case .power: "⌘⌫"
        case .mute: "M"
        case .volumeDown: "↓"
        case .volumeUp: "↑"
        case .play: "space"
        case .home: "⇧⌘H"
        }
    }

    var acknowledgment: String {
        switch self {
        case .power: "Turned on"
        case .mute: "Mute"
        case .volumeDown: "Volume down"
        case .volumeUp: "Volume up"
        case .play: "Play/Pause"
        case .home: "Home"
        }
    }

    var repeats: Bool { self == .volumeUp || self == .volumeDown }
}

final class PickerModel: ObservableObject {
    let backend: Backend

    @Published var step = Step.tvs
    @Published var discovery = Loading<Discovery>.loading
    /// The discovery shown is a stand-in made from the cached session; the real one is out.
    @Published var provisional = false
    @Published var tvIndex = 0
    @Published var activity = Activity.idle
    /// The Bloomberg app's icon, from the TV (cached on disk).
    @Published var icon: NSImage?
    @Published var nowPlaying: NowPlaying?
    /// The remote button lit for a moment after a press, and what was done.
    @Published var flash: Remote?
    @Published var ack: String?
    /// The TV whose power-off waits for a second press.
    @Published var powerArmed: String?

    private struct Command {
        let tv: String
        let remote: Remote
        let arguments: [String]
        let ack: String
    }

    /// Remote commands go out one at a time, in order.
    private var queue: [Command] = []
    private var sending = false
    private var flashGeneration = 0
    private var ackGeneration = 0
    private var armGeneration = 0

    /// Enter (or a digit) pressed before there was anything to choose: act once it arrives.
    private var pendingAdvance = false
    private var pendingPick: Int?
    /// Bumped by each discovery, so a stale answer is dropped.
    private var generation = 0
    /// The person has done something here; a session found meanwhile doesn't move them.
    private var touched = false
    private var poll: Timer?
    private var polling = false
    private var iconFetched = false

    /// A start has come back (either way); given by the window controller.
    var onSettled: () -> Void = {}
    var pollEvery: TimeInterval = 3

    init(backend: Backend) {
        self.backend = backend
        icon = Icons.cached(Bloomberg.app).0
    }

    // MARK: Derived

    var tvs: [TV] { discovery.value?.tvs ?? [] }
    var tv: TV? { tvs.indices.contains(tvIndex) ? tvs[tvIndex] : nil }
    var starting: Bool { activity.busy }

    /// What step 1 shows: the stand-in from the session is not a list of TVs.
    var stepOne: Loading<Discovery> { provisional ? .loading : discovery }

    /// The configured default if it answers, else the last used one that answers, else
    /// the first that answers.
    static func defaultIndex(_ found: Discovery) -> Int {
        found.tvs.firstIndex { $0.id == found.defaultID && $0.online }
            ?? found.tvs.firstIndex { $0.lastUsed && $0.online }
            ?? found.tvs.firstIndex { $0.online }
            ?? found.tvs.firstIndex { $0.id == found.defaultID } ?? 0
    }

    // MARK: Lifecycle

    /// The app stays running with the window hidden; all of this is kept between shows,
    /// so a show draws what is known at once and refreshes behind it.
    private(set) var visible = false
    /// Bumped by every hide: a session check started before a hide doesn't land after
    /// it, and held remote buttons stop repeating.
    @Published private(set) var hides = 0
    /// Bumped by every show and hide: names one stretch of the window being up.
    private(set) var showToken = 0
    /// Called once, when the first boot has landed.
    var onBooted: () -> Void = {}
    private(set) var booted = false
    private var discovering = false
    /// A start failed while hidden: the next show keeps the error up.
    private var failedUnseen = false

    /// Startup (and a network change): the cached session if there is one, checked
    /// against its TV, and the TVs.
    func boot(cached: SessionReply?) {
        if let session = cached?.session {
            adopt(session, network: cached?.network)
            refresh()
        }
        discover()
        booted = true
        let then = onBooted
        onBooted = {}
        then()
    }

    /// Synchronous and cheap: the card as the next show should draw it. Returns the
    /// token naming this show.
    @discardableResult
    func prepareForShow() -> Int {
        reset()
        failedUnseen = false
        visible = true
        showToken += 1
        return showToken
    }

    /// Background work for a show that is on screen: only if that show still is.
    func refreshOnShow(token: Int) {
        guard visible, token == showToken else { return }
        if nowPlaying != nil {
            refresh()
            startPolling()
        } else {
            lookForSession()
        }
        discover()
    }

    func didHide() {
        visible = false
        showToken += 1
        hides += 1
        stopPolling()
        reset()
    }

    /// A new network: nothing known holds. Starts over from the cached session.
    func networkChanged() {
        generation += 1
        discovering = false
        stopPolling()
        nowPlaying = nil
        provisional = false
        discovery = .loading
        reset()
        let backend = self.backend
        DispatchQueue.global(qos: .utility).async { [weak self] in
            let cached = backend.cachedSession()
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.boot(cached: cached)
                if self.visible, self.nowPlaying != nil { self.startPolling() }
            }
        }
    }

    /// Back to how a fresh show starts: Now playing if something is, else the TVs with
    /// the default one highlighted. Left alone while a start is out, so a show finds it.
    private func reset() {
        guard !starting else { return }
        if case .failed = activity, !failedUnseen { activity = .idle }
        ack = nil
        flash = nil
        powerArmed = nil
        touched = false
        pendingAdvance = false
        pendingPick = nil
        if let nowPlaying, let i = tvs.firstIndex(where: { $0.id == nowPlaying.session.tv }) {
            tvIndex = i
            step = .playing
        } else {
            step = .tvs
            if !provisional, case .loaded(let found) = discovery { tvIndex = PickerModel.defaultIndex(found) }
        }
    }

    /// Now playing for `session`, from what is known: no TV has been asked yet.
    func adopt(_ session: Session, network: String?) {
        let stand = TV(id: session.tv, name: session.tvName ?? session.tv, power: "PowerOn", online: true, lastUsed: true)
        nowPlaying = NowPlaying(session: session)
        if case .loaded(var found) = discovery {
            if let i = found.tvs.firstIndex(where: { $0.id == session.tv }) {
                tvIndex = i
            } else {
                found.tvs.insert(stand, at: 0)
                discovery = .loaded(found)
                tvIndex = 0
            }
        } else {
            // A stand-in until discovery answers (or the only TV, if it already failed).
            discovery = .loaded(Discovery(network: network, defaultID: session.tv, tvs: [stand]))
            provisional = discovering
            tvIndex = 0
        }
        step = .playing
        if visible { startPolling() }
    }

    /// Shown without a session: if one is playing after all (started from the CLI, or
    /// this network again), switch to it unless the person has already begun.
    private func lookForSession() {
        let hides = self.hides
        backend.session { [weak self] result in
            guard let self, self.hides == hides, self.nowPlaying == nil, !self.touched, !self.starting,
                  case .success(let reply) = result, let session = reply.session,
                  ["playing", "paused", "unreachable"].contains(reply.status ?? "") else { return }
            self.adopt(session, network: reply.network)
            self.apply(reply)
        }
    }

    /// Asks for the TVs. Whatever is shown stays up until the answer is in.
    func discover() {
        generation += 1
        let generation = self.generation
        discovering = true
        if !provisional, discovery.value == nil { discovery = .loading }
        backend.discover { [weak self] result in
            guard let self, self.generation == generation else { return }
            self.discovering = false
            switch result {
            case .success(let found):
                self.discovered(found)
            case .failure(let error):
                if self.provisional {
                    // Keep the session's TV to stand on; step 1 then lists just it.
                    self.provisional = false
                    self.resolvePending()
                } else if self.discovery.value == nil {
                    self.pendingAdvance = false
                    self.pendingPick = nil
                    self.discovery = .failed(error.message)
                }
            }
        }
    }

    func discovered(_ found: Discovery) {
        var found = found
        let current = tv
        // The session's TV stays listed, with what its check learned (newer than SSDP).
        if let nowPlaying, let known = tvs.first(where: { $0.id == nowPlaying.session.tv }) {
            if let i = found.tvs.firstIndex(where: { $0.id == known.id }) {
                if nowPlaying.status != nil {
                    found.tvs[i].online = known.online
                    found.tvs[i].power = known.power ?? found.tvs[i].power
                }
            } else {
                found.tvs.insert(known, at: 0)
            }
        }
        let keep = provisional || step == .playing || touched ? current?.id : nil
        discovery = .loaded(found)
        provisional = false
        if let keep, let i = found.tvs.firstIndex(where: { $0.id == keep }) {
            tvIndex = i
        } else {
            tvIndex = PickerModel.defaultIndex(found)
        }
        fetchIcon()
        resolvePending()
    }

    private func resolvePending() {
        if let pick = pendingPick, tvs.indices.contains(pick - 1) { tvIndex = pick - 1 }
        pendingPick = nil
        if pendingAdvance {
            pendingAdvance = false
            advance()
        }
    }

    /// Bloomberg's icon from a TV that answers, once per run when missing or stale.
    private func fetchIcon() {
        guard !iconFetched, Icons.cached(Bloomberg.app).1 || icon == nil,
              let host = (tv?.online == true ? tv?.host : nil) ?? tvs.first(where: { $0.online && $0.host != nil })?.host
        else { return }
        iconFetched = true
        Icons.fetch(host: host, app: Bloomberg.app) { [weak self] image in self?.icon = image }
    }

    // MARK: Step 1

    enum Direction { case up, down, next, previous }

    func move(_ direction: Direction) {
        guard step == .tvs, !starting, !tvs.isEmpty else { return }
        touched = true
        if case .failed = activity { activity = .idle }
        switch direction {
        case .up, .previous: tvIndex = (tvIndex - 1 + tvs.count) % tvs.count
        case .down, .next: tvIndex = (tvIndex + 1) % tvs.count
        }
        powerArmed = nil
    }

    func pick(_ number: Int) {
        guard step == .tvs, !starting else { return }
        touched = true
        if case .loading = stepOne {
            pendingPick = number
            advance()
            return
        }
        guard tvs.indices.contains(number - 1) else { return }
        tvIndex = number - 1
        advance()
    }

    func chooseTV(_ index: Int) { pick(index + 1) }

    /// Enter on step 1: Bloomberg TV Live on the highlighted TV. Pressed while TVs are
    /// still being looked for, it waits for them.
    func advance() {
        guard step == .tvs, !starting else { return }
        touched = true
        switch stepOne {
        case .loading: pendingAdvance = true
        case .failed: return
        case .loaded:
            guard let tv else { return }
            start(on: tv)
        }
    }

    /// From Now playing to the TVs ("Change TV").
    func back() {
        guard step == .playing, !starting else { return }
        touched = true
        powerArmed = nil
        if case .failed = activity { activity = .idle }
        step = .tvs
    }

    func retry() {
        guard !starting else { return }
        activity = .idle
        if step == .tvs {
            provisional = false
            discover()
        } else {
            refresh()
        }
    }

    // MARK: Starting Bloomberg

    /// `tv b` on `tv`: the card switches to Now playing at once, says how it is going,
    /// and stays up when it is live. The CLI is never stopped midway (it wakes the TV,
    /// may install the app, then sends keys); when it is slow the card says so.
    func start(on tv: TV) {
        guard !starting else { return }
        let previous = nowPlaying
        let session = Session(tv: tv.id, tvName: tv.name, app: Bloomberg.preset, appName: Bloomberg.title,
                              playerApp: Bloomberg.app, started: Date().timeIntervalSince1970)
        stopPolling()
        powerArmed = nil
        nowPlaying = NowPlaying(session: session, status: "starting")
        step = .playing
        activity = .working("Starting Bloomberg TV…")
        let stages: [(TimeInterval, String)] = [
            (6, "Installing Bloomberg if needed…"),
            (30, "Still starting — this can take a minute…"),
        ]
        let updates = stages.map { delay, label in
            let update = DispatchWorkItem { [weak self] in
                guard let self, self.starting else { return }
                self.activity = .working(label)
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: update)
            return update
        }
        Busy.mark()
        backend.startBloomberg(tv: tv.id) { [weak self] result in
            Busy.clear()
            updates.forEach { $0.cancel() }
            guard let self else { return }
            switch result {
            case .success(let started):
                self.activity = .idle
                var now = NowPlaying(session: session, status: "playing", live: started.live ?? true)
                // Already on there: it has been playing since then, not since now.
                if started.already == true, let previous, previous.session.tv == tv.id,
                   previous.session.app == Bloomberg.preset {
                    now.session = previous.session
                }
                self.nowPlaying = now
                self.markTV(tv.id, online: true, power: "PowerOn")
                self.acknowledge(started.already == true ? "Already on \(tv.name)" : "Bloomberg TV is on")
                if self.visible { self.startPolling() }
            case .failure(let error):
                self.nowPlaying = previous
                if !self.visible { self.failedUnseen = true }
                self.activity = .failed(error.message)
                if previous?.session.tv != tv.id { self.step = .tvs }
            }
            self.onSettled()
        }
    }

    // MARK: Session

    /// Only while the window is up; hiding stops it.
    func startPolling() {
        guard poll == nil, visible else { return }
        poll = Timer.scheduledTimer(withTimeInterval: pollEvery, repeats: true) { [weak self] _ in self?.refresh() }
    }

    func stopPolling() {
        poll?.invalidate()
        poll = nil
    }

    /// Asks the TV how the session is doing: at once on opening, then every few seconds
    /// while its card is in view.
    func refresh() {
        guard let nowPlaying, !polling, !starting, !nowPlaying.starting else { return }
        guard nowPlaying.status == nil || (visible && step == .playing) else { return }
        polling = true
        let started = nowPlaying.session.started
        let hides = self.hides  // A hide in between drops the answer (the next show asks again).
        backend.session { [weak self] result in
            guard let self else { return }
            self.polling = false
            guard self.hides == hides, !self.starting, self.nowPlaying?.session.started == started,
                  case .success(let reply) = result else { return }
            self.apply(reply)
        }
    }

    func apply(_ reply: SessionReply) {
        guard var current = nowPlaying else { return }
        switch reply.status {
        case "ended":
            // The TV answered (it is off, or showing something else).
            markTV(current.session.tv, online: true, power: reply.power)
            endSession()
        case "unreachable":
            current.status = "unreachable"
            current.live = nil
            nowPlaying = current
            markTV(current.session.tv, online: false)
        case nil where reply.session == nil:
            endSession()  // Gone from the state file (cleared, or another network).
        default:
            if let session = reply.session {
                guard session.tv == current.session.tv else { return endSession() }
                current.session = session
            }
            current.status = reply.status ?? "playing"
            current.live = reply.live
            nowPlaying = current
            markTV(current.session.tv, online: true, power: reply.power ?? "PowerOn")
        }
    }

    /// The session is over (the TV is off, or on something else): back to the TVs, with
    /// the default one highlighted.
    private func endSession() {
        nowPlaying = nil
        stopPolling()
        guard !starting else { return }
        step = .tvs
        if !provisional, case .loaded(let found) = discovery { tvIndex = PickerModel.defaultIndex(found) }
    }

    func markTV(_ id: String, online: Bool? = nil, power: String? = nil) {
        guard case .loaded(var found) = discovery, let i = found.tvs.firstIndex(where: { $0.id == id }) else { return }
        if let online { found.tvs[i].online = online }
        if let power { found.tvs[i].power = power }
        guard found != discovery.value else { return }
        discovery = .loaded(found)
    }

    // MARK: Remote

    /// A control-bar press (or its shortcut). Nothing here closes the picker. Power turns
    /// an off TV on at once; an on TV goes off only on a second press within 2 s.
    /// `repeating` presses (a held key or button) are dropped while two of the same are
    /// already waiting, so a release stops soon.
    func press(_ remote: Remote, repeating: Bool = false) {
        guard let tv, tv.online else { return }
        if remote == .power {
            guard !starting else { return }
            if tv.isOn { requestPowerOff() } else { send(Command(tv: tv.id, remote: .power, arguments: ["on"], ack: "\(tv.name) turned on")) }
            return
        }
        if repeating, queue.filter({ $0.remote == remote }).count >= 2 { return }
        send(Command(tv: tv.id, remote: remote, arguments: remote.command, ack: remote.acknowledgment))
    }

    /// The power button on a TV row in step 1.
    func powerTV(at index: Int) {
        guard step == .tvs, !starting, tvs.indices.contains(index) else { return }
        if tvIndex != index { powerArmed = nil }
        tvIndex = index
        press(.power)
    }

    func requestPowerOff() {
        guard let tv, tv.online, tv.isOn, !starting else { return }
        armGeneration += 1
        if powerArmed == tv.id {
            powerArmed = nil
            send(Command(tv: tv.id, remote: .power, arguments: ["off"], ack: "\(tv.name) turned off"))
            return
        }
        powerArmed = tv.id
        let generation = armGeneration
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) { [weak self] in
            guard let self, self.armGeneration == generation else { return }
            self.powerArmed = nil
        }
    }

    private func send(_ command: Command) {
        if case .failed = activity { activity = .idle }
        light(command.remote)
        queue.append(command)
        sendNext()
    }

    private func sendNext() {
        guard !sending, !queue.isEmpty else { return }
        sending = true
        let command = queue.removeFirst()
        backend.control(tv: command.tv, command.arguments) { [weak self] result in
            guard let self else { return }
            self.sending = false
            switch result {
            case .success:
                switch command.arguments {
                case ["on"]: self.markTV(command.tv, power: "PowerOn")
                case ["off"]:
                    self.markTV(command.tv, power: "DisplayOff")
                    // Off is the end of the session; the card shows the TVs again.
                    if self.nowPlaying?.session.tv == command.tv, !self.starting { self.endSession() }
                default: break
                }
                self.acknowledge(command.ack)
                self.sendNext()
            case .failure(let error):
                // The rest were meant for a TV that just refused; don't pile on.
                self.queue.removeAll()
                if !self.starting { self.activity = .failed(error.message) }
            }
        }
    }

    private func light(_ remote: Remote) {
        flashGeneration += 1
        let generation = flashGeneration
        flash = remote
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.28) { [weak self] in
            guard let self, self.flashGeneration == generation else { return }
            self.flash = nil
        }
    }

    private func acknowledge(_ text: String) {
        ackGeneration += 1
        let generation = ackGeneration
        ack = text
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) { [weak self] in
            guard let self, self.ackGeneration == generation else { return }
            self.ack = nil
        }
    }
}
