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
    let step: Step = option("--step") == "2" ? .apps : .tvs
    let state = option("--state") ?? "ready"
    let model = PickerModel(backend: backend)

    let found: Discovery
    switch backend.load("discover.json") as Result<Discovery, BackendError> {
    case .success(let value): found = value
    case .failure(let error): fail(error.message)
    }

    func loadApps(_ tv: TV) {
        switch backend.appsNow(tv: tv.id) {
        case .success(let list):
            model.lists[tv.id] = .loaded(list)
            model.loadIcons(list, host: nil)  // Cache only: a render never talks to a TV.
        case .failure(let error): model.lists[tv.id] = .failed(error.message)
        }
    }

    model.prepareForShow()
    model.pins = backend.pinsNow()
    model.loadThumbsNow(model.pins)
    if let name = option("--session") {
        // As a show would go: the cached session first, then the TV's answer.
        let reply: Result<SessionReply, BackendError> = backend.load("session-\(name).json")
        guard case .success(let live) = reply else { fail("no fixtures/session-\(name).json") }
        let session = live.session ?? live.endedSession
        guard let session else { fail("session-\(name).json has no session") }
        model.adopt(session, network: live.network)
        model.discovered(found)
        if let tv = model.tv { loadApps(tv) }
        model.selectDefault()
        if state != "cached" { model.apply(live) }
        if model.step == .apps, let tv = model.tv { loadApps(tv) }
        if option("--focus") == "apps" { model.focusApps() }
    } else {
        model.discovered(found)
        if let select = option("--select").flatMap(Int.init), found.tvs.indices.contains(select - 1) { model.tvIndex = select - 1 }
        guard let tv = model.tv else { fail("the fixture has no TVs") }
        if step == .apps {
            model.step = .apps
            loadApps(tv)
            model.filter = option("--filter") ?? ""
            model.selectDefault()
            if let app = option("--app").flatMap(Int.init) { model.appIndex = app - 1 }
        }
    }
    guard let tv = model.tv else { fail("no TV") }

    // Searching: every source's fixture answer at once, except those named --pending.
    if let query = option("--search") {
        model.filter = query
        model.focusApps()
        model.searchQuery = query
        let pending = Set((option("--pending") ?? "").split(separator: ",").map(String.init))
        for source in PickerModel.searchSources {
            if pending.contains(source) { model.search[source] = .loading; continue }
            let slug = query.lowercased().map { $0.isLetter || $0.isNumber ? String($0) : "-" }.joined()
            if case .success(var result) = backend.load("search-\(slug).json") as Result<SearchResult, BackendError> {
                result.sections = result.sections.filter { $0.id == source }
                model.search[source] = .loaded(result)
                model.loadThumbsNow(result.sections.flatMap(\.items))
            } else {
                model.search[source] = .loaded(SearchResult(query: query, sections: []))
            }
        }
        model.appIndex = option("--row").flatMap(Int.init).map { $0 - 1 } ?? 0
        if option("--chooser") != nil, case .item(let item, let source)? = model.selectedRow {
            model.chooser = Chooser(item: item, sourceApp: source, index: Int(option("--chooser")!) ?? 0)
        }
    }

    // An app page: --page <app id>, from fixtures/browse-<name>.json; --page-query filters.
    if let app = option("--page") {
        model.step = .apps
        if model.lists[tv.id]?.value == nil { loadApps(tv) }
        let item = model.list?.value?.apps.first { $0.id == app } ?? AppItem(id: app, name: app, kind: "app", browse: true)
        model.openPage(item)
        let name = "browse-\(FixtureBackend.pages[app] ?? app).json"
        switch backend.load(name) as Result<BrowsePage, BackendError> {
        case .success(let content):
            model.page?.content = .loaded(content)
            model.loadThumbsNow(content.sections.flatMap(\.items))
        case .failure(let error):
            model.page?.content = state == "page-loading" ? .loading : .failed(error.message)
        }
        if state == "page-loading" { model.page?.content = .loading }
        if let query = option("--page-query") {
            model.page?.query = query
            let found = (model.page?.content.value?.sections ?? []).flatMap(\.items)
                .filter { ($0.title + " " + ($0.subtitle ?? "")).localizedCaseInsensitiveContains(query) }
            model.page?.results = .loaded(BrowsePage(app: nil, sections: found.isEmpty ? [] :
                                                         [BrowseSection(id: "results", title: "Results", items: found)]))
        }
        model.page?.index = option("--cell").flatMap(Int.init).map { $0 - 1 } ?? ((model.page?.cells.isEmpty ?? true) ? -1 : 0)
        if option("--chooser") != nil, let selected = model.page?.selected {
            model.chooser = Chooser(item: selected, sourceApp: app, index: Int(option("--chooser")!) ?? 0)
        }
    }

    switch state {
    case "ready", "cached": break
    case "loading":
        if model.step == .tvs { model.discovery = .loading } else { model.lists[tv.id] = .loading }
    case "empty":
        var none = found
        none.tvs = []
        model.discovery = .loaded(none)
    case "apps-failed":
        model.lists[tv.id] = .failed("The TV at \(tv.host ?? "?") didn’t answer (timed out after 5 s).")
    case "error":
        model.activity = .failed("Beta Theta TV refused the launch (HTTP 503). Is it still updating?")
    case "working":
        let app = model.selectedApp
        model.activity = .working(entry: app?.id ?? "", label: "Starting \(app?.name ?? "")…")
    case "ack":
        model.ack = "Volume up"
        model.flash = .volumeUp
    case "armed":
        model.powerArmed = tv.id
    case "off":
        model.markTV(tv.id, power: "DisplayOff")
        model.nowPlaying = nil
        model.ack = "\(tv.name) turned off"
    case "done":
        let app = model.selectedApp ?? AppItem(id: "54000", name: "Bloomberg", kind: "app")
        model.activity = .done(title: app.name, detail: "on \(tv.name)", app: app)
    case "done-item":
        guard let item = model.page?.selected else { fail("done-item needs --page") }
        model.activity = .done(title: item.title, detail: "YouTube · on \(tv.name)",
                               app: AppItem(id: "837", name: "YouTube", kind: "app"), thumb: item.thumb)
    case "pinned":
        model.ack = "Pinned Bloomberg Business News Live"
    case "page-loading", "page-failed": break
    default: fail("unknown --state \(state)")
    }

    let window = PickerController.makeWindow(layout: model.layout)
    if let name = option("--appearance") {
        window.appearance = NSAppearance(named: name == "dark" ? .darkAqua : .aqua)
    }
    window.contentView = PickerController.root(model: model, layout: model.layout, asKey: true)
    write(window, to: URL(fileURLWithPath: (out as NSString).expandingTildeInPath))
    exit(0)
}

private func write(_ window: NSWindow, to file: URL) {
    window.layoutIfNeeded()
    RunLoop.main.run(until: Date().addingTimeInterval(0.35))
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
