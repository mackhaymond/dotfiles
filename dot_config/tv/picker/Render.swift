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
    model.discovery = .loaded(found)
    model.tvIndex = found.tvs.firstIndex { $0.id == found.defaultID } ?? 0
    if let select = option("--select").flatMap(Int.init), found.tvs.indices.contains(select - 1) { model.tvIndex = select - 1 }
    guard let tv = model.tv else { fail("the fixture has no TVs") }

    if step == .apps {
        model.step = .apps
        switch backend.appsNow(tv: tv.id) {
        case .success(let list):
            model.lists[tv.id] = .loaded(list)
            model.loadIcons(list, host: nil)  // Cache only: a render never talks to a TV.
        case .failure(let error): model.lists[tv.id] = .failed(error.message)
        }
        model.filter = option("--filter") ?? ""
        model.selectDefault()
        if let app = option("--app").flatMap(Int.init) { model.appIndex = app - 1 }
    }

    switch state {
    case "ready": break
    case "loading":
        if step == .tvs { model.discovery = .loading } else { model.lists[tv.id] = .loading }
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
        model.activity = .working(entry: app?.id ?? "power", label: "Starting \(app?.name ?? "")…")
    case "ack":
        model.ack = "Volume up"
        model.flash = .volumeUp
    case "done":
        let app = model.selectedApp ?? AppItem(id: "54000", name: "Bloomberg", kind: "app")
        model.activity = .done(title: app.name, detail: "on \(tv.name)", app: app)
    case "off":
        model.activity = .done(title: "\(tv.name) turned off", detail: "", app: nil)
    default: fail("unknown --state \(state)")
    }

    let window = PickerController.makeWindow(step: step)
    if let name = option("--appearance") {
        window.appearance = NSAppearance(named: name == "dark" ? .darkAqua : .aqua)
    }
    window.contentView = PickerController.root(model: model, step: step, asKey: true)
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
