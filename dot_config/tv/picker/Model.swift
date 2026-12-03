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
    /// A var so the model tests can keep off the real one.
    static var file = URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent(".local/state/tv/picker.busy")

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

/// Which TV, pairing a Fire TV or AirPlay, or what is playing. Also sets the window's height.
enum Step: Equatable { case tvs, pairing, playing }

/// Pairing with a Fire TV, an AirPlay TV, or a Roku's AirPlay: it shows a PIN, the
/// person types it here.
struct Pairing: Equatable {
    enum Phase: Equatable {
        /// The TV is being asked to show a PIN.
        case asking
        case ready
        /// The PIN is with the TV.
        case checking
        case failed(String)
    }
    static let length = 4

    var tv: TV
    /// Pairing only the AirPlay of a Roku or Apple TV (key A, or `b --airplay` answering
    /// pair_required); once paired, Bloomberg starts on it over AirPlay. Otherwise the TV
    /// itself, and Bloomberg starts on it (its default way) once paired.
    var rokuAirPlay = false
    var pin = ""
    var phase = Phase.asking
    /// Bumped by each wrong PIN (the boxes shake).
    var misses = 0
    var wrong = false
    /// An Apple TV's PIN on screen: "companion" (its remote and app), then "airplay".
    var stage: String?
    /// The Apple TV took its first PIN and now shows a second one, for its AirPlay.
    var second = false
    /// The feed the start that needed this pairing asked for (V: full), asked again once
    /// paired; nil for any other start.
    var feed: Feed?
    /// A wrong PIN ended the attempt (AirPlay and Apple TV pairing: the helper that held
    /// the PIN exits on a miss), so a new PIN was asked for; the card says so until the
    /// next PIN goes in.
    var renewed = false

    /// Paired through the AirPlay helper (a Roku's or AirPlay TV's AirPlay, an Apple TV's
    /// Companion and AirPlay): a wrong PIN ends that attempt, and only a new PIN works.
    /// A Fire TV checks each PIN on its own, so a retype of the same one does.
    var missEndsAttempt: Bool { overAirPlay || tv.isAppleTV }

    init(tv: TV, rokuAirPlay: Bool = false, feed: Feed? = nil) {
        (self.tv, self.rokuAirPlay, self.feed) = (tv, rokuAirPlay, feed)
    }

    var overAirPlay: Bool { rokuAirPlay || tv.isAirPlay }
    var title: String { tv.isAppleTV ? "Pair Apple TV" : overAirPlay ? "Pair AirPlay TV" : "Pair \(tv.kindName)" }

    /// An Apple TV with AirPlay still to pair after this PIN: two PINs in a row.
    var firstOfTwo: Bool { tv.isAppleTV && !rokuAirPlay && !second && stage != "airplay" && tv.airplay?.paired == false }

    /// The line over the PIN boxes.
    var prompt: String {
        if second { return "Paired with \(tv.name). Now its AirPlay: enter the second PIN shown on the TV (2 of 2)" }
        if rokuAirPlay {
            return "Pairing AirPlay on \(tv.name) — enter the PIN shown on the TV, then it plays\(feed == .full ? " full screen" : "") over AirPlay"
        }
        if firstOfTwo { return "Pairing with \(tv.name) — enter the PIN shown on the TV (1 of 2, AirPlay is next)" }
        return "Pairing with \(tv.name) — enter the PIN shown on the TV"
    }

    /// What to do, under the boxes.
    var typeHint: String {
        if renewed { return "Wrong code. Enter the new one on the TV\(second ? " (AirPlay)" : ""), then press Return." }
        return second ? "Enter the second code (AirPlay), then press Return." : "Type the \(Pairing.length)-digit PIN, then press Return."
    }
}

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
    /// It went out over AirPlay and the Roku app took over (the cast failed or dropped,
    /// or the Mac went to sleep).
    var switchedToApp = false

    init(session: Session, status: String? = nil, live: Bool? = nil, switchedToApp: Bool = false) {
        (self.session, self.status, self.live, self.switchedToApp) = (session, status, live, switchedToApp)
    }

    var unreachable: Bool { status == "unreachable" }
    var starting: Bool { status == "starting" }
    /// Started on a TV that can't say what it is playing (a Fire TV without ADB).
    var unverified: Bool { status == "unverified" }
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
    @Published var pairing: Pairing?
    /// Step 1's "TVs to pair" group: open, and highlighted (instead of a TV).
    @Published var pairListOpen = false
    @Published var groupSelected = false
    /// Step 1's "Hidden" group (TVs hidden on this network): open, and highlighted.
    @Published var hiddenListOpen = false
    @Published var hiddenSelected = false
    /// Favorite/hide changes go to the CLI one at a time, in order, so its file ends as sent.
    private struct FlagChange {
        let id: String
        let flag: TVFlag
        let on: Bool
        /// The TV's flags before it, to go back to if it is refused.
        let before: (favorite: Bool, hidden: Bool)
    }
    private var flagQueue: [FlagChange] = []
    private var flagInFlight: String?
    /// By TV: the discovery `generation` current when its last change was answered. A
    /// discovery started no later than that may have read the file before the change.
    private var flagSettled: [String: Int] = [:]
    private var pairGeneration = 0

    /// The speaker level of `audioTV`, as the TV last said.
    @Published var audio: Audio?
    /// Where the volume and mute presses still on their way will leave it, drawn at once.
    @Published var volumeTarget: Int?
    @Published var muteTarget: Bool?
    private(set) var audioTV: String?
    /// TVs that answered volume with "unsupported" (an Apple TV whose TV doesn't take it).
    @Published private(set) var noVolume = Set<String>()
    /// Bumped by each volume or mute press: a level read before it is stale.
    private var audioGeneration = 0
    private var lastRepeat = Date.distantPast

    private struct Command {
        let tv: String
        let remote: Remote
        let arguments: [String]
        let ack: String

        /// Volume and mute: these answer with the level they left.
        var adjusts: Bool { remote.repeats || remote == .mute }
        /// A volume command's steps (+ up, − down).
        var steps: Int? { remote.repeats ? Int(arguments.last ?? "") : nil }

        static func volume(tv: String, _ steps: Int) -> Command {
            let remote: Remote = steps > 0 ? .volumeUp : .volumeDown
            return Command(tv: tv, remote: remote, arguments: ["vol", (steps > 0 ? "+" : "") + String(steps)],
                           ack: remote.acknowledgment)
        }
    }

    /// Remote commands go out one at a time, in order.
    private var queue: [Command] = []
    private var sending = false
    private var inFlight: Command?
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
    private var lastSessionPoll: Date?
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

    /// Unpaired Fire TVs and AirPlay TVs (often a housemate's) wait in a group at the
    /// end of step 1. A hidden one is in the Hidden group instead.
    var pairIndices: [Int] { tvs.indices.filter { tvs[$0].needsPairing && !tvs[$0].hidden } }

    /// TVs hidden on this network: listed only in the "Hidden" group, last.
    var hiddenIndices: [Int] { tvs.indices.filter { tvs[$0].hidden } }

    /// "Fire TVs to pair" or "AirPlay TVs to pair" when they are all one kind, else
    /// "TVs to pair".
    var pairGroupTitle: String {
        let kinds = Set(pairIndices.map { tvs[$0].kind })
        switch kinds {
        case ["firetv"]: return "Fire TVs to pair"
        case ["airplay"]: return "AirPlay TVs to pair"
        case ["appletv"]: return "Apple TVs to pair"
        default: return "TVs to pair"
        }
    }

    /// A row of step 1: a TV (its index), or one of the two folded groups.
    enum Row: Hashable { case tv(Int), pairGroup, hiddenGroup }

    /// Step 1's rows in order: the TVs (favorites first), then the "TVs to pair" group
    /// and the "Hidden" group, each with its TVs after it only while it is open.
    var stepOneRows: [Row] {
        let main = tvs.indices.filter { !tvs[$0].needsPairing && !tvs[$0].hidden }
        // The CLI lists favorites first; kept here too, so a change shows at once.
        var rows = (main.filter { tvs[$0].favorite } + main.filter { !tvs[$0].favorite }).map(Row.tv)
        let pairs = pairIndices, hidden = hiddenIndices
        if !pairs.isEmpty { rows += [.pairGroup] + (pairListOpen ? pairs.map(Row.tv) : []) }
        if !hidden.isEmpty { rows += [.hiddenGroup] + (hiddenListOpen ? hidden.map(Row.tv) : []) }
        return rows
    }

    /// The TVs a digit picks: the numbered rows, in order. Never a hidden one.
    var numbered: [Int] {
        stepOneRows.compactMap { row in
            guard case .tv(let i) = row, !tvs[i].hidden else { return nil }
            return i
        }
    }

    /// What is highlighted on step 1: a TV, a group, or nothing.
    var selectedRow: Row? {
        if groupSelected { return .pairGroup }
        if hiddenSelected { return .hiddenGroup }
        return tv == nil ? nil : .tv(tvIndex)
    }

    /// A group is highlighted rather than a TV.
    var onGroup: Bool { groupSelected || hiddenSelected }

    private func select(_ row: Row) {
        switch row {
        case .tv(let i): tvIndex = i
        case .pairGroup, .hiddenGroup: break
        }
        groupSelected = row == .pairGroup
        hiddenSelected = row == .hiddenGroup
    }

    /// What step 1 shows: the stand-in from the session is not a list of TVs.
    var stepOne: Loading<Discovery> { provisional ? .loading : discovery }

    /// The configured default if it answers, else the last used one that answers, else
    /// the first favorite that answers, else the first that answers, else the configured
    /// default, a favorite or the first listed even though they don't answer. Never a
    /// Fire TV still to pair (often a housemate's, folded away: Enter on one puts a PIN
    /// on their screen), never a hidden TV. nil when every TV is one of those: then
    /// nothing is highlighted.
    static func defaultIndex(_ found: Discovery) -> Int? {
        let listed = { (tv: TV) in !tv.needsPairing && !tv.hidden }
        let ready = { (tv: TV) in tv.online && listed(tv) }
        return found.tvs.firstIndex { $0.id == found.defaultID && ready($0) }
            ?? found.tvs.firstIndex { $0.lastUsed && ready($0) }
            ?? found.tvs.firstIndex { $0.favorite && ready($0) }
            ?? found.tvs.firstIndex { ready($0) }
            ?? found.tvs.firstIndex { $0.id == found.defaultID && listed($0) }
            ?? found.tvs.firstIndex { $0.favorite && listed($0) }
            ?? found.tvs.firstIndex { listed($0) }
    }

    /// `tvIndex` when no TV is highlighted (`tv` is then nil).
    static let noTV = -1

    /// Highlights the default TV; with none, the "Fire TVs to pair" group (Enter opens
    /// it), else the "Hidden" group, never one of their TVs.
    private func selectDefault(_ found: Discovery) {
        if let i = PickerModel.defaultIndex(found) {
            select(.tv(i))
        } else {
            tvIndex = PickerModel.noTV
            groupSelected = found.tvs.contains { $0.needsPairing && !$0.hidden }
            hiddenSelected = !groupSelected && found.tvs.contains { $0.hidden }
        }
    }

    /// A Fire TV to pair is only ever paired from its own row, picked while its group
    /// is open (so the person can see which TV it is).
    private func pairable(_ tv: TV) -> Bool { tv.needsPairing && (tv.hidden ? hiddenListOpen : pairListOpen) }

    /// The TV's row is on screen (its group, if it has one, is open).
    private func showing(_ index: Int) -> Bool { stepOneRows.contains(.tv(index)) }

    /// Step 1 with a TV highlighted that can be played (not a group, not one to pair).
    var playableRow: Bool {
        guard step == .tvs, case .loaded(let found) = stepOne, !found.tvs.isEmpty, !onGroup,
              let tv, !tv.needsPairing else { return false }
        return showing(tvIndex)
    }

    /// Step 1 with a TV highlighted (any: one to pair, a hidden one): F and H act on it.
    var tvRow: Bool {
        guard step == .tvs, case .loaded = stepOne, !onGroup, tv != nil else { return false }
        return showing(tvIndex)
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
        endHold()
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
        ack = nil
        flash = nil
        powerArmed = nil
        // Pairing stays up across a hide: the PIN on the TV is still good.
        guard pairing == nil else { return }
        if case .failed = activity, !failedUnseen { activity = .idle }
        touched = false
        pendingAdvance = false
        pendingPick = nil
        pairListOpen = false
        groupSelected = false
        hiddenListOpen = false
        hiddenSelected = false
        if let nowPlaying, let i = tvs.firstIndex(where: { $0.id == nowPlaying.session.tv }) {
            tvIndex = i
            step = .playing
        } else {
            step = .tvs
            if !provisional, case .loaded(let found) = discovery { selectDefault(found) }
        }
    }

    /// Now playing for `session`, from what is known: no TV has been asked yet.
    func adopt(_ session: Session, network: String?) {
        // An AirPlay TV (its id says so) has no power, volume or home to offer meanwhile;
        // an Apple TV's power is unknown until discovery.
        let name = session.tvName ?? session.tv
        let stand = session.onAirPlayTV ? TV(id: session.tv, name: name, online: true, lastUsed: true, kind: "airplay")
            : session.onAppleTV ? TV(id: session.tv, name: name, online: true, lastUsed: true, kind: "appletv")
            : TV(id: session.tv, name: name, power: "PowerOn", online: true, lastUsed: true)
        // The record says when the app took over from a cast (after a wake or a relaunch).
        nowPlaying = NowPlaying(session: session, switchedToApp: session.fellBack)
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
                  // unverified: started on a Fire TV that can't say what it plays.
                  ["playing", "paused", "unreachable", "unverified"].contains(reply.status ?? "") else { return }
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
                self.discovered(self.keepingFlags(found, since: generation))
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
        let keepGroup: Row? = touched ? (groupSelected ? .pairGroup : hiddenSelected ? .hiddenGroup : nil) : nil
        discovery = .loaded(found)
        provisional = false
        if let keepGroup, stepOneRows.contains(keepGroup) {
            // The group stays highlighted.
        } else if let keep, let i = found.tvs.firstIndex(where: { $0.id == keep }) {
            select(.tv(i))
            // Now folded away (to be paired again, or hidden elsewhere): its group stands for it.
            if !showing(i) { select(found.tvs[i].hidden ? .hiddenGroup : .pairGroup) }
        } else {
            selectDefault(found)
        }
        if hiddenIndices.isEmpty { hiddenListOpen = false }
        if pairIndices.isEmpty { pairListOpen = false }
        fetchIcon()
        resolvePending()
    }

    /// Enter or a digit pressed before the TVs were in: acted on now, but only to start
    /// Bloomberg on a TV that is ready for it. Never pairing (the person couldn't see
    /// which TV it would be), never opening the group; a digit naming no such TV does
    /// nothing at all.
    private func resolvePending() {
        let pick = pendingPick, advancing = pendingAdvance
        pendingPick = nil
        pendingAdvance = false
        if let pick {
            let numbered = self.numbered
            guard numbered.indices.contains(pick - 1), !tvs[numbered[pick - 1]].needsPairing else { return }
            select(.tv(numbered[pick - 1]))
        }
        guard advancing, !onGroup, let tv, !tv.needsPairing, !tv.hidden else { return }
        advance()
    }

    /// Bloomberg's icon from a TV that answers, once per run when missing or stale.
    private func fetchIcon() {
        // Only a Roku serves it (ECP); nothing is asked of any other TV.
        guard !iconFetched, Icons.cached(Bloomberg.app).1 || icon == nil,
              let host = (tv?.online == true && tv?.isRoku == true ? tv?.host : nil)
                ?? tvs.first(where: { $0.isRoku && $0.online && $0.host != nil })?.host
        else { return }
        iconFetched = true
        // Through the backend: a fixture (renders, --fixture runs) never fetches.
        backend.fetchIcon(host: host, app: Bloomberg.app) { [weak self] image in self?.icon = image }
    }

    // MARK: Step 1

    enum Direction { case up, down, next, previous }

    func move(_ direction: Direction) {
        guard step == .tvs, !starting else { return }
        let rows = stepOneRows
        guard !rows.isEmpty else { return }
        touched = true
        if case .failed = activity { activity = .idle }
        let at = selectedRow.flatMap { rows.firstIndex(of: $0) }
        let to: Int
        switch direction {
        // Nothing highlighted yet: down lands on the first row, up on the last.
        case .up, .previous: to = at.map { ($0 - 1 + rows.count) % rows.count } ?? rows.count - 1
        case .down, .next: to = at.map { ($0 + 1) % rows.count } ?? 0
        }
        select(rows[to])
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
        let numbered = self.numbered
        guard numbered.indices.contains(number - 1) else { return }
        select(.tv(numbered[number - 1]))
        advance()
    }

    /// A click on a TV row.
    func chooseTV(_ index: Int) {
        guard step == .tvs, !starting, tvs.indices.contains(index) else { return }
        guard showing(index) else { return }  // Its group is closed.
        touched = true
        select(.tv(index))
        advance()
    }

    /// Opens or closes "Fire TVs to pair"; closing it while one of them is highlighted
    /// leaves the group highlighted.
    func togglePairList() {
        guard step == .tvs, !starting else { return }
        touched = true
        pairListOpen.toggle()
        if !pairListOpen, !onGroup, let tv, tv.needsPairing, !tv.hidden { select(.pairGroup) }
    }

    /// Opens or closes "Hidden"; closing it while one of its TVs is highlighted leaves
    /// the group highlighted.
    func toggleHiddenList() {
        guard step == .tvs, !starting else { return }
        touched = true
        hiddenListOpen.toggle()
        if !hiddenListOpen, !onGroup, tv?.hidden == true { select(.hiddenGroup) }
    }

    /// Enter on step 1: Bloomberg TV Live on the highlighted TV (pairing first if it is a
    /// Fire TV that isn't yet, picked from the open group). Pressed while TVs are still
    /// being looked for, it waits (and then never pairs: see resolvePending).
    func advance() {
        guard step == .tvs, !starting else { return }
        touched = true
        switch stepOne {
        case .loading: pendingAdvance = true
        case .failed: return
        case .loaded:
            if groupSelected { return togglePairList() }
            if hiddenSelected { return toggleHiddenList() }
            guard let tv else { return }  // Nothing highlighted: nothing to do.
            // A hidden TV plays (or pairs) when picked from the open Hidden group.
            // Picked here (Enter, a digit, a click) means "put it on now": a Fire TV
            // starts for real (`b --restart`) even if its recent session would answer
            // already; it can't tell (no ADB) whether that session is still on.
            if !tv.needsPairing, showing(tvIndex) { return start(on: tv, restart: tv.isFireTV) }
            if pairable(tv) {
                enterPairing(tv)
            } else {
                select(tv.hidden ? .hiddenGroup : .pairGroup)  // Folded away: highlight its group instead.
            }
        }
    }

    // MARK: Pairing a Fire TV or AirPlay

    /// Shows the pairing card and asks the TV for a PIN at once. `rokuAirPlay`: a Roku's
    /// AirPlay, asked for by name (A); once paired, Bloomberg starts on it over AirPlay.
    /// `feed`: the start waiting on this pairing asked for it (V's full screen).
    func enterPairing(_ tv: TV, rokuAirPlay: Bool = false, feed: Feed? = nil) {
        guard !starting else { return }
        stopPolling()
        powerArmed = nil
        if case .failed = activity { activity = .idle }
        pairing = Pairing(tv: tv, rokuAirPlay: rokuAirPlay, feed: feed)
        step = .pairing
        requestPIN()
    }

    /// Bloomberg over AirPlay on a Roku or Apple TV that takes it, asked for by name:
    /// never the default (Enter, a click or a digit is the TV's own app). Not yet paired,
    /// its PIN first, then the cast. An Apple TV still to pair at all pairs from its row.
    func startAirPlay(on tv: TV) {
        guard !starting, tv.online, tv.twoWays, !tv.needsPairing else { return }
        touched = true
        if tv.airplayToPair { return enterPairing(tv, rokuAirPlay: true) }
        start(on: tv, airplay: true)
    }

    /// A: on step 1, AirPlay on the highlighted Roku; on Now playing, the other source
    /// (AirPlay ↔ the Roku app) for the Roku that is playing.
    func airPlayKey() {
        switch step {
        case .tvs:
            guard !onGroup, let tv else { return }
            startAirPlay(on: tv)
        case .playing: switchSource()
        case .pairing: break
        }
    }

    /// The AirPlay button on a TV row.
    func startAirPlay(at index: Int) {
        guard step == .tvs, !starting, tvs.indices.contains(index) else { return }
        if tvIndex != index { powerArmed = nil }
        select(.tv(index))
        startAirPlay(on: tvs[index])
    }

    // MARK: Full screen (V)

    /// The full-screen feed on `tv` (`tv b --feed full`): only over AirPlay, so a Roku or
    /// Apple TV that takes it (its AirPlay PIN first when not yet paired, exactly as A
    /// does) or a pure AirPlay TV. Never a Fire TV or a Roku without AirPlay.
    func startFullScreen(on tv: TV) {
        guard !starting, tv.online, tv.takesFullScreen, !tv.needsPairing else { return }
        touched = true
        if tv.airplayToPair { return enterPairing(tv, rokuAirPlay: true, feed: .full) }
        start(on: tv, airplay: tv.twoWays, feed: .full)
    }

    /// V: on step 1, the highlighted TV straight in full screen; on Now playing, the
    /// other feed (BTV+ ↔ full screen) on the TV that is playing.
    func feedKey() {
        switch step {
        case .tvs:
            guard !onGroup, let tv, showing(tvIndex) else { return }
            startFullScreen(on: tv)
        case .playing: switchFeed()
        case .pairing: break
        }
    }

    /// Now playing Bloomberg on a TV that can show full screen: what the feed switch
    /// offers ("Full screen" while on BTV+, "BTV+" while on full screen); nil when there
    /// is no choice (a Fire TV, a Roku without AirPlay, another app, a start out).
    var feedSwitch: String? {
        guard step == .playing, !starting, let nowPlaying, !nowPlaying.starting,
              nowPlaying.session.app == Bloomberg.preset,
              let tv = tvs.first(where: { $0.id == nowPlaying.session.tv }),
              tv.online, tv.takesFullScreen, !tv.needsPairing else { return nil }
        return nowPlaying.session.shownFeed.other.label
    }

    /// The feed switch (or V) on Now playing. To full screen: over AirPlay, pairing it
    /// first when it isn't (from the app too: the cast takes over the TV). Back to BTV+:
    /// the TV's own app when it has one (a Roku or Apple TV: plain `b`, which stops the
    /// cast; Mack: "going back to BTV+ should prefer app"), else BTV+ over AirPlay.
    func switchFeed() {
        guard feedSwitch != nil, let nowPlaying,
              let tv = tvs.first(where: { $0.id == nowPlaying.session.tv }) else { return }
        if nowPlaying.session.shownFeed == .full {
            if tv.twoWays { start(on: tv) } else { start(on: tv, airplay: true, feed: .plus) }
        } else {
            startFullScreen(on: tv)
        }
    }

    // MARK: Favorite and hide

    /// F: favorite or unfavorite the highlighted TV (on this network). A favorite sorts
    /// to the top; favoriting a hidden TV unhides it.
    func toggleFavorite() {
        guard tvRow, let tv else { return }
        setFlag(.favorite, !tv.favorite, at: tvIndex)
    }

    /// H: hide or unhide the highlighted TV (on this network). A hidden TV goes into the
    /// folded "Hidden" group and is never the default; hiding a favorite unfavorites it.
    func toggleHidden() {
        guard tvRow, let tv else { return }
        setFlag(.hidden, !tv.hidden, at: tvIndex)
    }

    /// The row's context menu.
    func toggleFavorite(at index: Int) {
        guard step == .tvs, tvs.indices.contains(index) else { return }
        setFlag(.favorite, !tvs[index].favorite, at: index)
    }

    func toggleHidden(at index: Int) {
        guard step == .tvs, tvs.indices.contains(index) else { return }
        setFlag(.hidden, !tvs[index].hidden, at: index)
    }

    /// Shown at once; the CLI's answer settles it, a refusal puts it back and says why.
    /// A TV hidden while highlighted hands the highlight to the row that takes its place.
    private func setFlag(_ flag: TVFlag, _ on: Bool, at index: Int) {
        guard step == .tvs, !starting, case .loaded(var found) = discovery, found.tvs.indices.contains(index) else { return }
        touched = true
        powerArmed = nil
        if case .failed = activity { activity = .idle }
        let before = found.tvs[index]
        found.tvs[index].apply(flag, on)
        changeTVs(found)
        flagQueue.append(FlagChange(id: before.id, flag: flag, on: on, before: (before.favorite, before.hidden)))
        sendNextFlag()
    }

    private func sendNextFlag() {
        guard flagInFlight == nil, !flagQueue.isEmpty else { return }
        let change = flagQueue.removeFirst()
        flagInFlight = change.id
        backend.mark(tv: change.id, change.flag, change.on) { [weak self] result in
            guard let self else { return }
            self.flagInFlight = nil
            self.flagSettled[change.id] = self.generation
            let later = self.flagQueue.contains { $0.id == change.id }
            if case .failure = result {
                // Back to before it; what was waiting behind it for this TV never goes.
                self.flagQueue.removeAll { $0.id == change.id }
            }
            if case .loaded(var found) = self.discovery, let i = found.tvs.firstIndex(where: { $0.id == change.id }) {
                switch result {
                case .success(let reply):
                    // With more changes to it still to go, they are what it shows.
                    if !later { (found.tvs[i].favorite, found.tvs[i].hidden) = (reply.favorite, reply.hidden) }
                case .failure(let error):
                    (found.tvs[i].favorite, found.tvs[i].hidden) = change.before
                    // Never over a start in flight, nor on another screen.
                    if !self.starting, self.step == .tvs { self.activity = .failed(error.message) }
                }
                self.changeTVs(found)
            }
            self.sendNextFlag()
        }
    }

    /// The list with new flags: a group left empty closes, and a highlight whose row
    /// went away moves to the nearest row (one that plays, else a group).
    private func changeTVs(_ found: Discovery) {
        guard found != discovery.value else { return }
        let rowsBefore = stepOneRows, selected = selectedRow
        discovery = .loaded(found)
        if hiddenIndices.isEmpty { hiddenListOpen = false }
        if pairIndices.isEmpty { pairListOpen = false }
        guard step == .tvs, let selected else { return }  // Now playing keeps its TV.
        reselect(near: rowsBefore.firstIndex(of: selected) ?? 0, unless: selected)
    }

    /// Unless `row` is still on screen: the first TV that plays at or after position
    /// `at`, else the last one before it, else a group, else nothing.
    private func reselect(near at: Int, unless row: Row) {
        let rows = stepOneRows
        guard !rows.contains(row) else { return }
        let plays = { (row: Row) -> Bool in
            if case .tv(let i) = row { return self.tvs.indices.contains(i) && !self.tvs[i].needsPairing }
            return false
        }
        let cut = min(at, rows.count)
        if let row = rows[cut...].first(where: plays) ?? rows[..<cut].last(where: plays)
            ?? rows.first(where: { $0 == .pairGroup || $0 == .hiddenGroup }) {
            select(row)
        } else {
            tvIndex = PickerModel.noTV
            groupSelected = false
            hiddenSelected = false
        }
    }

    /// A discovery that may have read the file before a favorite/hide change was
    /// written (or while one is still on its way): those TVs keep the flags shown.
    private func keepingFlags(_ found: Discovery, since started: Int) -> Discovery {
        var found = found
        let pending = Set(flagQueue.map(\.id) + (flagInFlight.map { [$0] } ?? []))
        for i in found.tvs.indices {
            let id = found.tvs[i].id
            guard pending.contains(id) || (flagSettled[id] ?? -1) >= started,
                  let shown = tvs.first(where: { $0.id == id }) else { continue }
            (found.tvs[i].favorite, found.tvs[i].hidden) = (shown.favorite, shown.hidden)
        }
        return found
    }

    /// Now playing on a Roku or Apple TV that takes AirPlay: what the source switch offers
    /// ("Use AirPlay" while on the app, "Use Roku app" / "Use Bloomberg app" while
    /// casting); nil when there is none.
    var sourceSwitch: String? {
        // Bloomberg only: switching another app's session (tv app hbo) would replace it.
        guard step == .playing, !starting, let nowPlaying, !nowPlaying.starting,
              nowPlaying.session.app == Bloomberg.preset,
              let tv = tvs.first(where: { $0.id == nowPlaying.session.tv }),
              tv.online, tv.twoWays, !tv.needsPairing else { return nil }
        return nowPlaying.session.viaAirPlay ? "Use \(tv.appName)" : "Use AirPlay"
    }

    /// The source switch (or A) on Now playing: the same TV again, the other way.
    func switchSource() {
        guard let label = sourceSwitch, let nowPlaying,
              let tv = tvs.first(where: { $0.id == nowPlaying.session.tv }) else { return }
        if label == "Use AirPlay" { startAirPlay(on: tv) } else { start(on: tv) }
    }

    /// "Show PIN again" (and the first ask): the TV puts a PIN on screen. `afterMiss`: a
    /// wrong PIN ended the attempt; the card says a new one is coming. An Apple TV starts
    /// again from the step that missed (the CLI knows what is paired already): its answer's
    /// `step` says which, and so which line the card shows.
    func requestPIN(afterMiss: Bool = false) {
        guard let pairing, pairing.phase != .checking else { return }
        let id = pairing.tv.id
        self.pairing?.phase = .asking
        self.pairing?.pin = ""
        self.pairing?.wrong = false
        self.pairing?.renewed = afterMiss
        pairGeneration += 1
        let generation = pairGeneration
        backend.pair(tv: id, pin: nil) { [weak self] result in
            guard let self, self.pairGeneration == generation, self.pairing?.tv.id == id else { return }
            switch result {
            case .success(let reply):
                self.pairing?.phase = .ready
                if let step = reply.step {
                    self.pairing?.stage = step
                    // Back to the Companion PIN: it is the first of two again.
                    if step == "companion" { self.pairing?.second = false }
                }
            case .failure(let error): self.pairing?.phase = .failed(error.message)
            }
        }
    }

    func typePIN(_ digit: Character) {
        guard var pairing, digit.isASCII, digit.isNumber, pairing.pin.count < Pairing.length else { return }
        if pairing.phase != .ready, pairing.phase != .asking { return }
        pairing.pin.append(digit)
        pairing.wrong = false
        self.pairing = pairing
    }

    func deletePIN() {
        guard pairing?.pin.isEmpty == false, pairing?.phase != .checking else { return }
        pairing?.pin.removeLast()
    }

    /// Enter: the PIN goes to the TV. Paired, Bloomberg starts on it straight away (over
    /// AirPlay, for a Roku's or Apple TV's AirPlay). An Apple TV may answer with a second
    /// PIN on screen (its AirPlay): the card stays, the boxes empty for it.
    func submitPIN() {
        guard let pairing, pairing.pin.count == Pairing.length, pairing.phase == .ready else { return }
        let id = pairing.tv.id, airplayOnly = pairing.rokuAirPlay || pairing.second
        self.pairing?.phase = .checking
        self.pairing?.renewed = false
        pairGeneration += 1
        let generation = pairGeneration
        backend.pair(tv: id, pin: pairing.pin) { [weak self] result in
            guard let self else { return }
            guard self.pairGeneration == generation, var current = self.pairing, current.tv.id == id else {
                // Left (esc) before the TV answered: the backend kept the pairing all the
                // same, so the row stops saying "Not paired". Nothing starts.
                if case .success(let reply) = result {
                    if airplayOnly {
                        self.markTV(id, airplay: true)
                    } else {
                        self.markTV(id, paired: true, airplay: reply.airplayPaired == true)
                    }
                    self.discover()  // Also drops an answer asked for before the pairing.
                }
                return
            }
            switch result {
            case .success(let reply) where reply.nextPIN:
                // An Apple TV: the first PIN paired it; the one on screen now is its AirPlay's.
                if !airplayOnly { self.markTV(id, paired: true) }
                current.tv = self.tvs.first { $0.id == id } ?? current.tv
                current.phase = .ready
                current.pin = ""
                current.wrong = false
                current.stage = reply.step
                current.second = true
                self.pairing = current
            case .success where current.rokuAirPlay:
                self.markTV(id, airplay: true)
                var tv = current.tv
                tv.airplay?.paired = true
                self.pairing = nil
                self.acknowledge("AirPlay paired with \(tv.name)")
                self.start(on: self.tvs.first { $0.id == id } ?? tv, airplay: true, feed: current.feed)
            case .success(let reply):
                self.markTV(id, paired: true, airplay: reply.airplayPaired ?? current.second)
                var tv = current.tv
                tv.paired = true
                tv.needs = nil
                self.pairing = nil
                self.acknowledge("Paired with \(tv.name)")
                // Its default way (an Apple TV's app), even with its AirPlay just paired too;
                // a pure AirPlay TV asked for full screen casts that again.
                self.start(on: self.tvs.first { $0.id == id } ?? tv, feed: current.feed)
            case .failure(let error) where error.code == "bad_pin":
                current.phase = .ready
                current.pin = ""
                current.misses += 1
                current.wrong = true
                self.pairing = current
                // Over AirPlay (and an Apple TV) the miss ended that attempt: a retype would
                // only answer pair_expired, so a new PIN is asked for at once.
                if current.missEndsAttempt { self.requestPIN(afterMiss: true) }
            case .failure(let error):
                current.phase = .failed(error.message)
                self.pairing = current
            }
        }
    }

    /// Esc / ←: back to the TVs.
    func cancelPairing() {
        guard step == .pairing else { return }
        pairGeneration += 1
        pairing = nil
        step = .tvs
    }

    /// From Now playing to the TVs ("Change TV").
    func back() {
        if step == .pairing { return cancelPairing() }
        guard step == .playing, !starting else { return }
        touched = true
        powerArmed = nil
        if case .failed = activity { activity = .idle }
        step = .tvs
        // The session's TV may be folded away (hidden, or to pair again): its group opens
        // so the highlight is on screen; anything else gone, the nearest row.
        if let selected = selectedRow, !stepOneRows.contains(selected) {
            if case .tv(let i) = selected, tvs.indices.contains(i) {
                if tvs[i].hidden { hiddenListOpen = true } else if tvs[i].needsPairing { pairListOpen = true }
            }
            reselect(near: 0, unless: selected)
        }
    }

    func retry() {
        guard !starting else { return }
        if step == .pairing { return requestPIN() }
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
    /// `airplay`: `tv b --airplay`, a Roku's AirPlay instead of its app (only ever asked
    /// for by name; a pure AirPlay TV casts either way).
    /// `feed`: `--feed full|plus`, asked for only by V (nil: no flag, plus as always).
    /// Full implies AirPlay. `restart`: `b --restart`, only for a Fire TV picked from the
    /// list (advance); never sent to any other kind.
    func start(on tv: TV, airplay: Bool = false, feed: Feed? = nil, restart: Bool = false) {
        guard !starting else { return }
        let airplay = (airplay || feed == .full) && (tv.isRoku || tv.isAppleTV)
        let asked = feed ?? .plus
        let previous = nowPlaying
        let session = Session(tv: tv.id, tvName: tv.name, app: Bloomberg.preset, appName: Bloomberg.title,
                              playerApp: Bloomberg.app, started: Date().timeIntervalSince1970, feed: asked.rawValue)
        stopPolling()
        powerArmed = nil
        nowPlaying = NowPlaying(session: session, status: "starting")
        step = .playing
        activity = .working(asked == .full ? "Starting full screen over AirPlay…"
                            : airplay ? "Starting over AirPlay…" : "Starting Bloomberg TV…")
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
        backend.startBloomberg(tv: tv.id, airplay: airplay, feed: feed, restart: restart && tv.isFireTV) { [weak self] result in
            Busy.clear()
            updates.forEach { $0.cancel() }
            guard let self else { return }
            switch result {
            case .success(let started):
                self.activity = .idle
                // live null: started, but this TV can't say it is live (a Fire TV without
                // ADB, an AirPlay TV).
                var now = NowPlaying(session: session, status: started.live == nil ? "unverified" : "playing",
                                     live: started.live, switchedToApp: started.fallback == true)
                // Already on there: it has been playing since then, not since now.
                if started.already == true, let previous, previous.session.tv == tv.id,
                   previous.session.app == Bloomberg.preset {
                    now.session = previous.session
                    now.switchedToApp = now.switchedToApp || previous.switchedToApp
                }
                if let via = started.via { now.session.via = via }
                // The CLI says which feed is on; one that doesn't (or a fallback that
                // doesn't say) is on what was asked, and the app only ever shows BTV+.
                now.session.feed = started.feed ?? (started.fallback == true || now.session.via == "app"
                                                     ? Feed.plus : asked).rawValue
                self.nowPlaying = now
                self.markTV(tv.id, online: true, power: tv.isRoku ? "PowerOn" : nil)
                let full = now.session.shownFeed == .full
                self.acknowledge(started.fallback == true ? "Bloomberg TV is on, on the \(tv.appName)"
                                 : started.already == true ? "Already on \(tv.name)\(full ? ", full screen" : "")"
                                 : full ? "Full screen is on" : "Bloomberg TV is on")
                if self.visible { self.startPolling() }
            case .failure(let error) where error.pairRequired:
                // The Fire TV, AirPlay TV or Roku's AirPlay forgot us (or never knew us):
                // pair, then it starts again the same way.
                self.activity = .idle
                self.nowPlaying = previous
                self.enterPairing(tv, rokuAirPlay: airplay, feed: feed)
            case .failure(let error):
                self.nowPlaying = previous
                if !self.visible { self.failedUnseen = true }
                self.activity = .failed(error.message)
                if previous?.session.tv != tv.id { self.step = .tvs }
                // What was playing may be gone: a failed switch (V, A) on the same TV can
                // have stopped the cast before it failed. Polling stopped for the start, so
                // ask now and keep asking; the card then ends or corrects itself. (Hidden:
                // the next show asks.)
                if self.visible, previous != nil {
                    self.lastSessionPoll = nil  // Not held back by an Apple TV's 10 s spacing.
                    self.startPolling()
                    self.refresh()
                }
            }
            self.onSettled()
        }
    }

    // MARK: Session

    /// Only while the window is up; hiding stops it.
    func startPolling() {
        guard poll == nil, visible else { return }
        poll = Timer.scheduledTimer(withTimeInterval: pollEvery, repeats: true) { [weak self] _ in self?.refresh() }
        if step == .playing { refreshAudio() }
    }

    func stopPolling() {
        poll?.invalidate()
        poll = nil
    }

    /// Asks the TV how the session is doing: at once on opening, then every few seconds
    /// while its card is in view.
    func refresh() {
        if step == .playing { refreshAudio() }  // Its own quick read: the remote on the TV moves it too.
        guard let nowPlaying, !polling, !starting, !nowPlaying.starting else { return }
        guard nowPlaying.status == nil || (visible && step == .playing) else { return }
        // An Apple TV in its app answers through a pyatv helper (connect + pair-verify,
        // ~1-2 s), so ask it every 10 s rather than every tick; a cast reads a local file.
        let slow = nowPlaying.session.onAppleTV && !nowPlaying.session.viaAirPlay
        if slow, nowPlaying.status != nil, let last = lastSessionPoll,
           Date().timeIntervalSince(last) < 10 { return }
        lastSessionPoll = Date()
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
                // Cast on AirPlay before, the Roku app now: a fallback or handoff happened.
                if (current.session.viaAirPlay && session.via == "app") || session.fellBack { current.switchedToApp = true }
                if session.viaAirPlay { current.switchedToApp = false }
                current.session = session
            }
            current.status = reply.status ?? "playing"
            current.live = reply.live
            nowPlaying = current
            markTV(current.session.tv, online: true, power: reply.power)  // nil: unknown (Fire TV); left as is
        }
    }

    // MARK: Sleep

    /// The Mac is about to sleep (SleepWatcher): an AirPlay cast on a Roku would end with
    /// it, so `tv handoff` moves it to the Roku app first; `done` once that has answered
    /// (either way). Always asked, never decided here: hidden, the picker stops checking
    /// the session, so what it remembers can be stale (a cast started from the CLI
    /// meanwhile), and the backend answers noop for anything that isn't AirPlay on a
    /// Roku. The caller bounds the wait.
    func sleepHandoff(_ done: @escaping () -> Void) {
        backend.handoff { [weak self] result in
            if case .success(let reply) = result, reply.via == "app", let self, var now = self.nowPlaying,
               now.session.viaAirPlay {
                now.session.via = "app"
                now.session.fallback = true
                now.session.feed = Feed.plus.rawValue  // The app shows BTV+ only.
                now.switchedToApp = true
                self.nowPlaying = now
            }
            done()
        }
    }

    /// The session is over (the TV is off, or on something else): back to the TVs, with
    /// the default one highlighted.
    private func endSession() {
        nowPlaying = nil
        stopPolling()
        guard !starting else { return }
        step = .tvs
        if !provisional, case .loaded(let found) = discovery { selectDefault(found) }
    }

    /// `paired`: the TV itself (a Fire TV, an AirPlay TV, an Apple TV's Companion);
    /// `airplay`: a Roku's or Apple TV's AirPlay.
    func markTV(_ id: String, online: Bool? = nil, power: String? = nil, paired: Bool? = nil, airplay: Bool? = nil) {
        guard case .loaded(var found) = discovery, let i = found.tvs.firstIndex(where: { $0.id == id }) else { return }
        if let online { found.tvs[i].online = online }
        if let power { found.tvs[i].power = power }
        if paired == true, !found.tvs[i].isRoku {  // A Roku pairs only its AirPlay.
            found.tvs[i].paired = true
            found.tvs[i].needs = nil
        }
        if airplay == true { found.tvs[i].airplay?.paired = true }
        guard found != discovery.value else { return }
        discovery = .loaded(found)
    }

    // MARK: Remote

    /// A control-bar press (or its shortcut). Nothing here closes the picker. Power turns
    /// an off TV on at once; an on TV goes off only on a second press within 2 s.
    /// `repeating` presses (a held key or button) are dropped while two of the same are
    /// already waiting, so a release stops soon.
    func press(_ remote: Remote, repeating: Bool = false) {
        // A Fire TV still to pair takes nothing; its refusal would start pairing, which
        // only ever starts from picking its row.
        guard let tv, tv.online, !tv.needsPairing, available(remote) else { return }
        if remote == .power, tv.isAirPlay { return stopCast() }
        if remote == .power {
            guard !starting else { return }
            // Unknown power (a Fire TV often can't say) counts as on: the button turns it off.
            if tv.isOff { send(Command(tv: tv.id, remote: .power, arguments: ["on"], ack: "\(tv.name) turned on")) } else { requestPowerOff() }
            return
        }
        if remote.repeats { return nudgeVolume(tv, remote == .volumeUp ? 1 : -1, repeating: repeating) }
        if remote == .mute, let shown = shownAudio { muteTarget = !shown.muted }
        if remote == .mute { audioGeneration += 1 }
        send(Command(tv: tv.id, remote: remote, arguments: remote.command, ack: remote.acknowledgment))
    }

    /// Whether the remote's TV takes `remote` at all. An AirPlay TV takes only play/pause,
    /// and power as "Stop" (the cast it is playing); no volume, mute or home over AirPlay.
    /// A Roku showing an AirPlay cast keeps the whole remote (ECP still works).
    /// An Apple TV has no mute, and volume only if its TV takes it (HDMI-CEC): there is
    /// no level to read, so Vol −/+ are offered until the TV answers unsupported.
    func available(_ remote: Remote) -> Bool {
        guard let tv else { return true }
        if tv.isAppleTV {
            switch remote {
            case .mute: return false
            case .volumeDown, .volumeUp: return !noVolume.contains(tv.id)
            case .power, .play, .home: return true
            }
        }
        guard tv.isAirPlay else { return true }
        switch remote {
        case .play: return true
        case .power: return nowPlaying?.session.tv == tv.id && nowPlaying?.starting == false
        case .mute, .volumeDown, .volumeUp, .home: return false
        }
    }

    /// The power button on an AirPlay TV: stops the cast at once (nothing to confirm;
    /// the TV itself stays on).
    private func stopCast() {
        guard let tv, tv.isAirPlay, !starting, available(.power) else { return }
        powerArmed = nil
        send(Command(tv: tv.id, remote: .power, arguments: ["off"], ack: "Stopped on \(tv.name)"))
    }

    /// One volume step. The level shown moves at once; steps pressed while one is out
    /// join the volume command waiting behind it, so a held key costs one trip per
    /// answer, not one per repeat, and stops as soon as it is let go. Repeats (key
    /// auto-repeat, a held button) count at most 10 a second.
    private func nudgeVolume(_ tv: TV, _ step: Int, repeating: Bool = false) {
        if repeating {
            guard Date().timeIntervalSince(lastRepeat) >= 0.1 else { return }
            lastRepeat = Date()
        }
        var step = step
        let shown = shownAudio
        if let shown { step = max(0, min(100, shown.volume + step)) - shown.volume }  // Not past 0 or 100.
        guard step != 0 else { return }
        if case .failed = activity { activity = .idle }
        light(step > 0 ? .volumeUp : .volumeDown)
        audioGeneration += 1
        if let shown { volumeTarget = shown.volume + step }
        if let last = queue.last, last.tv == tv.id, let steps = last.steps {
            queue.removeLast()
            if steps + step != 0 { queue.append(.volume(tv: tv.id, steps + step)) }
        } else {
            queue.append(.volume(tv: tv.id, step))
        }
        sendNext()
    }

    private var hold: Timer?
    private var holdKey: UInt16?

    /// Volume held down (an arrow key or the button): a step now, then ~11 a second
    /// after a short pause, until `endHold()`. Paced here rather than by key auto-repeat,
    /// so it repeats the same whatever the keyboard settings, and in the mouse-tracking
    /// run loop mode too. A held key is checked each tick, in case its key-up is lost.
    func startHold(_ remote: Remote, key: UInt16? = nil) {
        guard remote.repeats else { return press(remote) }
        endHold()
        press(remote)
        holdKey = key
        let started = Date()
        hold = Self.timer(after: 0.35) { [weak self] in
            guard let self, self.hold != nil else { return }
            self.hold = Self.timer(every: 0.09) { [weak self] in
                guard let self else { return }
                let keyDown = self.holdKey.map { CGEventSource.keyState(.combinedSessionState, key: CGKeyCode($0)) } ?? true
                guard self.visible, keyDown, Date().timeIntervalSince(started) < 10 else { return self.endHold() }
                self.press(remote)
            }
        }
    }

    func endHold() {
        hold?.invalidate()
        hold = nil
        holdKey = nil
    }

    private static func timer(after delay: TimeInterval = 0, every interval: TimeInterval? = nil,
                              _ tick: @escaping () -> Void) -> Timer {
        let timer = Timer(timeInterval: interval ?? delay, repeats: interval != nil) { _ in tick() }
        RunLoop.main.add(timer, forMode: .common)
        return timer
    }

    /// A click or drag on the level: the steps from where it is shown to `level`.
    func setVolume(_ level: Int) {
        guard let tv, tv.online, !tv.needsPairing, available(.volumeUp), let shown = shownAudio else { return }
        nudgeVolume(tv, max(0, min(100, level)) - shown.volume)
    }

    /// The level the card shows for the remote's TV: where the presses on their way will
    /// leave it. nil: not known (a Fire TV, or not read yet).
    var shownAudio: Audio? {
        guard let audio, let tv, audioTV == tv.id else { return nil }
        return Audio(volume: volumeTarget ?? audio.volume, muted: muteTarget ?? audio.muted)
    }

    /// Volume or mute presses for `tv` still queued or out.
    private func adjusting(_ tv: String) -> Bool {
        (inFlight.map { $0.tv == tv && $0.adjusts } ?? false) || queue.contains { $0.tv == tv && $0.adjusts }
    }

    /// Reads the remote's TV's level (a Roku says; a Fire TV or AirPlay TV doesn't).
    /// Skipped while presses are on their way: their own answers carry it.
    func refreshAudio() {
        guard visible, let tv, tv.online, tv.isRoku, !adjusting(tv.id) else { return }
        let generation = audioGeneration, id = tv.id
        backend.audio(tv: tv) { [weak self] audio in
            guard let self, let audio, self.audioGeneration == generation, !self.adjusting(id) else { return }
            self.setAudio(audio, for: id)
        }
    }

    /// The TV's word on its level. Once nothing more is on its way, it replaces what was
    /// drawn ahead of it.
    func setAudio(_ audio: Audio, for tv: String) {
        if self.audio != audio { self.audio = audio }
        audioTV = tv
        settleTargets(tv)
    }

    private func settleTargets(_ tv: String) {
        guard !adjusting(tv) else { return }
        if volumeTarget != nil { volumeTarget = nil }
        if muteTarget != nil { muteTarget = nil }
    }

    /// The power button on a TV row in step 1.
    func powerTV(at index: Int) {
        guard step == .tvs, !starting, tvs.indices.contains(index) else { return }
        if tvIndex != index { powerArmed = nil }
        tvIndex = index
        press(.power)
    }

    func requestPowerOff() {
        guard let tv, tv.online, !tv.isOff, !starting else { return }
        if tv.isAirPlay { return stopCast() }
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
        inFlight = command
        if command.adjusts, let target = tvs.first(where: { $0.id == command.tv }) {
            backend.adjust(tv: target, command.arguments) { [weak self] result in
                guard let self else { return }
                self.sending = false
                self.inFlight = nil
                switch result {
                case .success(let audio):
                    if let audio {
                        self.setAudio(audio, for: command.tv)
                    } else {  // Sent another way (a Fire TV, or the CLI after ECP refused): ask.
                        self.settleTargets(command.tv)
                        self.refreshAudio()
                    }
                    // The level drawn says it; the words are for a TV that can't.
                    if self.audioTV != command.tv || self.audio == nil { self.acknowledge(command.ack) }
                    self.sendNext()
                case .failure(let error):
                    self.failed(command, error)
                    self.settleTargets(command.tv)
                    self.refreshAudio()
                }
            }
            return
        }
        backend.control(tv: command.tv, command.arguments) { [weak self] result in
            guard let self else { return }
            self.sending = false
            self.inFlight = nil
            switch result {
            case .success:
                switch command.arguments {
                case ["on"]: self.markTV(command.tv, power: "PowerOn")
                case ["off"]:
                    // An AirPlay TV only stopped its cast; its power is still unknown.
                    if self.tvs.first(where: { $0.id == command.tv })?.isAirPlay != true {
                        self.markTV(command.tv, power: "DisplayOff")
                    }
                    // Off is the end of the session; the card shows the TVs again.
                    if self.nowPlaying?.session.tv == command.tv, !self.starting { self.endSession() }
                default: break
                }
                self.acknowledge(command.ack)
                self.sendNext()
            case .failure(let error):
                self.failed(command, error)
            }
        }
    }

    private func failed(_ command: Command, _ error: BackendError) {
        // The rest were meant for a TV that just refused; don't pile on.
        queue.removeAll()
        // Volume this TV can't do (an Apple TV whose TV doesn't take it): its buttons and
        // hints go for the rest of the run; the message says why.
        if error.code == "unsupported", command.remote.repeats {
            noVolume.insert(command.tv)
            endHold()
        }
        if error.pairRequired, !starting, let tv = tvs.first(where: { $0.id == command.tv }) {
            enterPairing(tv)
        } else if !starting {
            activity = .failed(error.message)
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

// MARK: - Keys

/// One key on the hint bar, with the keys that do the same thing (aliases).
/// `KeyTable` is the one list: the window acts only on keys it lists for the screen
/// (PickerController.handle), the hint bar is drawn from it, and the model tests check it
/// against the handler's cases, so no key works without a hint.
struct KeyHelp {
    /// The key the hint shows, as the handler names it ("a", "↩", "space", "⌘⇧h", "1"…).
    let keys: [String]
    /// Which row of the bar it sits in (KeyTable.groups gives each screen's order).
    let group: HintGroup
    /// Keys that do the same as `keys`, so they need no hint of their own (j/k, ⌘M…).
    var aliases: [String] = []
    let cap: (PickerModel) -> String
    let label: (PickerModel) -> String
    /// Whether the bar shows it now: only when it does something.
    var shows: (PickerModel) -> Bool = { _ in true }
    /// Hidden, it still keeps its cell (left empty), so moving the highlight between TVs
    /// never moves another hint (A and V on the TV list).
    var holdsSlot: (PickerModel) -> Bool = { _ in false }
    /// Every label the cell may show on this screen, so its column is as wide as the widest
    /// and never shifts when the label changes (Turn on / Turn off, Favorite / Unfavorite).
    var room: (PickerModel) -> [String] = { _ in [] }

    init(_ keys: [String], _ group: HintGroup, aliases: [String] = [], cap: String, label: String,
         shows: @escaping (PickerModel) -> Bool = { _ in true }, holdsSlot: @escaping (PickerModel) -> Bool = { _ in false }) {
        self.init(keys, group, aliases: aliases, cap: { _ in cap }, label: { _ in label }, shows: shows, holdsSlot: holdsSlot)
    }

    init(_ keys: [String], _ group: HintGroup, aliases: [String] = [], cap: @escaping (PickerModel) -> String,
         label: @escaping (PickerModel) -> String, room: @escaping (PickerModel) -> [String] = { _ in [] },
         shows: @escaping (PickerModel) -> Bool = { _ in true },
         holdsSlot: @escaping (PickerModel) -> Bool = { _ in false }) {
        self.keys = keys
        self.group = group
        self.aliases = aliases
        self.cap = cap
        self.label = label
        self.room = room
        self.shows = shows
        self.holdsSlot = holdsSlot
    }

    func hint(_ model: PickerModel) -> Hint { Hint(cap: cap(model), label: label(model), group: group) }
}

/// The bar's hints by meaning, in the screen's order (KeyTable.groups): the order the
/// grid fills its rows in.
enum HintGroup: String {
    /// TV list: ↩ Play, 1–N Pick, ↑↓ Move.
    case start
    /// TV list, the highlighted TV: A, V, P, F, H.
    case thisTV
    /// Now playing: ↑↓ Volume, M Mute, space Play/Pause.
    case playback
    /// Now playing: A (AirPlay ↔ app), V (BTV+ ↔ full screen), when they apply.
    case switches
    /// Now playing, the TV itself: ⇧⌘H Home, P power.
    case tv
    /// Where to go: R Refresh / ← Change TV, esc.
    case navigation
    /// Pairing: the whole bar.
    case pin
}

/// A hint on the bar: a keycap and what it does.
struct Hint: Equatable {
    let cap: String
    let label: String
    var group: HintGroup = .navigation
}

/// One cell of the bar's grid: a hint, or (not shown) the empty room it holds.
struct HintCell: Equatable {
    let hint: Hint
    let shown: Bool
    /// Labels it keeps room for besides its own.
    var room: [String] = []
}

/// One group of the bar, its cells in table order.
struct HintSection: Equatable {
    let group: HintGroup
    let cells: [HintCell]
    var shown: [Hint] { cells.filter(\.shown).map(\.hint) }
}

/// The hint bar as a grid: the cells in bar order, filled row by row into a fixed number of
/// columns (KeyTable.columns), so only the last row can be short (left-aligned). Every
/// column is as wide as its widest cell on any row (and every label it may switch to), so
/// caps and labels line up down the bar and stay put. Each cell is a keycap right-aligned
/// in its column's cap width, 5 pt, then the label left-aligned. The block is centered.
struct HintGrid: Equatable {
    /// Rows of cells; nil is an empty cell kept for a hint that holds its slot.
    let lines: [[Hint?]]
    let capWidths: [CGFloat]
    let labelWidths: [CGFloat]
    static let gap: CGFloat = 5
    static let spacing: CGFloat = 14

    var columns: Int { capWidths.count }
    var width: CGFloat {
        zip(capWidths, labelWidths).map { $0 + HintGrid.gap + $1 }.reduce(0, +) + CGFloat(max(0, columns - 1)) * HintGrid.spacing
    }

    /// The margin either side when the block is centered in `available`.
    func margin(in available: CGFloat) -> CGFloat { max(0, ((available - width) / 2).rounded(.down)) }

    /// `capWidth` and `labelWidth` measure a cap and a label as drawn. Fewer columns only
    /// if `columns` wouldn't fit `width` (it always does at the card's size).
    static func layout(_ cells: [HintCell], columns: Int, width: CGFloat,
                       capWidth: (String) -> CGFloat, labelWidth: (String) -> CGFloat) -> HintGrid {
        guard !cells.isEmpty else { return HintGrid(lines: [], capWidths: [], labelWidths: []) }
        var best = HintGrid(lines: [], capWidths: [], labelWidths: [])
        for n in stride(from: max(1, min(columns, cells.count)), through: 1, by: -1) {
            let rows = stride(from: 0, to: cells.count, by: n).map { Array(cells[$0..<min($0 + n, cells.count)]) }
            var caps = [CGFloat](repeating: 0, count: n), labels = caps
            for row in rows {
                for (c, cell) in row.enumerated() {
                    caps[c] = max(caps[c], capWidth(cell.hint.cap))
                    labels[c] = max(labels[c], ([cell.hint.label] + cell.room).map(labelWidth).max() ?? 0)
                }
            }
            best = HintGrid(lines: rows.map { $0.map { $0.shown ? $0.hint : nil } }, capWidths: caps, labelWidths: labels)
            if best.width <= width { break }
        }
        return best
    }
}

enum KeyTable {
    static func entries(_ step: Step) -> [KeyHelp] {
        switch step {
        case .tvs: tvList
        case .playing: nowPlaying
        case .pairing: pairing
        }
    }

    /// The remote's ⌘ chords also work on the TV highlighted in the list. They are the
    /// same keys Now playing hints (as M, space, ↑↓, ⇧⌘H), so the list doesn't repeat them.
    static let unhinted: [Step: [String]] = [.tvs: ["⌘↑", "⌘↓", "⌘m", "⌘p", "⌘⇧h"], .playing: ["⌘r"]]

    /// Every key the handler may act on for this screen.
    static func tokens(_ step: Step) -> Set<String> {
        Set(entries(step).flatMap { $0.keys + $0.aliases } + (unhinted[step] ?? []))
    }

    static func handles(_ token: String, on step: Step) -> Bool { tokens(step).contains(token) }

    /// The bar's groups on this screen, top to bottom. The table lists each screen's
    /// entries in this order (the tests hold it to that).
    static func groups(_ step: Step) -> [HintGroup] {
        switch step {
        case .tvs: [.start, .thisTV, .navigation]
        case .playing: [.playback, .switches, .tv, .navigation]
        case .pairing: [.pin]
        }
    }

    /// The bar's columns: three, filled row by row; pairing's four hints are one row.
    static func columns(_ step: Step) -> Int { step == .pairing ? entries(step).count : 3 }

    /// The bar's groups with their cells: shown hints, and the empty cells of hidden ones
    /// that hold their slot. A group with neither is left out. The groups give the order
    /// only: the grid fills its rows straight through them.
    static func sections(_ model: PickerModel) -> [HintSection] {
        let entries = entries(model.step)
        return groups(model.step).compactMap { group in
            let cells = entries.filter { $0.group == group }.compactMap { entry -> HintCell? in
                let shown = entry.shows(model)
                guard shown || entry.holdsSlot(model) else { return nil }
                return HintCell(hint: entry.hint(model), shown: shown, room: entry.room(model))
            }
            return cells.isEmpty ? nil : HintSection(group: group, cells: cells)
        }
    }

    /// The hints shown, in bar order (group by group).
    static func bar(_ model: PickerModel) -> [Hint] { sections(model).flatMap(\.shown) }

    private static let digits = (1...9).map(String.init)

    // MARK: Step 1: the TVs

    private static func loaded(_ m: PickerModel) -> Bool {
        if case .loaded(let found) = m.stepOne { return !found.tvs.isEmpty }
        return false
    }

    private static func loading(_ m: PickerModel) -> Bool {
        if case .loading = m.stepOne { return true }
        return false
    }

    /// The highlighted TV takes remote keys (on, answering, not one to pair).
    private static func remote(_ m: PickerModel) -> Bool { m.playableRow && m.tv?.online == true }

    private static func powerLabel(_ m: PickerModel) -> String {
        m.tv?.isAirPlay == true ? "Stop" : m.tv?.isOff == true ? "Turn on" : "Turn off"
    }

    private static let powerLabels = ["Turn off", "Turn on", "Stop"]

    // On the list every hint but R and esc keeps its cell while the TVs are in, so moving
    // the highlight (to a Fire TV: no A or V; to a group: no Pick) never moves another.
    private static let tvList: [KeyHelp] = [
        // Start
        KeyHelp(["↩"], .start, aliases: ["→", "l"], cap: { _ in "↩" },
                label: { m in m.groupSelected ? (m.pairListOpen ? "Hide" : "Show") : m.hiddenSelected ? (m.hiddenListOpen ? "Hide" : "Show")
                    : m.tv?.needsPairing == true ? "Pair" : "Play" },
                room: { _ in ["Play", "Pair", "Show", "Hide"] },
                shows: { m in loading(m) || (loaded(m) && (m.onGroup || m.tv != nil)) }, holdsSlot: loaded),
        // While loading, a digit is kept and played once the TVs are in.
        KeyHelp(digits, .start, cap: { m in m.numbered.isEmpty ? "1–9" : "1–\(min(9, m.numbered.count))" }, label: { _ in "Pick" },
                shows: { m in m.playableRow || loading(m) }, holdsSlot: loaded),
        KeyHelp(["↑", "↓"], .start, aliases: ["j", "k", "tab", "⇧tab", "⌃n", "⌃p"], cap: "↑↓", label: "Move", shows: loaded),
        // This TV
        KeyHelp(["a"], .thisTV, cap: "A", label: "AirPlay",
                shows: { m in remote(m) && m.tv?.twoWays == true }, holdsSlot: loaded),
        // Straight to the full-screen feed (over AirPlay): only where AirPlay is.
        KeyHelp(["v"], .thisTV, cap: "V", label: Feed.full.label,
                shows: { m in remote(m) && m.tv?.takesFullScreen == true }, holdsSlot: loaded),
        KeyHelp(["p"], .thisTV, aliases: ["⌘⌫"], cap: { _ in "P" }, label: powerLabel, room: { _ in powerLabels },
                shows: { m in remote(m) && m.available(.power) }, holdsSlot: loaded),
        KeyHelp(["f"], .thisTV, cap: { _ in "F" }, label: { m in m.tv?.favorite == true ? "Unfavorite" : "Favorite" },
                room: { _ in ["Favorite", "Unfavorite"] }, shows: { m in m.tvRow }, holdsSlot: loaded),
        KeyHelp(["h"], .thisTV, cap: { _ in "H" }, label: { m in m.tv?.hidden == true ? "Unhide" : "Hide" },
                room: { _ in ["Hide", "Unhide"] }, shows: { m in m.tvRow }, holdsSlot: loaded),
        // Navigation. R starts discovery over, while loading too.
        KeyHelp(["r"], .navigation, aliases: ["⌘r"], cap: { _ in "R" }, label: { m in loaded(m) || loading(m) ? "Refresh" : "Retry" },
                room: { _ in ["Refresh", "Retry"] }),
        KeyHelp(["esc"], .navigation, cap: "esc", label: "Close"),
    ]

    // MARK: Now playing

    private static let nowPlaying: [KeyHelp] = [
        // Playback
        KeyHelp(["↑", "↓"], .playback, aliases: ["⌘↑", "⌘↓"], cap: "↑↓", label: "Volume", shows: { m in m.available(.volumeUp) }),
        KeyHelp(["m"], .playback, aliases: ["⌘m"], cap: "M", label: "Mute", shows: { m in m.available(.mute) }),
        KeyHelp(["space"], .playback, aliases: ["⌘p"], cap: "space", label: "Play/Pause"),
        // Switches: room for both ways, so switching never moves the grid.
        KeyHelp(["a"], .switches, cap: { _ in "A" }, label: { m in m.sourceSwitch ?? "" },
                room: { m in ["Use AirPlay", "Use \(m.tv?.appName ?? "Roku app")"] }, shows: { m in m.sourceSwitch != nil }),
        KeyHelp(["v"], .switches, cap: { _ in "V" }, label: { m in m.feedSwitch ?? "" },
                room: { _ in [Feed.plus.label, Feed.full.label] }, shows: { m in m.feedSwitch != nil }),
        // The TV
        KeyHelp(["⌘⇧h"], .tv, cap: "⇧⌘H", label: "Home", shows: { m in m.available(.home) }),
        KeyHelp(["p"], .tv, aliases: ["⌘⌫"], cap: { _ in "P" }, label: powerLabel, room: { _ in powerLabels },
                shows: { m in m.available(.power) }),
        // Navigation
        KeyHelp(["←"], .navigation, aliases: ["⌘←", "⌘["], cap: "←", label: "Change TV"),
        KeyHelp(["esc"], .navigation, cap: "esc", label: "Close"),
    ]

    // MARK: Pairing

    private static let pairing: [KeyHelp] = [
        KeyHelp(["0"] + digits, .pin, aliases: ["⌫"], cap: "0–9", label: "PIN"),
        KeyHelp(["↩"], .pin, cap: "↩", label: "Pair"),
        KeyHelp(["r"], .pin, aliases: ["⌘r"], cap: "R", label: "New PIN"),
        KeyHelp(["esc"], .pin, aliases: ["←", "⌘←", "⌘["], cap: "esc", label: "Back"),
    ]
}

