// The picker's state and everything the keys and clicks do to it. The window
// (Window.swift) only routes events here; the card (Card.swift) only draws it.
import AppKit
import Foundation

enum Loading<T: Equatable>: Equatable {
    case loading
    case loaded(T)
    case failed(String)

    var value: T? { if case .loaded(let value) = self { value } else { nil } }
}

enum Step: Equatable { case tvs, apps }

enum Activity: Equatable {
    case idle
    /// A launch or power-off is out; `entry` is the app id, or "power".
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
        case .power: "Off"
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
        case .power: "Turning on"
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
    @Published var tvIndex = 0
    @Published var lists: [String: Loading<AppList>] = [:]
    @Published var appIndex = 0
    @Published var filter = ""
    @Published var activity = Activity.idle
    @Published var icons: [String: NSImage] = [:]
    /// The remote button lit for a moment after a press, and what was done.
    @Published var flash: Remote?
    @Published var ack: String?

    static let columns = 3
    static let favoriteLimit = 6

    /// Remote commands go out one at a time, in order.
    private var queue: [(tv: String, remote: Remote)] = []
    private var sending = false
    private var flashGeneration = 0
    private var ackGeneration = 0

    /// Enter pressed before there was anything to choose: act once it arrives.
    private var pendingAdvance = false
    private var pendingLaunch = false
    private var requested = Set<String>()
    /// Bumped by each discovery, so a stale answer is dropped.
    private var generation = 0

    /// Quits the app; given by the window controller.
    var finish: () -> Void = {}
    var confirmFor: TimeInterval = 0.8

    init(backend: Backend) { self.backend = backend }

    // MARK: Derived

    var tvs: [TV] { discovery.value?.tvs ?? [] }
    var tv: TV? { tvs.indices.contains(tvIndex) ? tvs[tvIndex] : nil }
    var list: Loading<AppList>? { tv.flatMap { lists[$0.id] } }
    var defaultApp: String? { list?.value?.defaultApp }

    var entries: [AppItem] {
        guard let apps = list?.value?.apps else { return [] }
        return PickerModel.filtered(apps, filter)
    }

    /// The first entries (presets, then recents) shown as big tiles; none while filtering.
    var favoriteCount: Int { filter.isEmpty ? min(PickerModel.favoriteLimit, entries.count) : 0 }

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

    // MARK: Loading

    func start() { discover() }

    func discover() {
        generation += 1
        let generation = self.generation
        discovery = .loading
        backend.discover { [weak self] result in
            guard let self, self.generation == generation else { return }
            switch result {
            case .success(let found):
                self.discovery = .loaded(found)
                self.tvIndex = found.tvs.firstIndex { $0.id == found.defaultID }
                    ?? found.tvs.firstIndex { $0.lastUsed } ?? found.tvs.firstIndex { $0.online } ?? 0
                self.prefetch()
                if self.pendingAdvance {
                    self.pendingAdvance = false
                    self.advance()
                }
            case .failure(let error):
                self.pendingAdvance = false
                self.discovery = .failed(error.message)
            }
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
        lists[tv.id] = .loading
        backend.apps(tv: tv.id) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let list):
                self.lists[tv.id] = .loaded(list)
                self.loadIcons(list, host: list.host ?? tv.host)
                guard self.tv?.id == tv.id, self.step == .apps else { return }
                self.selectDefault()
                if self.pendingLaunch {
                    self.pendingLaunch = false
                    self.launchSelected()
                }
            case .failure(let error):
                self.requested.remove(tv.id)
                self.lists[tv.id] = .failed(error.message)
                if self.tv?.id == tv.id { self.pendingLaunch = false }
            }
        }
    }

    func loadIcons(_ list: AppList, host: String?) {
        for app in Set(list.apps.compactMap(\.iconApp)) where icons[app] == nil {
            let (image, stale) = Icons.cached(app)
            if let image { icons[app] = image }
            if stale, let host {
                Icons.fetch(host: host, app: app) { [weak self] image in self?.icons[app] = image }
            }
        }
    }

    // MARK: Moving

    enum Direction { case up, down, left, right, next, previous }

    func move(_ direction: Direction) {
        guard !activity.busy else { return }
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
            prefetch()
        case .apps:
            let count = entries.count, favorites = favoriteCount, columns = PickerModel.columns
            guard count > 0 else {
                if direction == .left { back() }
                return
            }
            let i = appIndex, inGrid = i < favorites
            let lastRow = max(0, (favorites - 1) / columns)
            switch direction {
            case .next: appIndex = min(count - 1, i + 1)
            case .previous: appIndex = max(0, i - 1)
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
                if inGrid { appIndex = i >= columns ? i - columns : i }
                else if i == favorites, favorites > 0 { appIndex = lastRow * columns }
                else { appIndex = max(0, i - 1) }
            }
        }
    }

    func pick(_ number: Int) {
        guard step == .tvs, !activity.busy, tvs.indices.contains(number - 1) else { return }
        tvIndex = number - 1
        advance()
    }

    /// Step 1 → step 2 with the highlighted TV.
    func advance() {
        guard step == .tvs, !activity.busy else { return }
        switch discovery {
        case .loading: pendingAdvance = true
        case .failed: return
        case .loaded:
            guard let tv else { return }
            activity = .idle
            filter = ""
            step = .apps
            if case .failed = lists[tv.id] { loadApps(tv, force: true) } else { loadApps(tv) }
            selectDefault()
        }
    }

    func back() {
        guard step == .apps, !activity.busy else { return }
        pendingLaunch = false
        filter = ""
        activity = .idle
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
            discover()
        case .apps:
            if let tv { loadApps(tv, force: true) }
        }
    }

    // MARK: Filter

    func type(_ text: String) {
        guard step == .apps, !activity.busy else { return }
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

    // MARK: Acting

    func launchSelected() {
        guard step == .apps, !activity.busy else { return }
        if case .loading = list {
            pendingLaunch = filter.isEmpty
            return
        }
        guard let tv, let app = selectedApp else { return }
        launch(app, on: tv)
    }

    func launch(_ app: AppItem, on tv: TV) {
        guard !activity.busy else { return }
        let verb = app.isPreset ? "Starting" : app.isInput ? "Switching to" : "Opening"
        activity = .working(entry: app.id, label: "\(verb) \(app.name)…")
        backend.launch(tv: tv.id, app: app.id) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success: self.confirm(.done(title: app.name, detail: "on \(tv.name)", app: app))
            case .failure(let error): self.activity = .failed(error.message)
            }
        }
    }

    func powerOff() {
        guard !activity.busy, let tv, tv.isOn else { return }
        activity = .working(entry: "power", label: "Turning off \(tv.name)…")
        backend.powerOff(tv: tv.id) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success: self.confirm(.done(title: "\(tv.name) turned off", detail: "", app: nil))
            case .failure(let error): self.activity = .failed(error.message)
            }
        }
    }

    // MARK: Remote

    /// A control-bar press (or its shortcut). Power turns an on TV off and closes, like
    /// a launch; everything else stays open. `repeating` presses (a held key or button)
    /// are dropped while two of the same are already waiting, so a release stops soon.
    func press(_ remote: Remote, repeating: Bool = false) {
        guard let tv, tv.online, !activity.busy else { return }
        if remote == .power, tv.isOn {
            powerOff()
            return
        }
        if case .failed = activity { activity = .idle }
        if repeating, queue.filter({ $0.remote == remote }).count >= 2 { return }
        light(remote)
        queue.append((tv.id, remote))
        sendNext()
    }

    private func sendNext() {
        guard !sending, !queue.isEmpty else { return }
        sending = true
        let (tv, remote) = queue.removeFirst()
        backend.control(tv: tv, remote.command) { [weak self] result in
            guard let self else { return }
            self.sending = false
            switch result {
            case .success:
                if remote == .power { self.markOn(tv) }
                self.acknowledge(remote.acknowledgment)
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
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.1) { [weak self] in
            guard let self, self.ackGeneration == generation else { return }
            self.ack = nil
        }
    }

    private func markOn(_ id: String) {
        guard case .loaded(var found) = discovery, let i = found.tvs.firstIndex(where: { $0.id == id }) else { return }
        found.tvs[i].power = "PowerOn"
        discovery = .loaded(found)
    }

    private func confirm(_ done: Activity) {
        activity = done
        DispatchQueue.main.asyncAfter(deadline: .now() + confirmFor) { [weak self] in self?.finish() }
    }
}
