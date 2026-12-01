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
    private var layout: Layout
    let launched = Date()
    /// Called with the moment a show has drawn its first frame (the bench reads it).
    var onShown: (UInt64) -> Void = { _ in }

    init(model: PickerModel, bench: Bool = false) {
        self.model = model
        self.bench = bench
        layout = model.layout
        window = PickerController.makeWindow(layout: layout, bench: bench)
        super.init()
        window.contentView = PickerController.root(model: model, layout: layout)
        window.delegate = self
        model.finish = { [weak self] in self?.hide() }
        model.onSettled = { [weak self] in
            DispatchQueue.main.async { self?.restartIfPending() }
        }
        // Step 2 is the taller card; grow downward so the heading stays put.
        watch = model.objectWillChange.sink { [weak self] _ in
            DispatchQueue.main.async { self?.relayout() }
        }
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self, self.shown, event.window === self.window || event.window == nil else { return event }
            return self.handle(event) ? nil : event
        }
    }

    static func makeWindow(layout: Layout, bench: Bool = false) -> PickerWindow {
        let style: NSWindow.StyleMask = bench ? [.borderless] : [.titled, .closable, .fullSizeContentView]
        let window = PickerWindow(contentRect: NSRect(origin: .zero, size: Metrics.size(layout)),
                                  styleMask: style, backing: .buffered, defer: false)
        window.title = windowTitle
        window.identifier = NSUserInterfaceItemIdentifier("tv-picker")
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.titlebarSeparatorStyle = .none
        for button in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] {
            window.standardWindowButton(button)?.isHidden = true
        }
        window.isMovableByWindowBackground = true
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

    static func root(model: PickerModel, layout: Layout, asKey: Bool = false) -> NSView {
        let frame = NSRect(origin: .zero, size: Metrics.size(layout))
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
        layout = model.layout
        let size = Metrics.size(layout)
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
        window.setFrame(frame, display: false)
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
        guard !bench, !shown, !model.launching else { return }
        let flag = NSHomeDirectory() + "/.local/state/tv/picker.restart"
        guard FileManager.default.fileExists(atPath: flag) else { return }
        try? FileManager.default.removeItem(atPath: flag)
        trace("restarting for a new build")
        exit(75)
    }

    private func relayout() {
        guard model.layout != layout else { return }
        layout = model.layout
        guard shown else { return }  // A hidden window is sized when it is next shown.
        let old = window.frame, size = Metrics.size(layout)
        var frame = NSRect(x: old.minX, y: old.maxY - size.height, width: size.width, height: size.height)
        if !bench, let area = window.screen?.visibleFrame, frame.minY < area.minY {
            frame.origin.y = area.minY  // Keep it on screen on a short display.
        }
        window.setFrame(frame, display: true, animate: !bench && !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion)
    }

    // MARK: Keys

    /// True when the key was ours.
    private func handle(_ event: NSEvent) -> Bool {
        let flags = event.modifierFlags.intersection([.command, .shift, .option, .control])
        let code = event.keyCode
        let characters = event.charactersIgnoringModifiers?.lowercased() ?? ""
        let isReturn = code == 36 || code == 76

        if isReturn, event.isARepeat { return true }  // A held Return acts once.
        if model.activity.busy {
            // A launch is out (or done): only leaving is still possible.
            if code == 53 { hide() }
            return !flags.contains(.command) || code == 51
        }

        if flags.contains(.command) {
            if flags.contains(.option), code == 123 || code == 124 {
                model.movePin(code == 123 ? -1 : 1)  // ⌘⌥← / ⌘⌥→: reorder pins
                return true
            }
            switch (code, characters) {
            case (36, _), (76, _):
                // ⌘↩ opens the app itself, never its page.
                if model.step == .page { model.activatePage(direct: true) } else if model.step == .apps { model.activate(direct: true) }
            case (_, "d"): if !event.isARepeat { model.togglePin() }
            case (126, _): model.press(.volumeUp, repeating: event.isARepeat)
            case (125, _): model.press(.volumeDown, repeating: event.isARepeat)
            case (51, _):
                // With text in a field ⌘⌫ edits it, as anywhere else.
                if model.step == .page, model.page?.query.isEmpty == false { model.pageClearQuery() }
                else if !model.filter.isEmpty { model.clearFilter() }
                else if !event.isARepeat { model.requestPowerOff() }
            case (_, "m"): if !event.isARepeat { model.press(.mute) }
            case (_, "p"): if !event.isARepeat { model.press(.play) }
            case (_, "h") where flags.contains(.shift): if !event.isARepeat { model.press(.home) }
            case (_, "r"): model.retry()
            case (123, _), (_, "["): model.back()
            default: return false  // ⌘W, ⌘Q and the rest go to the menu.
            }
            return true
        }
        if flags.contains(.control) {
            switch characters {
            case "n": model.move(.down)
            case "p": model.move(.up)
            default: return false
            }
            return true
        }

        // A title on several apps waits for a choice: ←→ (or 1-9) and Enter, Esc to drop it.
        if model.chooser != nil {
            switch code {
            case 53: model.cancelChooser()
            case 36, 76: if model.step == .page { model.activatePage() } else { model.activate() }
            case 123: model.move(.left)
            case 124, 48: model.move(.right)
            default:
                if let digit = Int(characters), (1...9).contains(digit) { model.chooseProvider(digit - 1) }
                else { model.cancelChooser(); return handle(event) }
            }
            return true
        }

        if model.step == .page {
            switch code {
            case 53:
                if model.page?.query.isEmpty == false { model.pageClearQuery() } else { model.closePage() }
            case 36, 76: model.activatePage()
            case 125: model.move(.down)
            case 126: model.move(.up)
            case 123: model.move(.left)
            case 124: model.move(.right)
            case 48: model.move(flags.contains(.shift) ? .previous : .next)
            case 51: model.pageDeleteBackward()
            case 117: break
            default:
                let typed = PickerController.typed(event)
                if !typed.isEmpty, !(model.page?.query.isEmpty == true && typed == " ") { model.pageType(typed) }
            }
            return true
        }

        if model.step == .apps, model.showsNowPlaying, model.focus == .remote {
            switch code {
            case 126: model.press(.volumeUp, repeating: event.isARepeat)
            case 125: model.press(.volumeDown, repeating: event.isARepeat)
            case 49, 36, 76: if !event.isARepeat { model.press(.play) }
            case 48 where flags.contains(.shift): break
            case 48, 124: model.focusApps()
            case 123: model.back()
            case 53: hide()
            default:
                let typed = PickerController.typed(event)
                if !typed.isEmpty, typed != " " { model.type(typed) }
            }
            return true
        }

        switch code {
        case 53:  // esc: clears the search; with nothing to clear, closes
            if model.step == .apps, !model.filter.isEmpty { model.clearFilter() } else { hide() }
            return true
        case 36, 76:
            if model.step == .tvs { model.advance() } else { model.launchSelected() }
            return true
        case 125: model.move(.down); return true
        case 126: model.move(.up); return true
        case 123: model.move(.left); return true
        case 124: model.move(.right); return true
        case 48: model.move(flags.contains(.shift) ? .previous : .next); return true
        case 51: model.deleteBackward(); return true
        case 117: return true  // fn-delete: nothing to delete forward in this field.
        default: break
        }

        switch model.step {
        case .tvs:
            switch characters {
            case "j": model.move(.down)
            case "k": model.move(.up)
            case "l": model.advance()
            case "r": model.retry()
            case "p": if !event.isARepeat { model.press(.power) }
            case "1", "2", "3", "4", "5", "6", "7", "8", "9": model.pick(Int(characters)!)
            default: break
            }
            return true
        case .apps:
            let typed = PickerController.typed(event)
            if !typed.isEmpty, !(model.filter.isEmpty && typed == " ") { model.type(typed) }
            return true
        }
    }

    /// The printable text of a key: no controls, no function-key private-use characters
    /// (arrows, Home/End, Page Up/Down, F-keys, fn-delete live at U+F700–U+F8FF).
    static func typed(_ event: NSEvent) -> String {
        (event.characters ?? "").filter { character in
            !character.isNewline && character.unicodeScalars.allSatisfy {
                $0.value >= 32 && $0.value != 127 && !(0xF700...0xF8FF).contains($0.value)
            }
        }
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
            print(String(format: "show %d: %.2f ms (%@)", i + 1, samples.last ?? -1, "\(model.layout)"))
            controller.hide()
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { round(i + 1) }
        }
    }
    // Let the prewarm (session check, discovery, apps) land first, as it would after login.
    DispatchQueue.main.asyncAfter(deadline: .now() + 4) { round(0) }
    app.run()
    exit(70)
}
