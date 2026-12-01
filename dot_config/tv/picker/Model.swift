// The picker's state and everything the keys and clicks do to it. The window
// (Window.swift) only routes events here; the card (Card.swift) only draws it.
import AppKit
import Foundation

/// ~/.local/state/tv/picker.busy ("<pid> <epoch>") exists while a launch is out, so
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

enum Step: Equatable { case tvs, apps }

/// What the card is showing, which sets the window's height.
enum Layout: Equatable { case tvs, apps, nowPlaying }

/// In now-playing mode the keys start on the remote; typing or Tab moves to the apps.
enum Focus: Equatable { case remote, apps }

enum Activity: Equatable {
    case idle
    /// A launch is out; `entry` is the app id.
    case working(entry: String, label: String)
    case failed(String)
    case done(title: String, detail: String, app: AppItem?)

    var busy: Bool {
        switch self {
        case .working, .done: true
        default: false
        }
    }
}

/// The network's session as the picker shows it: cached at first, then checked.
struct NowPlaying: Equatable {
    var session: Session
    /// nil until the TV has been asked; then playing, paused or unreachable.
    var status: String?
    var live: Bool?

    var unreachable: Bool { status == "unreachable" }
    /// LIVE before the check for presets (they are live streams), after it as the TV says.
    var showsLive: Bool { status == nil ? session.item.isPreset : (live == true && !unreachable) }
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
        case .mute: "⌘M"
        case .volumeDown: "⌘↓"
        case .volumeUp: "⌘↑"
        case .play: "⌘P"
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
    @Published var lists: [String: Loading<AppList>] = [:]
    @Published var appIndex = 0
    @Published var filter = ""
    @Published var focus = Focus.apps
    @Published var activity = Activity.idle
    @Published var icons: [String: NSImage] = [:]
    @Published var nowPlaying: NowPlaying?
    /// The remote button lit for a moment after a press, and what was done.
    @Published var flash: Remote?
    @Published var ack: String?
    /// The TV whose power-off waits for a second press.
    @Published var powerArmed: String?

    static let columns = 3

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
    private var pendingLaunch = false
    private var requested = Set<String>()
    /// Bumped by each discovery, so a stale answer is dropped.
    private var generation = 0
    /// The person has done something here; a session ending then doesn't move them.
    private var touched = false
    private var poll: Timer?
    private var polling = false

    /// Quits the app; given by the window controller.
    var finish: () -> Void = {}
    /// A launch has come back (either way); given by the window controller.
    var onSettled: () -> Void = {}
    var confirmFor: TimeInterval = 0.8
    var pollEvery: TimeInterval = 3

    init(backend: Backend) { self.backend = backend }

    // MARK: Derived

    var tvs: [TV] { discovery.value?.tvs ?? [] }
    var tv: TV? { tvs.indices.contains(tvIndex) ? tvs[tvIndex] : nil }
    var list: Loading<AppList>? { tv.flatMap { lists[$0.id] } }
    var defaultApp: String? { list?.value?.defaultApp }
    var launching: Bool { if case .working = activity { true } else { false } }

    /// What step 1 shows: the stand-in from the session is not a list of TVs.
    var stepOne: Loading<Discovery> { provisional ? .loading : discovery }

    var showsNowPlaying: Bool {
        guard step == .apps, let nowPlaying, let tv else { return false }
        return nowPlaying.session.tv == tv.id
    }

    var layout: Layout { step == .tvs ? .tvs : showsNowPlaying ? .nowPlaying : .apps }

    var entries: [AppItem] {
        guard let apps = list?.value?.apps else { return [] }
        return PickerModel.filtered(apps, filter)
    }

    /// The first entries (presets, then recents) shown as big tiles; none while filtering,
    /// one row under a now-playing card.
    var favoriteCount: Int {
        filter.isEmpty ? min(showsNowPlaying ? PickerModel.columns : 2 * PickerModel.columns, entries.count) : 0
    }

    var selectedApp: AppItem? {
        let entries = self.entries
        return entries.indices.contains(appIndex) ? entries[appIndex] : nil
    }

    /// Prefix, then word start, then substring, then letters in order; stable within each.
    static func filtered(_ apps: [AppItem], _ query: String) -> [AppItem] {
        let query = query.lowercased().trimmingCharacters(in: .whitespaces)
        guard !query.isEmpty else { return apps }
        func rank(_ app: AppItem) -> Int? {
            let name = app.name.lowercased()
            if name.hasPrefix(query) { return 0 }
            let words = name.split(whereSeparator: { !$0.isLetter && !$0.isNumber })
            if words.contains(where: { $0.hasPrefix(query) }) { return 1 }
            if name.contains(query) { return 2 }
            var rest = Substring(name)
            for character in query where character != " " {
                guard let found = rest.firstIndex(of: character) else { return nil }
                rest = rest[rest.index(after: found)...]
            }
            return 3
        }
        return apps.enumerated().compactMap { offset, app in rank(app).map { ($0, offset, app) } }
            .sorted { ($0.0, $0.1) < ($1.0, $1.1) }.map(\.2)
    }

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
    /// A launch failed while hidden: the next show keeps the error up.
    private var failedUnseen = false

    /// Startup (and a network change): the cached session if there is one, checked
    /// against its TV; the TVs; the apps of the one that will be shown.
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
        if step == .apps, let tv { loadApps(tv, force: true) }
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
        lists = [:]
        requested = []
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

    /// Back to how a fresh show starts: on the session if there is one, else step 1 on
    /// the default TV. Left alone while a launch is out, so a show finds it.
    private func reset() {
        guard !launching else { return }
        if case .done = activity { activity = .idle }
        if case .failed = activity, !failedUnseen { activity = .idle }
        filter = ""
        ack = nil
        flash = nil
        powerArmed = nil
        touched = false
        pendingAdvance = false
        pendingPick = nil
        pendingLaunch = false
        if let nowPlaying, let i = tvs.firstIndex(where: { $0.id == nowPlaying.session.tv }) {
            tvIndex = i
            step = .apps
            focus = .remote
        } else {
            step = .tvs
            focus = .apps
            if !provisional, case .loaded(let found) = discovery { tvIndex = PickerModel.defaultIndex(found) }
        }
        selectDefault()
    }

    /// Now-playing mode for `session`, from what is known: no TV has been asked yet.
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
        filter = ""
        focus = .remote
        step = .apps
        if let key = session.iconApp { loadIcon(key, host: nil) }
        if let tv { loadApps(tv) }
        if visible { startPolling() }
    }

    /// Shown without a session: if one is playing after all (started from the CLI, or
    /// this network again), switch to it unless the person has already begun.
    private func lookForSession() {
        let hides = self.hides
        backend.session { [weak self] result in
            guard let self, self.hides == hides, self.nowPlaying == nil, !self.touched, !self.activity.busy,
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
                    self.pendingLaunch = false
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
        let keep = provisional || step == .apps || touched ? current?.id : nil
        discovery = .loaded(found)
        provisional = false
        if let keep, let i = found.tvs.firstIndex(where: { $0.id == keep }) {
            tvIndex = i
        } else {
            tvIndex = PickerModel.defaultIndex(found)
        }
        prefetch()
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

    /// Apps for the highlighted TV, fetched before they are asked for.
    func prefetch() {
        guard let tv, tv.online else { return }
        loadApps(tv)
    }

    func loadApps(_ tv: TV, force: Bool = false) {
        if !force, requested.contains(tv.id) { return }
        requested.insert(tv.id)
        // A list already shown stays up while it is refreshed.
        let had = lists[tv.id]?.value != nil
        if !had { lists[tv.id] = .loading }
        backend.apps(tv: tv.id) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let list):
                if self.lists[tv.id] != Loading.loaded(list) { self.lists[tv.id] = .loaded(list) }
                let host = list.host ?? tv.host
                self.loadIcons(list, host: host)
                if let key = self.nowPlaying?.session.iconApp { self.loadIcon(key, host: host) }
                guard self.tv?.id == tv.id, self.step == .apps else { return }
                if !had || !self.touched { self.selectDefault() }
                if self.pendingLaunch {
                    self.pendingLaunch = false
                    self.launchSelected()
                }
            case .failure(let error):
                self.requested.remove(tv.id)
                if !had { self.lists[tv.id] = .failed(error.message) }
                if self.tv?.id == tv.id { self.pendingLaunch = false }
            }
        }
    }

    func loadIcons(_ list: AppList, host: String?) {
        for app in Set(list.apps.compactMap(\.iconApp)) { loadIcon(app, host: host) }
    }

    func loadIcon(_ app: String, host: String?) {
        guard icons[app] == nil else { return }
        let (image, stale) = Icons.cached(app)
        if let image { icons[app] = image }
        if stale, let host {
            Icons.fetch(host: host, app: app) { [weak self] image in self?.icons[app] = image }
        }
    }

    // MARK: Moving

    enum Direction { case up, down, left, right, next, previous }

    func move(_ direction: Direction) {
        guard !activity.busy else { return }
        touched = true
        if case .failed = activity { activity = .idle }
        switch step {
        case .tvs:
            guard !tvs.isEmpty else { return }
            switch direction {
            case .up, .previous: tvIndex = (tvIndex - 1 + tvs.count) % tvs.count
            case .down, .next: tvIndex = (tvIndex + 1) % tvs.count
            case .right: advance(); return
            case .left: return
            }
            powerArmed = nil
            prefetch()
        case .apps:
            if focus == .remote {
                focus = .apps
                return
            }
            let count = entries.count, favorites = favoriteCount, columns = PickerModel.columns
            guard count > 0 else {
                if direction == .left { back() } else if direction == .up, showsNowPlaying { focus = .remote }
                return
            }
            let i = appIndex, inGrid = i < favorites
            let lastRow = max(0, (favorites - 1) / columns)
            switch direction {
            case .next: appIndex = min(count - 1, i + 1)
            case .previous:
                if i == 0, showsNowPlaying { focus = .remote } else { appIndex = max(0, i - 1) }
            case .left:
                // In the tiles ← walks left; from the first tile, or in the list, it goes back.
                if inGrid, i % columns != 0 { appIndex = i - 1 } else { back() }
            case .right:
                if inGrid, i % columns != columns - 1, i + 1 < favorites { appIndex = i + 1 }
            case .down:
                if inGrid, i / columns < lastRow { appIndex = min(i + columns, favorites - 1) }
                else if inGrid { appIndex = favorites < count ? favorites : i }
                else { appIndex = min(count - 1, i + 1) }
            case .up:
                if inGrid, i >= columns { appIndex = i - columns }
                else if inGrid || i == 0 { if showsNowPlaying { focus = .remote } }
                else if i == favorites, favorites > 0 { appIndex = lastRow * columns }
                else { appIndex = max(0, i - 1) }
            }
        }
    }

    func focusApps() {
        guard step == .apps, !activity.busy else { return }
        touched = true
        focus = .apps
    }

    func focusRemote() {
        guard showsNowPlaying, !activity.busy else { return }
        focus = .remote
    }

    func pick(_ number: Int) {
        guard step == .tvs, !activity.busy else { return }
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

    /// Step 1 → step 2 with the highlighted TV. Pressed while TVs are still being looked
    /// for, it waits; pressed twice, the second one is the launch of the usual app.
    func advance() {
        guard step == .tvs, !activity.busy else { return }
        touched = true
        switch stepOne {
        case .loading:
            if pendingAdvance { pendingLaunch = true }
            pendingAdvance = true
        case .failed: return
        case .loaded:
            guard let tv else { return }
            if case .failed = activity { activity = .idle }
            powerArmed = nil
            filter = ""
            focus = .apps
            step = .apps
            if case .failed = lists[tv.id] { loadApps(tv, force: true) } else { loadApps(tv) }
            selectDefault()
            if pendingLaunch, case .loaded = lists[tv.id] {
                pendingLaunch = false
                launchSelected()
            }
        }
    }

    func back() {
        guard step == .apps, !activity.busy else { return }
        touched = true
        pendingLaunch = false
        powerArmed = nil
        filter = ""
        focus = .apps
        if case .failed = activity { activity = .idle }
        step = .tvs
    }

    func selectDefault() {
        let entries = self.entries
        appIndex = (filter.isEmpty ? entries.firstIndex { $0.id == defaultApp } : nil) ?? 0
    }

    func retry() {
        guard !activity.busy else { return }
        activity = .idle
        switch step {
        case .tvs:
            requested.removeAll()
            lists.removeAll()
            provisional = false
            discover()
        case .apps:
            if let tv { loadApps(tv, force: true) }
        }
    }

    // MARK: Filter

    func type(_ text: String) {
        guard step == .apps, !activity.busy else { return }
        touched = true
        focus = .apps
        filter += text
        if case .failed = activity { activity = .idle }
        selectDefault()
    }

    func deleteBackward() {
        guard step == .apps, !activity.busy, !filter.isEmpty else { return }
        filter.removeLast()
        selectDefault()
    }

    func clearFilter() {
        filter = ""
        selectDefault()
    }

    // MARK: Launching

    /// A click on a tile or row: highlight it and put it on.
    func choose(_ index: Int) {
        guard step == .apps, !activity.busy else { return }
        touched = true
        focus = .apps
        appIndex = index
        launchSelected()
    }

    func chooseTV(_ index: Int) { pick(index + 1) }

    func launchSelected() {
        guard step == .apps, !activity.busy else { return }
        if case .loading = list {
            pendingLaunch = filter.isEmpty
            return
        }
        guard let tv, let app = selectedApp else { return }
        launch(app, on: tv)
    }

    /// The CLI is never stopped mid-launch (a preset is a sequence of keys); when it is
    /// slow the card says so and keeps waiting.
    func launch(_ app: AppItem, on tv: TV) {
        guard !activity.busy else { return }
        let verb = app.isPreset ? "Starting" : app.isInput ? "Switching to" : "Opening"
        activity = .working(entry: app.id, label: "\(verb) \(app.name)…")
        powerArmed = nil
        let slow = DispatchWorkItem { [weak self] in
            guard let self, case .working(let entry, _) = self.activity, entry == app.id else { return }
            self.activity = .working(entry: app.id, label: "Still starting on \(tv.name)…")
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + (app.isPreset ? 20 : 10), execute: slow)
        Busy.mark()
        backend.launch(tv: tv.id, app: app.id) { [weak self] result in
            Busy.clear()
            guard let self else { return }
            slow.cancel()
            switch result {
            case .success:
                // The CLI has recorded it as the session; the next show opens on it.
                let session = Session(tv: tv.id, tvName: tv.name, app: app.id, appName: app.name,
                                      playerApp: app.isPreset ? app.iconApp : app.id, started: Date().timeIntervalSince1970)
                self.confirm(.done(title: app.name, detail: "on \(tv.name)", app: app)) {
                    self.nowPlaying = NowPlaying(session: session)
                    self.markTV(tv.id, online: true, power: "PowerOn")
                }
            case .failure(let error):
                if !self.visible { self.failedUnseen = true }
                self.activity = .failed(error.message)
            }
            self.onSettled()
        }
    }

    /// Shows `done` for a moment, then hides the window: only that same showing of it,
    /// still on the confirmation. Finished while hidden, there is nobody to confirm to.
    private func confirm(_ done: Activity, then: @escaping () -> Void) {
        stopPolling()
        guard visible else {
            then()
            activity = .idle
            reset()
            return
        }
        activity = done
        let token = showToken
        DispatchQueue.main.asyncAfter(deadline: .now() + confirmFor) { [weak self] in
            guard let self else { return }
            then()
            guard self.activity == done else { return }
            if self.visible, self.showToken == token {
                self.finish()
            } else {
                self.activity = .idle
                if !self.visible { self.reset() }
            }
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
        guard let nowPlaying, !polling, !activity.busy else { return }
        guard nowPlaying.status == nil || (visible && showsNowPlaying) else { return }
        polling = true
        let started = nowPlaying.session.started
        let hides = self.hides  // A hide in between drops the answer (the next show asks again).
        backend.session { [weak self] result in
            guard let self else { return }
            self.polling = false
            guard self.hides == hides, self.nowPlaying?.session.started == started,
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

    /// The session is over: to step 1 with the default TV, unless the person is already
    /// busy in the apps, where it only takes the card away.
    private func endSession() {
        nowPlaying = nil
        stopPolling()
        focus = .apps
        guard step == .apps, !touched, !activity.busy else { return }
        filter = ""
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
        guard let tv, tv.online, !activity.busy else { return }
        if remote == .power {
            if tv.isOn { requestPowerOff() } else { send(Command(tv: tv.id, remote: .power, arguments: ["on"], ack: "\(tv.name) turned on")) }
            return
        }
        if repeating, queue.filter({ $0.remote == remote }).count >= 2 { return }
        send(Command(tv: tv.id, remote: remote, arguments: remote.command, ack: remote.acknowledgment))
    }

    /// The power button on a TV row in step 1.
    func powerTV(at index: Int) {
        guard step == .tvs, !activity.busy, tvs.indices.contains(index) else { return }
        if tvIndex != index { powerArmed = nil }
        tvIndex = index
        press(.power)
    }

    func requestPowerOff() {
        guard let tv, tv.online, tv.isOn, !activity.busy else { return }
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
                    if self.nowPlaying?.session.tv == command.tv {
                        self.nowPlaying = nil
                        self.stopPolling()
                        self.focus = .apps
                    }
                default: break
                }
                self.acknowledge(command.ack)
                self.sendNext()
            case .failure(let error):
                // The rest were meant for a TV that just refused; don't pile on.
                self.queue.removeAll()
                self.activity = .failed(error.message)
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
