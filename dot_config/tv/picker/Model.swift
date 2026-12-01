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

/// 1: which TV. 2: what to put on (pins, apps, search). The page: one app's own.
enum Step: Equatable { case tvs, apps, page }

/// What the card is showing, which sets the window's height.
enum Layout: Equatable { case tvs, apps, nowPlaying, page }

/// One line (or tile) of step 2: an app, or an item (a pin, a search result, the
/// TV's own search).
enum Row: Identifiable, Equatable {
    case app(AppItem)
    case item(Item, sourceApp: String?)

    var id: String {
        switch self {
        case .app(let app): app.id
        case .item(let item, _): item.id
        }
    }

    /// What pinning it would pin under.
    var pinID: String {
        switch self {
        case .app(let app): app.pinID
        case .item(let item, _): item.id
        }
    }
}

/// An app's page: its sections, or (with a query) its own search results.
struct Page: Equatable {
    var app: AppItem
    var content = Loading<BrowsePage>.loading
    var query = ""
    var results: Loading<BrowsePage>?
    /// The highlighted item; -1 is the Open button.
    var index = -1
    /// Where step 2 was, to go back to.
    var returnIndex = 0
    var returnFilter = ""
    var touched = false

    var shown: Loading<BrowsePage> { query.isEmpty ? content : results ?? .loading }
    var sections: [BrowseSection] { shown.value?.sections.filter { !$0.items.isEmpty } ?? [] }
    var placeholder: String { content.value?.searchPlaceholder ?? "Search \(app.name)…" }

    struct Cell {
        let item: Item
        let section: Int
        /// Its place in its section, the section's first cell, its size and columns.
        let position: Int
        let start: Int
        let count: Int
        let columns: Int
    }

    static func columns(_ layout: String) -> Int {
        switch layout {
        case "tiles": 2
        case "posters": 4
        default: 1
        }
    }

    var cells: [Cell] {
        var cells: [Cell] = []
        for (s, section) in sections.enumerated() {
            let start = cells.count
            for (i, item) in section.items.enumerated() {
                cells.append(Cell(item: item, section: s, position: i, start: start, count: section.items.count,
                                  columns: Page.columns(section.layout)))
            }
        }
        return cells
    }

    var selected: Item? {
        let cells = self.cells
        return cells.indices.contains(index) ? cells[index].item : nil
    }
}

/// A title on several apps: which one to play it in.
struct Chooser: Equatable {
    var item: Item
    var sourceApp: String?
    var index = 0
}

/// In now-playing mode the keys start on the remote; typing or Tab moves to the apps.
enum Focus: Equatable { case remote, apps }

enum Activity: Equatable {
    case idle
    /// A launch is out; `entry` is the app id.
    case working(entry: String, label: String)
    case failed(String)
    case done(title: String, detail: String, app: AppItem?, thumb: String? = nil)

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
    /// Pinned items (global, all TVs), front and centre in step 2.
    @Published var pins: [Item] = []
    @Published var page: Page?
    @Published var chooser: Chooser?
    /// Search results by source, for `searchQuery`.
    @Published var search: [String: Loading<SearchResult>] = [:]
    @Published var searchQuery = ""
    @Published var thumbs: [String: NSImage] = [:]

    static let columns = 3
    static let searchSources = ["youtube", "titles", "games", "tv"]
    static let sourceTitles = ["youtube": "YouTube", "titles": "Shows & movies", "games": "Games", "tv": "Live TV"]
    /// A hidden window comes back on the same screen within this long; after, fresh.
    static let keepScreenFor: TimeInterval = 300

    private var searchWork: DispatchWorkItem?
    private var searchGeneration = 0
    private var pageWork: DispatchWorkItem?
    private var pageGeneration = 0
    /// App pages already seen, by TV and app: shown at once while they refresh.
    private var pageCache: [String: BrowsePage] = [:]
    private var hiddenAt: Date?
    private var keepScreen = false
    /// The window is closing because something was just put on.
    private var finishing = false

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

    var layout: Layout {
        switch step {
        case .tvs: .tvs
        case .page: .page
        case .apps: showsNowPlaying ? .nowPlaying : .apps
        }
    }

    var query: String { filter.trimmingCharacters(in: .whitespaces) }

    /// Pins this TV can play: their app is installed (or none is needed).
    var visiblePins: [Item] {
        guard let installed = list?.value?.apps else { return pins }
        let ids = Set(installed.map(\.id))
        return pins.filter { pin in
            guard !pin.isTVSearch, let app = pin.playerApp else { return true }
            return ids.contains(app) || ids.contains(pin.id)
        }
    }

    func isPinned(_ id: String) -> Bool { pins.contains { $0.id == id } }

    var pinCount: Int { filter.isEmpty ? visiblePins.count : 0 }

    /// Step 2's lines: pins, then apps; while searching, matching apps, each source's
    /// results as they arrive, and the TV's own search last.
    var rows: [Row] {
        if filter.isEmpty { return visiblePins.map { .item($0, sourceApp: nil) } + entries.map { .app($0) } }
        var rows = entries.map { Row.app($0) }
        for section in searchSections {
            rows += section.items.map { .item($0, sourceApp: section.sourceApp) }
        }
        rows.append(.item(PickerModel.tvSearch(query), sourceApp: nil))
        return rows
    }

    static func tvSearch(_ query: String) -> Item {
        Item(id: "roku-search:\(query)", title: "Search “\(query)” on the TV", kind: "search")
    }

    /// The results for the query in the field, in source order, empty sections dropped.
    var searchSections: [BrowseSection] {
        guard !query.isEmpty, searchQuery == query else { return [] }
        let order = PickerModel.searchSources + search.keys.filter { !PickerModel.searchSources.contains($0) }.sorted()
        return order.compactMap { search[$0]?.value }.flatMap(\.sections)
            .filter { $0.id != "apps" && !$0.items.isEmpty }
    }

    /// Sources still being asked, for their spinners.
    var searchPending: [String] {
        guard !query.isEmpty else { return [] }
        if searchQuery != query { return PickerModel.searchSources }
        return PickerModel.searchSources.filter { search[$0] == .loading }
    }

    /// The tile blocks at the top of step 2, as (first row index, count).
    var grids: [(start: Int, count: Int)] {
        [(0, pinCount), (pinCount, favoriteCount)].filter { $0.count > 0 }
    }

    var selectedRow: Row? {
        let rows = self.rows
        return rows.indices.contains(appIndex) ? rows[appIndex] : nil
    }

    var entries: [AppItem] {
        guard let apps = list?.value?.apps else { return [] }
        return PickerModel.filtered(apps, filter)
    }

    /// The first apps (recents) shown as a row of tiles; none while searching.
    var favoriteCount: Int { filter.isEmpty ? min(PickerModel.columns, entries.count) : 0 }

    var selectedApp: AppItem? {
        if case .app(let app)? = selectedRow { return app }
        return nil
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
        loadPins()
        booted = true
        let then = onBooted
        onBooted = {}
        then()
    }

    /// Synchronous and cheap: the card as the next show should draw it. Returns the
    /// token naming this show.
    @discardableResult
    func prepareForShow() -> Int {
        // Back within a few minutes, on the screen it was left on (an app page, a search);
        // after something was put on, or later, fresh.
        if keepScreen, let hiddenAt, Date().timeIntervalSince(hiddenAt) < PickerModel.keepScreenFor, tv != nil,
           step != .tvs, !launching {
            if case .done = activity { activity = .idle }
            if case .failed = activity, !failedUnseen { activity = .idle }
        } else {
            reset()
        }
        keepScreen = false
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
        loadPins()
        if step != .tvs, let tv { loadApps(tv, force: true) }
        if step == .page, let tv { loadPage(tv) }
    }

    func didHide() {
        visible = false
        showToken += 1
        hides += 1
        stopPolling()
        chooser = nil
        ack = nil
        flash = nil
        powerArmed = nil
        keepScreen = !finishing && (step == .apps || step == .page)
        finishing = false
        hiddenAt = Date()
        if !keepScreen { reset() }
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
        search = [:]
        searchQuery = ""
        searchWork?.cancel()
        page = nil
        chooser = nil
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
        for app in Set(list.apps.compactMap(\.iconApp) + pins.compactMap(\.playerApp)) { loadIcon(app, host: host) }
    }

    /// Item artwork, fetched in the background into `thumbs`.
    func loadThumbs(_ items: [Item]) {
        for url in Set(items.compactMap(\.thumb)) where thumbs[url] == nil {
            if let image = Thumbs.inMemory(url) {
                thumbs[url] = image
            } else {
                Thumbs.load(url) { [weak self] image in self?.thumbs[url] = image }
            }
        }
    }

    /// The same, from disk only and at once (renders).
    func loadThumbsNow(_ items: [Item]) {
        for url in Set(items.compactMap(\.thumb)) { thumbs[url] = Thumbs.loadNow(url) }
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
            if chooser != nil {
                moveChooser(direction)
                return
            }
            let rows = self.rows, count = rows.count, columns = PickerModel.columns
            guard count > 0 else {
                if direction == .left { back() } else if direction == .up, showsNowPlaying { focus = .remote }
                return
            }
            let i = appIndex, grids = self.grids
            let grid = grids.first { i >= $0.start && i < $0.start + $0.count }
            let listStart = grids.last.map { $0.start + $0.count } ?? 0
            func lastRowStart(_ g: (start: Int, count: Int)) -> Int { g.start + ((g.count - 1) / columns) * columns }
            switch direction {
            case .next: appIndex = min(count - 1, i + 1)
            case .previous:
                if i == 0, showsNowPlaying { focus = .remote } else { appIndex = max(0, i - 1) }
            case .left:
                // In the tiles ← walks left; from a row's first tile, or in the list, it goes back.
                if let grid, (i - grid.start) % columns != 0 { appIndex = i - 1 } else { back() }
            case .right:
                if let grid {
                    let p = i - grid.start
                    if p % columns != columns - 1, p + 1 < grid.count { appIndex = i + 1 }
                } else if case .app(let app) = rows[i], app.browse {
                    openPage(app)
                }
            case .down:
                if let grid {
                    let p = i - grid.start, end = grid.start + grid.count
                    if p / columns < (grid.count - 1) / columns {
                        appIndex = min(i + columns, end - 1)
                    } else if let next = grids.first(where: { $0.start == end }) {
                        appIndex = next.start + min(p % columns, next.count - 1)
                    } else if end < count {
                        appIndex = end
                    }
                } else {
                    appIndex = min(count - 1, i + 1)
                }
            case .up:
                if let grid {
                    let p = i - grid.start
                    if p >= columns {
                        appIndex = i - columns
                    } else if let previous = grids.last(where: { $0.start + $0.count == grid.start }) {
                        appIndex = min(lastRowStart(previous) + p % columns, previous.start + previous.count - 1)
                    } else if showsNowPlaying {
                        focus = .remote
                    }
                } else if i == listStart, let previous = grids.last {
                    appIndex = lastRowStart(previous)
                } else if i == 0 {
                    if showsNowPlaying { focus = .remote }
                } else {
                    appIndex = i - 1
                }
            }
        case .page:
            movePage(direction)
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
        if step == .page { return closePage() }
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
        let rows = self.rows
        appIndex = (filter.isEmpty ? rows.firstIndex { $0.id == defaultApp || $0.pinID == defaultApp } : nil) ?? 0
    }

    /// Keeps the highlight on the same line while lines come and go above it.
    private func keepSelection(_ change: () -> Void) {
        let id = selectedRow?.id
        change()
        if let id, let i = rows.firstIndex(where: { $0.id == id }) { appIndex = i }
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
        case .page:
            if let tv { loadPage(tv) }
        }
    }

    // MARK: Filter

    func type(_ text: String) {
        guard step == .apps, !activity.busy else { return }
        touched = true
        focus = .apps
        filter += text
        chooser = nil
        if case .failed = activity { activity = .idle }
        selectDefault()
        searchChanged()
    }

    func deleteBackward() {
        guard step == .apps, !activity.busy, !filter.isEmpty else { return }
        filter.removeLast()
        chooser = nil
        selectDefault()
        searchChanged()
    }

    func clearFilter() {
        filter = ""
        chooser = nil
        selectDefault()
        searchChanged()
    }

    // MARK: Search

    /// After a pause in typing, every source is asked at once; each section shows as
    /// it lands. A newer query drops older answers.
    private func searchChanged() {
        searchWork?.cancel()
        searchGeneration += 1
        let query = self.query
        guard !query.isEmpty, let tv else {
            search = [:]
            searchQuery = ""
            return
        }
        let work = DispatchWorkItem { [weak self] in self?.runSearch(query, tv: tv.id) }
        searchWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.25, execute: work)
    }

    private func runSearch(_ query: String, tv: String) {
        searchGeneration += 1
        let generation = searchGeneration
        keepSelection {
            searchQuery = query
            search = Dictionary(uniqueKeysWithValues: PickerModel.searchSources.map { ($0, Loading<SearchResult>.loading) })
        }
        var failed = 0
        for source in PickerModel.searchSources {
            backend.search(tv: tv, query: query, source: source) { [weak self] result in
                guard let self, self.searchGeneration == generation else { return }
                switch result {
                case .success(let found):
                    self.keepSelection { self.search[source] = .loaded(found) }
                    self.loadThumbs(found.sections.flatMap(\.items))
                case .failure(let error):
                    failed += 1
                    self.keepSelection { self.search[source] = .failed(error.message) }
                    // No source would answer alone: ask for everything at once instead.
                    if failed == PickerModel.searchSources.count { self.searchEverything(query, tv: tv, generation) }
                }
            }
        }
    }

    private func searchEverything(_ query: String, tv: String, _ generation: Int) {
        backend.search(tv: tv, query: query, source: nil) { [weak self] result in
            guard let self, self.searchGeneration == generation, case .success(let found) = result else { return }
            self.keepSelection {
                for section in found.sections {
                    self.search[section.id] = .loaded(SearchResult(query: query, sections: [section]))
                }
            }
            self.loadThumbs(found.sections.flatMap(\.items))
        }
    }

    // MARK: App pages

    func openPage(_ app: AppItem) {
        guard let tv, step == .apps, !activity.busy else { return }
        touched = true
        chooser = nil
        var page = Page(app: app, returnIndex: appIndex, returnFilter: filter)
        if let cached = pageCache["\(tv.id)|\(app.id)"] {
            page.content = .loaded(cached)
            page.index = page.cells.isEmpty ? -1 : 0
        }
        self.page = page
        step = .page
        loadPage(tv)
    }

    func closePage() {
        guard step == .page, let page, !activity.busy else { return }
        pageWork?.cancel()
        chooser = nil
        step = .apps
        filter = page.returnFilter
        appIndex = page.returnIndex
        self.page = nil
    }

    /// The page, shown from cache if it was seen before, refreshed behind it.
    func loadPage(_ tv: TV) {
        guard let app = page?.app else { return }
        pageGeneration += 1
        let generation = pageGeneration
        backend.browse(tv: tv.id, app: app.id, query: nil) { [weak self] result in
            guard let self, self.pageGeneration == generation, self.page?.app.id == app.id else { return }
            switch result {
            case .success(let content):
                self.pageCache["\(tv.id)|\(app.id)"] = content
                self.loadThumbs(content.sections.flatMap(\.items))
                self.page?.content = .loaded(content)
                if self.page?.touched == false { self.page?.index = (self.page?.cells.isEmpty ?? true) ? -1 : 0 }
            case .failure(let error):
                if self.page?.content.value == nil { self.page?.content = .failed(error.message) }
            }
        }
    }

    func pageType(_ text: String) {
        guard step == .page, page != nil, !activity.busy else { return }
        page?.query += text
        pageQueryChanged()
    }

    func pageDeleteBackward() {
        guard step == .page, page?.query.isEmpty == false, !activity.busy else { return }
        page?.query.removeLast()
        pageQueryChanged()
    }

    func pageClearQuery() {
        guard step == .page else { return }
        page?.query = ""
        pageQueryChanged()
    }

    private func pageQueryChanged() {
        pageWork?.cancel()
        pageGeneration += 1
        chooser = nil
        guard var page, let tv else { return }
        let query = page.query.trimmingCharacters(in: .whitespaces)
        page.results = query.isEmpty ? nil : .loading
        page.index = query.isEmpty && !page.cells.isEmpty ? 0 : -1
        self.page = page
        guard !query.isEmpty else { return }
        let app = page.app.id
        let work = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.pageGeneration += 1
            let generation = self.pageGeneration
            self.backend.browse(tv: tv.id, app: app, query: query) { [weak self] result in
                guard let self, self.pageGeneration == generation, self.page?.app.id == app else { return }
                switch result {
                case .success(let found):
                    self.loadThumbs(found.sections.flatMap(\.items))
                    self.page?.results = .loaded(found)
                    if self.page?.touched == false || self.page?.index == -1 {
                        self.page?.index = (self.page?.cells.isEmpty ?? true) ? -1 : 0
                    }
                case .failure(let error):
                    self.page?.results = .failed(error.message)
                }
            }
        }
        pageWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.3, execute: work)
    }

    private func movePage(_ direction: Direction) {
        guard var page else { return }
        if chooser != nil { return moveChooser(direction) }
        let cells = page.cells, i = page.index
        page.touched = true
        defer { self.page = page }
        guard i >= 0, cells.indices.contains(i) else {
            if direction == .down || direction == .next, !cells.isEmpty { page.index = 0 }
            if direction == .left { DispatchQueue.main.async { self.closePage() } }
            return
        }
        let c = cells[i], end = c.start + c.count
        switch direction {
        case .next: page.index = min(cells.count - 1, i + 1)
        case .previous: page.index = i - 1
        case .left:
            if c.columns > 1, c.position % c.columns != 0 { page.index = i - 1 }
            else { DispatchQueue.main.async { self.closePage() } }
        case .right:
            if c.columns > 1, c.position % c.columns != c.columns - 1, c.position + 1 < c.count { page.index = i + 1 }
        case .down:
            if c.position / c.columns < (c.count - 1) / c.columns { page.index = min(i + c.columns, end - 1) }
            else if end < cells.count { page.index = end }
        case .up:
            if c.position >= c.columns { page.index = i - c.columns }
            else if c.start == 0 { page.index = -1 }
            else {
                let previous = cells[c.start - 1]
                page.index = previous.start + ((previous.count - 1) / previous.columns) * previous.columns
            }
        }
    }

    // MARK: Choosing among a title's apps

    private func moveChooser(_ direction: Direction) {
        guard var chooser else { return }
        let count = chooser.item.providers.count
        switch direction {
        case .left, .previous, .up: chooser.index = max(0, chooser.index - 1)
        case .right, .next, .down: chooser.index = min(count - 1, chooser.index + 1)
        }
        self.chooser = chooser
    }

    func chooseProvider(_ index: Int? = nil) {
        guard let chooser else { return }
        let i = index ?? chooser.index
        guard chooser.item.providers.indices.contains(i) else { return }
        self.chooser = nil
        play(chooser.item, sourceApp: chooser.sourceApp, provider: chooser.item.providers[i].app)
    }

    func cancelChooser() { chooser = nil }

    // MARK: Pins

    func loadPins() {
        backend.pins { [weak self] result in
            guard let self, case .success(let pins) = result, pins != self.pins else { return }
            self.keepSelection { self.pins = pins }
            self.loadThumbs(pins)
        }
    }

    /// What ⌘D (or the menu) pins: an app, or an item that can be played again later.
    /// Games end, so their app (or league) is what gets pinned, not the game.
    func pinnable(_ row: Row) -> Item? {
        switch row {
        case .app(let app): return app.isInput ? nil : Item.of(app)
        case .item(let item, let source):
            guard item.kind != "game" else { return nil }
            var item = item
            if item.app == nil, !item.isTitle { item.app = source ?? item.playerApp }
            return item
        }
    }

    /// The thing highlighted now, on step 2 or a page.
    var highlighted: Row? {
        switch step {
        case .apps: return focus == .apps ? selectedRow : nil
        case .page:
            guard let page else { return nil }
            if let item = page.selected { return .item(item, sourceApp: page.app.id) }
            return .app(page.app)
        case .tvs: return nil
        }
    }

    func togglePin(_ row: Row? = nil) {
        guard let row = row ?? highlighted else { return }
        if isPinned(row.pinID) { return unpin(row.pinID) }
        guard var item = pinnable(row) else {
            acknowledge("Games can’t be pinned; pin the app instead")
            return
        }
        item.pinned = true
        let before = pins
        keepSelection { pins.append(item) }
        loadThumbs([item])
        acknowledge("Pinned \(item.title)")
        backend.pin(item) { [weak self] result in self?.pinsAnswered(result, before: before) }
    }

    func unpin(_ id: String) {
        guard let item = pins.first(where: { $0.id == id }) else { return }
        let before = pins
        keepSelection { pins.removeAll { $0.id == id } }
        acknowledge("Unpinned \(item.title)")
        backend.unpin(id) { [weak self] result in self?.pinsAnswered(result, before: before) }
    }

    /// ⌘⌥← / ⌘⌥→ on a pinned tile moves it.
    func movePin(_ delta: Int) {
        guard step == .apps, filter.isEmpty, case .item(let item, _)? = selectedRow,
              let from = pins.firstIndex(where: { $0.id == item.id }) else { return }
        let to = from + delta
        guard pins.indices.contains(to) else { return }
        let before = pins
        keepSelection { pins.swapAt(from, to) }
        backend.orderPins(pins.map(\.id)) { [weak self] result in self?.pinsAnswered(result, before: before) }
    }

    private func pinsAnswered(_ result: Result<[Item], BackendError>, before: [Item]) {
        switch result {
        case .success(let pins):
            if pins != self.pins { keepSelection { self.pins = pins } }
        case .failure(let error):
            keepSelection { pins = before }
            activity = .failed(error.message)
        }
    }

    // MARK: Launching

    /// A click on a tile or row: highlight it and act on it, as Enter would.
    func choose(_ index: Int) {
        guard step == .apps, !activity.busy else { return }
        touched = true
        focus = .apps
        appIndex = index
        activate()
    }

    /// A click on a page item, or on its Open button (-1).
    func choosePage(_ index: Int) {
        guard step == .page, !activity.busy else { return }
        page?.index = index
        page?.touched = true
        activatePage()
    }

    /// Enter on a page: the Open button opens the app; an item plays. `direct` (⌘↩)
    /// always opens the app.
    func activatePage(direct: Bool = false) {
        guard step == .page, let page, let tv, !activity.busy else { return }
        if let chooser { return chooseProvider(chooser.index) }
        if direct || page.selected == nil { return launch(page.app, on: tv) }
        play(page.selected!, sourceApp: page.app.id)
    }

    func chooseTV(_ index: Int) { pick(index + 1) }

    func launchSelected() { activate() }

    /// Enter on step 2: an app with a page opens it (`direct`, ⌘↩: launches it); an
    /// app without one launches; an item plays.
    func activate(direct: Bool = false) {
        guard step == .apps, !activity.busy else { return }
        if let chooser { return chooseProvider(chooser.index) }
        if rows.isEmpty, case .loading = list {
            pendingLaunch = filter.isEmpty
            return
        }
        guard let tv, let row = selectedRow else { return }
        switch row {
        case .app(let app):
            if app.browse, !direct { openPage(app) } else { launch(app, on: tv) }
        case .item(let item, let source):
            play(item, sourceApp: source)
        }
    }

    func launch(_ app: AppItem, on tv: TV) {
        let verb = app.isPreset ? "Starting" : app.isInput ? "Switching to" : "Opening"
        let session = Session(tv: tv.id, tvName: tv.name, app: app.id, appName: app.name,
                              playerApp: app.isPreset ? app.iconApp : app.id, started: Date().timeIntervalSince1970)
        perform(entry: app.id, label: "\(verb) \(app.name)…", slow: app.isPreset ? 20 : 10, tv: tv,
                done: .done(title: app.name, detail: "on \(tv.name)", app: app), session: session) { done in
            self.backend.launch(tv: tv.id, app: app.id, done)
        }
    }

    /// Plays an item. A title on several apps asks which first; apps and presets are
    /// launched like apps.
    func play(_ item: Item, sourceApp: String?, provider: String? = nil) {
        guard let tv, !activity.busy else { return }
        if item.launchesApp {
            let installed = list?.value?.apps.first { $0.id == item.launchID }
            let app = installed ?? AppItem(id: item.launchID, name: item.title,
                                           kind: item.id.hasPrefix("preset:") ? "preset" : "app")
            return launch(item.id.hasPrefix("preset:") ? AppItem(id: app.id, name: item.title, kind: "preset") : app, on: tv)
        }
        if item.isTitle, provider == nil, item.providers.count > 1 {
            chooser = Chooser(item: item, sourceApp: sourceApp)
            return
        }
        let appID = provider ?? item.playerApp ?? sourceApp ?? page?.app.id
        let appName = appID.flatMap { id in list?.value?.apps.first { $0.id == id }?.name }
            ?? item.providers.first { $0.app == appID }?.name
        let session = Session(tv: tv.id, tvName: tv.name, app: appID ?? item.id, appName: appName, playerApp: appID,
                              started: Date().timeIntervalSince1970, itemTitle: item.isTVSearch ? nil : item.title)
        let detail = [appName, "on \(tv.name)"].compactMap { $0 }.joined(separator: " · ")
        let icon = appID.map { AppItem(id: $0, name: appName ?? "", kind: "app") }
        perform(entry: item.id, label: item.isTVSearch ? "Searching on \(tv.name)…" : "Starting \(item.title)…",
                slow: 20, tv: tv, done: .done(title: item.isTVSearch ? "Searching “\(query)”" : item.title,
                                              detail: detail, app: icon, thumb: item.thumb),
                session: item.isTVSearch ? nil : session) { done in
            self.backend.play(tv: tv.id, item: item.id, app: provider, done)
        }
    }

    /// Runs a launch or a play: the CLI is never stopped midway (a preset is a sequence
    /// of keys); when it is slow the card says so and keeps waiting.
    private func perform(entry: String, label: String, slow after: TimeInterval, tv: TV, done: Activity,
                         session: Session?, run: (@escaping Done<Void>) -> Void) {
        guard !activity.busy else { return }
        activity = .working(entry: entry, label: label)
        powerArmed = nil
        chooser = nil
        let slow = DispatchWorkItem { [weak self] in
            guard let self, case .working(let current, _) = self.activity, current == entry else { return }
            self.activity = .working(entry: entry, label: "Still starting on \(tv.name)…")
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + after, execute: slow)
        Busy.mark()
        run { [weak self] result in
            Busy.clear()
            guard let self else { return }
            slow.cancel()
            switch result {
            case .success:
                // The CLI has recorded it as the session; the next show opens on it.
                self.confirm(done) {
                    if let session { self.nowPlaying = NowPlaying(session: session) }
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
                self.finishing = true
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
