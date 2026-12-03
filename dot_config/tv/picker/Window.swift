// The window: floating, centred on the display under the pointer, keys routed to
// the model. Same chrome as the seasnet-vpn card. The app stays resident: closing
// hides the window, SIGUSR1 (or opening the app again) toggles it, and nothing slow
// happens between the toggle and the first frame.
import Cocoa
import Combine
import Network
import SwiftUI

let windowTitle = "TV Picker"

final class PickerWindow: NSWindow {
    /// The latency bench draws far off screen; nothing may pull it back on.
    var unconstrained = false
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect {
        unconstrained ? frameRect : super.constrainFrameRect(frameRect, to: screen)
    }
}

/// The display being worked on, found by the pointer.
func workingArea() -> NSRect? {
    let pointer = NSEvent.mouseLocation
    return (NSScreen.screens.first { NSMouseInRect(pointer, $0.frame, false) } ?? NSScreen.main)?.visibleFrame
}

/// `activate(ignoringOtherApps:)` is deprecated, yet it is still what reliably takes
/// the keys from whatever app was in front when the hotkey ran.
private protocol LegacyActivation { func activate(ignoringOtherApps flag: Bool) }
extension NSApplication: LegacyActivation {}

protocol HostingSizing: AnyObject { var sizingOptions: NSHostingSizingOptions { get set } }
extension NSHostingView: HostingSizing {}

/// Appends to ~/.local/state/tv/picker.log while TV_PICKER_TRACE is set or
/// ~/.local/state/tv/picker.trace exists (checked per line: it can be turned on live).
func trace(_ message: @autoclosure () -> String) {
    let state = NSHomeDirectory() + "/.local/state/tv"
    guard ProcessInfo.processInfo.environment["TV_PICKER_TRACE"] != nil
            || FileManager.default.fileExists(atPath: state + "/picker.trace") else { return }
    let line = Data("[\(String(format: "%.3f", Date().timeIntervalSince1970))] \(message())\n".utf8)
    try? FileManager.default.createDirectory(atPath: state, withIntermediateDirectories: true)
    let path = state + "/picker.log"
    if !FileManager.default.fileExists(atPath: path) { FileManager.default.createFile(atPath: path, contents: nil) }
    guard let log = FileHandle(forWritingAtPath: path) else { return }
    log.seekToEndOfFile()
    log.write(line)
    try? log.close()
}

final class PickerController: NSObject, NSWindowDelegate {
    let model: PickerModel
    let window: PickerWindow
    /// Offscreen, invisible and never activated: for measuring show latency only.
    let bench: Bool
    private(set) var shown = false
    private var monitor: Any?
    private var watch: AnyCancellable?
    /// The size the window was last given (Metrics.size): a screen's, and on Now playing
    /// its hint bar's lines.
    private var layout: NSSize
    let launched = Date()
    /// Called with the moment a show has drawn its first frame (the bench reads it).
    var onShown: (UInt64) -> Void = { _ in }

    init(model: PickerModel, bench: Bool = false) {
        self.model = model
        self.bench = bench
        layout = Metrics.size(model)
        window = PickerController.makeWindow(size: layout, bench: bench)
        super.init()
        window.contentView = PickerController.root(model: model, size: layout)
        window.delegate = self
        model.onSettled = { [weak self] in
            DispatchQueue.main.async { self?.restartIfPending() }
        }
        // Each screen (and Now playing's bar lines) has its height; grow or shrink
        // downward so the heading stays put.
        watch = model.objectWillChange.sink { [weak self] _ in
            DispatchQueue.main.async { self?.relayout() }
        }
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .keyUp]) { [weak self] event in
            guard let self else { return event }
            if event.type == .keyUp {  // Letting go of a held volume arrow ends the hold.
                if event.keyCode == 125 || event.keyCode == 126 { self.model.endHold() }
                return event
            }
            guard self.shown, event.window === self.window || event.window == nil else { return event }
            return self.handle(event) ? nil : event
        }
    }

    static func makeWindow(size: NSSize, bench: Bool = false) -> PickerWindow {
        let style: NSWindow.StyleMask = bench ? [.borderless] : [.titled, .closable, .fullSizeContentView]
        let window = PickerWindow(contentRect: NSRect(origin: .zero, size: size),
                                  styleMask: style, backing: .buffered, defer: false)
        window.title = windowTitle
        window.identifier = NSUserInterfaceItemIdentifier("tv-picker")
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.titlebarSeparatorStyle = .none
        for button in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] {
            window.standardWindowButton(button)?.isHidden = true
        }
        // Locked where it opens: no dragging by the background or the (hidden) title bar.
        window.isMovable = false
        window.isMovableByWindowBackground = false
        window.isReleasedWhenClosed = false
        window.isRestorable = false
        window.hidesOnDeactivate = false
        window.level = .floating
        window.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        window.tabbingMode = .disallowed
        window.animationBehavior = .none  // Instant: no scale-in, no fade-out.
        if bench {
            window.unconstrained = true
            window.ignoresMouseEvents = true
            window.alphaValue = 0
        }
        return window
    }

    static func root(model: PickerModel, size: NSSize, asKey: Bool = false) -> NSView {
        let frame = NSRect(origin: .zero, size: size)
        let material = NSVisualEffectView(frame: frame)
        material.material = .popover
        material.blendingMode = .behindWindow
        material.state = .active
        material.autoresizingMask = [.width, .height]
        let card = Card(model: model)
        let chrome: NSView & HostingSizing = asKey  // Renders have no key window to take it from.
            ? NSHostingView(rootView: card.environment(\.controlActiveState, .key)) : NSHostingView(rootView: card)
        chrome.sizingOptions = []
        chrome.frame = frame
        chrome.autoresizingMask = [.width, .height]
        material.addSubview(chrome)
        return material
    }

    // MARK: Showing and hiding

    func toggle() { shown ? hide() : show() }

    /// Draws what is already known, then fronts it and takes the keys; every refresh
    /// starts only after that.
    func show() {
        guard !shown else { return }
        shown = true
        trace("show: begin")
        model.prepareForShow()
        layout = Metrics.size(model)
        let size = layout
        var frame = NSRect(origin: .zero, size: size)
        if bench {
            frame.origin = NSPoint(x: -30000, y: -30000)
        } else if let area = workingArea() {
            // A little above centre, where alerts sit; never off the bottom.
            frame.origin = NSPoint(x: (area.midX - size.width / 2).rounded(),
                                   y: max(area.minY, (area.midY - size.height / 2 + area.height * 0.06).rounded()))
            if frame.maxY > area.maxY { frame.origin.y = max(area.minY, area.maxY - size.height) }
        }
        if !bench, NSApp.isHidden { NSApp.unhideWithoutActivation() }  // hide() hid the app.
        place(frame, display: false)
        window.contentView?.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        let token = model.showToken
        if bench {
            window.orderFrontRegardless()
        } else {
            window.alphaValue = 1
            window.orderFrontRegardless()
            takeKeys()
        }
        onShown(DispatchTime.now().uptimeNanoseconds)
        trace("show: fronted")
        DispatchQueue.main.async { [weak self] in self?.model.refreshOnShow(token: token) }
        guard !bench else { return }
        // Did it really get the keys? Logged, and if not after 150 ms, asked once more.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
            guard let self, self.shown, self.model.showToken == token else { return }
            trace("show +100ms: active=\(NSApp.isActive) key=\(self.window.isKeyWindow)")
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) { [weak self] in
            guard let self, self.shown, self.model.showToken == token, !self.window.isKeyWindow else { return }
            trace("show +150ms: not key; activating again")
            self.takeKeys()
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
                guard let self, self.shown else { return }
                trace("show retry +100ms: active=\(NSApp.isActive) key=\(self.window.isKeyWindow)")
            }
        }
    }

    private func takeKeys() {
        NSApp.activate()
        (NSApp as LegacyActivation).activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
    }

    /// Off screen in this very call. Hands the keys back to whatever was in front, and
    /// always hides the app: an activation still on its way (a show then a hide within
    /// milliseconds) must not leave it active with no window, swallowing keystrokes.
    func hide() {
        guard shown else { return }
        shown = false
        window.orderOut(nil)
        model.didHide()
        if !bench { NSApp.hide(nil) }
        trace("hide")
        restartIfPending()
    }

    /// build.py left ~/.local/state/tv/picker.restart because a launch was out when it
    /// rebuilt: once hidden and idle, exit non-zero so launchd starts the new binary.
    func restartIfPending() {
        guard !bench, !shown, !model.starting else { return }
        let flag = NSHomeDirectory() + "/.local/state/tv/picker.restart"
        guard FileManager.default.fileExists(atPath: flag) else { return }
        try? FileManager.default.removeItem(atPath: flag)
        trace("restarting for a new build")
        exit(75)
    }

    private func relayout() {
        let size = Metrics.size(model)
        guard size != layout else { return }
        layout = size
        guard shown else { return }  // A hidden window is sized when it is next shown.
        let old = window.frame
        var frame = NSRect(x: old.minX, y: old.maxY - size.height, width: size.width, height: size.height)
        if !bench, let area = window.screen?.visibleFrame, frame.minY < area.minY {
            frame.origin.y = area.minY  // Keep it on screen on a short display.
        }
        place(frame, display: true, animate: !bench && !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion)
    }

    /// Where the picker last put itself; anything else moving it is undone.
    private var placed: NSRect?
    private var placing = false

    private func place(_ frame: NSRect, display: Bool, animate: Bool = false) {
        placed = frame
        placing = true
        window.setFrame(frame, display: display, animate: animate)  // Returns once an animation is done.
        placing = false
    }

    /// The window is locked: a move from outside (a window manager's mouse drag, a
    /// script) springs back.
    func windowDidMove(_ notification: Notification) {
        guard !placing, !bench, shown, let placed, window.frame.origin != placed.origin else { return }
        window.setFrameOrigin(placed.origin)
    }

    // MARK: Keys

    /// The key as KeyTable names it: "a", "↩", "space", "esc", "⇧tab", "⌃n", "⌘↑", "⌘⇧h"…
    /// (Shift only counts with ⌘ and for ⇧Tab; Option is ignored.)
    static func token(_ event: NSEvent) -> String {
        let flags = event.modifierFlags.intersection([.command, .shift, .control])
        let base: String
        switch event.keyCode {
        case 36, 76: base = "↩"
        case 53: base = "esc"
        case 51: base = "⌫"
        case 48: base = "tab"
        case 49: base = "space"
        case 123: base = "←"
        case 124: base = "→"
        case 125: base = "↓"
        case 126: base = "↑"
        default: base = (event.charactersIgnoringModifiers ?? "").lowercased()
        }
        // Shift counts with ⌘ only for ⇧⌘H (Home): ⌘⇧↑ and Hyper+↑ are still ⌘↑.
        if flags.contains(.command) { return "⌘" + (flags.contains(.shift) && base == "h" ? "⇧" : "") + base }
        if flags.contains(.control) { return "⌃" + base }
        if base == "tab", flags.contains(.shift) { return "⇧tab" }
        return base
    }

    /// Every chord the picker answers to on some screen; on a screen where one does
    /// nothing it is swallowed rather than beeping.
    static let quietChords: Set<String> = Set([Step.tvs, .playing, .pairing].flatMap { KeyTable.tokens($0) }
        .filter { $0.hasPrefix("⌘") || $0.hasPrefix("⌃") })

    /// True when the key was ours. Only keys KeyTable lists for the screen act (so each
    /// one has a hint, or is an alias of one); the rest are swallowed, except ⌘ and ⌃
    /// chords, which go on to the menu (⌘W, ⌘Q). The cases below are checked
    /// against KeyTable by the model tests (between the `keys:` markers): keep every
    /// token a literal.
    private func handle(_ event: NSEvent) -> Bool {
        var token = PickerController.token(event)
        let code = event.keyCode
        let once = !event.isARepeat
        let chord = token.hasPrefix("⌘") || token.hasPrefix("⌃")

        // A PIN digit as typed (Caps Lock, AZERTY's shifted number row).
        if model.step == .pairing, !chord, let typed = event.characters, typed.count == 1,
           let digit = typed.first, digit.isASCII, digit.isNumber {
            token = typed
        }
        if token == "↩", event.isARepeat { return true }  // A held Return acts once.
        guard KeyTable.handles(token, on: model.step) else {
            // The picker's chords that do nothing on this screen are kept quiet (no beep);
            // other chords (⌘W, ⌘Q…) go on to the menu.
            return !chord || PickerController.quietChords.contains(token)
        }

        switch model.step {
        case .pairing:
            // keys: pairing
            switch token {
            case "0", "1", "2", "3", "4", "5", "6", "7", "8", "9": model.typePIN(Character(token))
            case "↩": model.submitPIN()
            case "⌫": model.deletePIN()
            case "r", "⌘r": model.requestPIN()
            case "esc", "←", "⌘←", "⌘[": model.cancelPairing()
            default: break
            }
            // keys: end
        case .playing:
            // keys: playing
            switch token {
            case "↑", "⌘↑": if once { model.startHold(.volumeUp, key: code) }  // Repeats come from the hold.
            case "↓", "⌘↓": if once { model.startHold(.volumeDown, key: code) }
            case "space", "⌘p": if once { model.press(.play) }
            case "m", "⌘m": if once { model.press(.mute) }
            case "p": if once { model.press(.power) }
            case "⌘⌫": if once { model.requestPowerOff() }
            case "⌘⇧h": if once { model.press(.home) }
            case "a": if once { model.airPlayKey() }  // The other source: AirPlay ↔ the Roku app.
            case "v": if once { model.feedKey() }  // The other feed: BTV+ ↔ full screen.
            case "←", "⌘←", "⌘[": model.back()
            case "⌘r": model.retry()
            case "esc": hide()
            default: break
            }
            // keys: end
        case .tvs:
            // keys: tvs
            switch token {
            case "↩", "→", "l": model.advance()
            case "↓", "j", "⌃n": model.move(.down)
            case "↑", "k", "⌃p": model.move(.up)
            case "tab": model.move(.next)
            case "⇧tab": model.move(.previous)
            case "1", "2", "3", "4", "5", "6", "7", "8", "9": model.pick(Int(token)!)
            case "a": if once { model.airPlayKey() }  // Bloomberg over a Roku's AirPlay.
            case "v": if once { model.feedKey() }  // Full screen (over AirPlay).
            case "p": if once { model.press(.power) }
            case "f": if once { model.toggleFavorite() }
            case "h": if once { model.toggleHidden() }
            case "r", "⌘r": model.retry()
            case "⌘↑": if once { model.startHold(.volumeUp, key: code) }
            case "⌘↓": if once { model.startHold(.volumeDown, key: code) }
            case "⌘m": if once { model.press(.mute) }
            case "⌘p": if once { model.press(.play) }
            case "⌘⇧h": if once { model.press(.home) }
            case "⌘⌫": if once { model.requestPowerOff() }
            case "esc": hide()
            default: break
            }
            // keys: end
        }
        return true
    }

    // MARK: Window delegate

    /// Clicking anywhere else hides it, like a popover.
    func windowDidResignKey(_ notification: Notification) {
        guard shown, !bench else { return }
        hide()
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        hide()
        return false
    }
}

final class PickerDelegate: NSObject, NSApplicationDelegate {
    let controller: PickerController
    let showAtLaunch: Bool
    init(_ controller: PickerController, showAtLaunch: Bool) {
        self.controller = controller
        self.showAtLaunch = showAtLaunch
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = PickerDelegate.menu()
        guard showAtLaunch else { return }
        // Opened cold: show once the cached session has landed (about 60 ms), so the
        // first frame is the right card, but never wait long for it.
        var shown = false
        let showOnce = { [controller] in
            guard !shown else { return }
            shown = true
            controller.show()
        }
        controller.model.onBooted = showOnce
        if controller.model.booted { showOnce() }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.8, execute: showOnce)
    }

    /// Opened again (`open -a`, `tv picker`): toggles, like SIGUSR1. A press arriving
    /// within a second of starting is the same press twice, not a close.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if Date().timeIntervalSince(controller.launched) > 1 || !controller.shown { controller.toggle() }
        return false
    }

    func applicationDidResignActive(_ notification: Notification) {
        if controller.shown, !controller.bench { controller.hide() }
    }

    /// A late activation from a show that has since been hidden: give the keys back.
    func applicationDidBecomeActive(_ notification: Notification) {
        guard !controller.shown, !controller.bench else { return }
        trace("became active while hidden; hiding the app")
        NSApp.hide(nil)
    }

    @objc func closePicker(_ sender: Any?) { controller.hide() }

    /// An accessory app shows no menu bar, but these key equivalents still work. ⌘Q
    /// only hides: the app is meant to stay running.
    static func menu() -> NSMenu {
        let main = NSMenu(), item = NSMenuItem(), menu = NSMenu(title: windowTitle)
        menu.addItem(withTitle: "Close", action: #selector(PickerDelegate.closePicker(_:)), keyEquivalent: "w")
        menu.addItem(withTitle: "Hide", action: #selector(PickerDelegate.closePicker(_:)), keyEquivalent: "q")
        item.submenu = menu
        main.addItem(item)
        return main
    }
}

/// Watches for a different network (another gateway or interface) and tells the
/// model, which then starts over from the cached session.
final class NetworkWatch {
    private let monitor = NWPathMonitor()
    private var signature: String?
    private var pending: DispatchWorkItem?

    func start(_ changed: @escaping () -> Void) {
        monitor.pathUpdateHandler = { [weak self] path in
            let interfaces = path.availableInterfaces.filter { $0.type == .wifi || $0.type == .wiredEthernet }.map(\.name)
            let signature = "\(path.status) \(interfaces.sorted()) \(path.gateways.map { "\($0)" }.sorted())"
            DispatchQueue.main.async {
                guard let self else { return }
                defer { self.signature = signature }
                guard let old = self.signature, old != signature else { return }
                // Joining a network takes a few updates; act once it settles.
                self.pending?.cancel()
                let work = DispatchWorkItem(block: changed)
                self.pending = work
                DispatchQueue.main.asyncAfter(deadline: .now() + 2, execute: work)
            }
        }
        monitor.start(queue: DispatchQueue(label: "tv-picker.network", qos: .utility))
    }
}

/// NSApplication holds its delegate weakly; the rest must outlive `run`.
private var appDelegate: NSApplicationDelegate?
private var toggleSignal: DispatchSourceSignal?
private var networkWatch: NetworkWatch?
private var sleepWatcher: SleepWatcher?

/// A second copy toggles the running one and leaves; a second resident copy just leaves.
func handOffToRunningCopy(resident: Bool) {
    let me = ProcessInfo.processInfo.processIdentifier
    guard let id = Bundle.main.bundleIdentifier else { return }
    let others = NSRunningApplication.runningApplications(withBundleIdentifier: id).filter { $0.processIdentifier != me }
    guard let other = others.first else { return }
    if !resident { kill(other.processIdentifier, SIGUSR1) }
    exit(0)
}

/// `resident`: start hidden (the LaunchAgent). Otherwise (opened by hand or `tv picker`
/// with no copy running) show once warm. Either way the app then stays up.
func runPicker(backend: Backend, resident: Bool) -> Never {
    signal(SIGPIPE, SIG_IGN)
    Busy.clear()  // Whatever a previous run left: no launch of ours is out yet.
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    let model = PickerModel(backend: backend)
    let controller = PickerController(model: model)

    // SIGUSR1 is already ignored (main.swift's first line); from here it toggles,
    // before anything slow. Signals that arrive together coalesce into one event:
    // an odd count toggles once, an even count cancels out.
    let source = DispatchSource.makeSignalSource(signal: SIGUSR1, queue: .main)
    source.setEventHandler {
        let count = source.data
        trace("SIGUSR1 x\(count)")
        if count % 2 == 1 { controller.toggle() }
    }
    source.resume()
    toggleSignal = source

    let delegate = PickerDelegate(controller, showAtLaunch: !resident)
    appDelegate = delegate
    app.delegate = delegate

    // The cached session is a Python call: read it off the main thread, boot with it.
    DispatchQueue.global(qos: .userInteractive).async {
        let cached = backend.cachedSession()
        DispatchQueue.main.async { model.boot(cached: cached) }
    }

    let watch = NetworkWatch()
    watch.start { [weak model] in
        trace("network changed")
        model?.networkChanged()
    }
    networkWatch = watch

    // The Mac going to sleep would end an AirPlay cast on a Roku: hand it to the Roku
    // app first. Only here, in the running app (never --render, --bench-show or tests).
    let sleeper = SleepWatcher(model: model)
    sleeper.start()
    sleepWatcher = sleeper

    app.run()
    exit(70)
}

// MARK: - Latency bench

/// --bench-show N: the real show path, N times, with the window borderless, invisible
/// and far off screen and the app never activated (nothing appears, focus stays put).
/// Each round sends SIGUSR1 from another thread and times signal → first frame fronted.
func runBench(backend: Backend, rounds: Int) -> Never {
    signal(SIGPIPE, SIG_IGN)
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    let model = PickerModel(backend: backend)
    let started = DispatchTime.now().uptimeNanoseconds
    model.boot(cached: backend.cachedSession())
    print(String(format: "boot (cached session read): %.1f ms", Double(DispatchTime.now().uptimeNanoseconds - started) / 1e6))
    let controller = PickerController(model: model, bench: true)

    signal(SIGUSR1, SIG_IGN)
    let source = DispatchSource.makeSignalSource(signal: SIGUSR1, queue: .main)
    source.setEventHandler { controller.toggle() }
    source.resume()
    toggleSignal = source

    let lock = NSLock()
    var sentAt: UInt64 = 0
    var samples: [Double] = []
    controller.onShown = { now in
        lock.lock()
        samples.append(Double(now - sentAt) / 1e6)
        lock.unlock()
    }

    func round(_ i: Int) {
        guard i < rounds else {
            let sorted = samples.sorted()
            print(String(format: "show latency over %d shows: first %.2f ms, median %.2f ms, max %.2f ms",
                         sorted.count, samples.first ?? 0, sorted.isEmpty ? 0 : sorted[sorted.count / 2], sorted.last ?? 0))
            exit(0)
        }
        DispatchQueue.global().async {
            lock.lock()
            sentAt = DispatchTime.now().uptimeNanoseconds
            lock.unlock()
            kill(getpid(), SIGUSR1)
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) {
            print(String(format: "show %d: %.2f ms (%@)", i + 1, samples.last ?? -1, "\(model.step)"))
            controller.hide()
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { round(i + 1) }
        }
    }
    // Let the prewarm (session check, discovery) land first, as it would after login.
    DispatchQueue.main.asyncAfter(deadline: .now() + 4) { round(0) }
    app.run()
    exit(70)
}
