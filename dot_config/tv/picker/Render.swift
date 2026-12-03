// --render: the card drawn offscreen from fixtures, for checking the design without
// showing a window to anyone.
import Cocoa

func renderCard(to out: String) -> Never {
    NSApplication.shared.setActivationPolicy(.prohibited)
    func fail(_ message: String) -> Never {
        FileHandle.standardError.write(Data("render: \(message)\n".utf8))
        exit(64)
    }
    guard let directory = option("--fixture") ?? ProcessInfo.processInfo.environment["TV_PICKER_FIXTURE"] else {
        fail("--fixture DIR is required")
    }
    let backend = FixtureBackend(URL(fileURLWithPath: (directory as NSString).expandingTildeInPath, isDirectory: true))
    let state = option("--state") ?? "ready"
    let model = PickerModel(backend: backend)

    let found: Discovery
    switch backend.load("discover.json") as Result<Discovery, BackendError> {
    case .success(let value): found = value
    case .failure(let error): fail(error.message)
    }

    model.prepareForShow()
    if let name = option("--session") {
        // As a show would go: the cached session first, then the TV's answer.
        let reply: Result<SessionReply, BackendError> = backend.load("session-\(name).json")
        guard case .success(let live) = reply else { fail("no fixtures/session-\(name).json") }
        guard let session = live.session ?? live.endedSession else { fail("session-\(name).json has no session") }
        model.adopt(session, network: live.network)
        model.discovered(found)
        if state != "cached" { model.apply(live) }
        if state == "switched" {
            // The next check finds the cast became the Roku app (a fallback or handoff).
            var now = live
            now.session?.via = "app"
            now.session?.feed = Feed.plus.rawValue  // The app shows BTV+ only.
            model.apply(now)
        }
    } else {
        model.discovered(found)
    }
    if let select = option("--select").flatMap(Int.init), model.tvs.indices.contains(select - 1) { model.tvIndex = select - 1 }
    if model.tvs.isEmpty { fail("the fixture has no TVs") }
    // Nothing is highlighted when every TV is still to pair; states about one TV need one.
    var tv: TV {
        guard let tv = model.tv else { fail("no TV is highlighted for --state \(state) (try --select N)") }
        return tv
    }

    func starting(_ label: String) {
        let session = Session(tv: tv.id, tvName: tv.name, app: Bloomberg.preset, appName: Bloomberg.title,
                              playerApp: Bloomberg.app, started: Date().timeIntervalSince1970)
        model.nowPlaying = NowPlaying(session: session, status: "starting")
        model.step = .playing
        model.activity = .working(label)
    }

    switch state {
    case "ready", "cached": break
    case "switched":
        guard model.nowPlaying?.switchedToApp == true else { fail("--state switched needs a --session cast via AirPlay") }
    case "loading": model.discovery = .loading
    case "empty":
        var none = found
        none.tvs = []
        model.discovery = .loaded(none)
    case "error":
        model.step = .tvs
        model.activity = .failed("Beta Theta TV didn’t answer (timed out after 5 s). Is it on this Wi-Fi?")
    case "app-missing":
        // A start answered launch-app-missing.json ({"ok":false,"error":…,"code":"app_missing"}).
        guard case .failure(let error) = backend.load("launch-app-missing.json") as Result<Started, BackendError> else {
            fail("--state app-missing needs fixtures/launch-app-missing.json with ok:false")
        }
        if let i = model.tvs.firstIndex(where: { $0.isAppleTV && !$0.needsPairing }) ?? model.tvs.firstIndex(where: \.isAppleTV) {
            model.tvIndex = i
            model.groupSelected = false
            model.pairListOpen = model.tvs[i].needsPairing
        }
        model.step = .tvs
        model.activity = .failed(error.message)
    case "armed": model.powerArmed = tv.id
    case "starting": starting("Starting Bloomberg TV…")
    case "installing": starting("Installing Bloomberg if needed…")
    case "started":
        starting("")
        model.activity = .idle
        model.nowPlaying?.status = "playing"
        model.nowPlaying?.live = true
        model.ack = "Bloomberg TV is on"
    case "fallback":
        // `tv b` answered {"via":"app","fallback":true}: AirPlay failed, the app took over.
        starting("")
        model.activity = .idle
        model.nowPlaying = NowPlaying(session: model.nowPlaying!.session, status: "playing", live: true, switchedToApp: true)
        model.nowPlaying?.session.via = "app"
        model.nowPlaying?.session.feed = Feed.plus.rawValue
        model.ack = "Bloomberg TV is on, on the Roku app"
    case "ack":
        model.ack = "Volume up"
        model.flash = .volumeUp
    case "volume", "volume-moving", "muted":
        backend.answersAudio = false
        model.setAudio(Audio(volume: 19, muted: state == "muted"), for: tv.id)
        if state == "volume-moving" {
            model.volumeTarget = 24
            model.flash = .volumeUp
        }
    case "hidden":
        // The Hidden group highlighted, closed.
        guard !model.hiddenIndices.isEmpty else { fail("--state hidden needs a hidden TV in the fixture") }
        model.tvIndex = PickerModel.noTV
        model.groupSelected = false
        model.hiddenSelected = true
    case "hidden-open":
        // The Hidden group open, its first TV highlighted.
        guard let first = model.hiddenIndices.first else { fail("--state hidden-open needs a hidden TV in the fixture") }
        model.hiddenListOpen = true
        model.tvIndex = first
        model.groupSelected = false
        model.hiddenSelected = false
    case "group":
        model.groupSelected = true
    case "expanded":
        model.pairListOpen = true
        if let first = model.pairIndices.first {
            model.tvIndex = first
            model.groupSelected = false
        }
    case "pairing", "pairing-typing", "pairing-bad", "pairing-renewing", "pairing-asking", "pairing-failed",
         "pairing-checking", "pairing-airplay", "pairing-second", "pairing-second-bad":
        // pairing-airplay: a Roku's AirPlay (A), the highlighted one if it can, else the first.
        let roku = state == "pairing-airplay"
        let index = roku ? (model.tv?.airplayToPair == true ? model.tvIndex : model.tvs.firstIndex { $0.airplayToPair })
            : model.pairIndices.first
        guard let target = index.map({ model.tvs[$0] }) else {
            fail(roku ? "no Roku with AirPlay to pair in the fixture" : "no TV to pair in the fixture")
        }
        var pairing = Pairing(tv: target, rokuAirPlay: roku)
        pairing.phase = .ready
        if target.isAppleTV { pairing.stage = target.needsPairing ? "companion" : "airplay" }
        switch state {
        case "pairing-second", "pairing-second-bad":
            // An Apple TV took its first PIN; the second (its AirPlay) is on screen.
            guard target.isAppleTV else { fail("--state \(state) needs an Apple TV to pair") }
            pairing.stage = "airplay"
            pairing.second = true
            // -bad: the second PIN missed; a new AirPlay PIN is on the TV.
            if state == "pairing-second-bad" { pairing.renewed = true; pairing.misses = 1 }
        case "pairing-typing": pairing.pin = "12"
        case "pairing-bad":
            // A Fire TV takes a retype; over AirPlay (and an Apple TV) a new PIN is up.
            pairing.misses = 1
            if pairing.missEndsAttempt { pairing.renewed = true } else { pairing.wrong = true }
        case "pairing-renewing":
            // A wrong PIN over AirPlay; the new one is still being asked for.
            guard pairing.missEndsAttempt else { fail("--state pairing-renewing needs an AirPlay or Apple TV pairing") }
            pairing.misses = 1
            pairing.renewed = true
            pairing.phase = .asking
        case "pairing-asking": pairing.phase = .asking
        case "pairing-checking": pairing.pin = "1234"; pairing.phase = .checking
        case "pairing-failed": pairing.phase = .failed("\(target.name) didn’t answer. Is it on, and on this Wi-Fi?")
        default: break
        }
        model.pairing = pairing
        model.step = .pairing
    default: fail("unknown --state \(state)")
    }

    let size = Metrics.size(model)
    let window = PickerController.makeWindow(size: size)
    if let name = option("--appearance") {
        window.appearance = NSAppearance(named: name == "dark" ? .darkAqua : .aqua)
    }
    window.contentView = PickerController.root(model: model, size: size, asKey: true)
    window.layoutIfNeeded()
    RunLoop.main.run(until: Date().addingTimeInterval(0.35))
    // As the window does (relayout): sized again for what came in meanwhile (a level read).
    let settled = Metrics.size(model)
    if settled != size {
        window.setContentSize(settled)
        window.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.15))
    }
    write(window, to: URL(fileURLWithPath: (out as NSString).expandingTildeInPath))
    exit(0)
}

private func write(_ window: NSWindow, to file: URL) {
    guard let view = window.contentView?.superview else { exit(1) }
    let size = view.bounds.size
    guard let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(size.width * 2),
                                     pixelsHigh: Int(size.height * 2), bitsPerSample: 8, samplesPerPixel: 4,
                                     hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
                                     bytesPerRow: 0, bitsPerPixel: 0) else { exit(1) }
    rep.size = size
    view.cacheDisplay(in: view.bounds, to: rep)
    guard let png = rep.representation(using: .png, properties: [:]) else { exit(1) }
    do { try png.write(to: file) } catch {
        FileHandle.standardError.write(Data("render: \(error.localizedDescription)\n".utf8))
        exit(1)
    }
}
