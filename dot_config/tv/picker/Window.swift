// The window: floating, centred on the display under the pointer, keys routed to
// the model; it quits the app as it closes. Same chrome as the seasnet-vpn card.
import Cocoa
import Combine
import SwiftUI

let windowTitle = "TV Picker"

final class PickerWindow: NSWindow {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }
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

func bringUp(_ window: NSWindow) {
    window.animationBehavior = .alertPanel  // AppKit's own scale-in; follows Reduce Motion.
    window.orderFrontRegardless()
    NSApp.activate()
    (NSApp as LegacyActivation).activate(ignoringOtherApps: true)
    window.makeKeyAndOrderFront(nil)
}

protocol HostingSizing: AnyObject { var sizingOptions: NSHostingSizingOptions { get set } }
extension NSHostingView: HostingSizing {}

final class PickerController: NSObject, NSWindowDelegate {
    let model: PickerModel
    let window: PickerWindow
    private var monitor: Any?
    private var watch: AnyCancellable?
    private(set) var over = false

    init(model: PickerModel) {
        self.model = model
        window = PickerController.makeWindow(step: .tvs)
        super.init()
        window.contentView = PickerController.root(model: model, step: .tvs)
        window.delegate = self
        model.finish = { [weak self] in self?.end() }
        // Step 2 is the taller card; grow downward so the heading stays put.
        watch = model.$step.removeDuplicates().dropFirst().sink { [weak self] step in self?.resize(to: step) }
    }

    static func makeWindow(step: Step) -> PickerWindow {
        let window = PickerWindow(contentRect: NSRect(origin: .zero, size: Metrics.size(step)),
                                  styleMask: [.titled, .closable, .fullSizeContentView], backing: .buffered, defer: false)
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
        return window
    }

    static func root(model: PickerModel, step: Step, asKey: Bool = false) -> NSView {
        let frame = NSRect(origin: .zero, size: Metrics.size(step))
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

    func present() {
        if let area = workingArea() {
            let size = window.frame.size
            // A little above centre, where alerts sit.
            window.setFrameOrigin(NSPoint(x: (area.midX - size.width / 2).rounded(),
                                          y: (area.midY - size.height / 2 + area.height * 0.06).rounded()))
        }
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self, !self.over, event.window === self.window || event.window == nil else { return event }
            return self.handle(event) ? nil : event
        }
        bringUp(window)
        model.start()
    }

    private func resize(to step: Step) {
        guard !over else { return }
        let old = window.frame, size = Metrics.size(step)
        var frame = NSRect(x: old.minX, y: old.maxY - size.height, width: size.width, height: size.height)
        if let area = window.screen?.visibleFrame, frame.minY < area.minY {
            frame.origin.y = area.minY  // Keep it on screen on a short display.
        }
        window.setFrame(frame, display: true, animate: !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion)
    }

    // MARK: Keys

    /// True when the key was ours.
    private func handle(_ event: NSEvent) -> Bool {
        let flags = event.modifierFlags.intersection([.command, .shift, .option, .control])
        let code = event.keyCode
        let characters = event.charactersIgnoringModifiers?.lowercased() ?? ""

        if model.activity.busy {
            // A launch is out (or done): only leaving is still possible.
            if code == 53 { end() }
            return !flags.contains(.command) || code == 51
        }

        if flags.contains(.command) {
            switch (code, characters) {
            case (126, _): model.press(.volumeUp, repeating: event.isARepeat)
            case (125, _): model.press(.volumeDown, repeating: event.isARepeat)
            case (51, _): model.powerOff()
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

        switch code {
        case 53:  // esc
            if model.step == .tvs { end() } else if !model.filter.isEmpty { model.clearFilter() } else { model.back() }
            return true
        case 36, 76:  // return, enter
            if model.step == .tvs { model.advance() } else { model.launchSelected() }
            return true
        case 125: model.move(.down); return true
        case 126: model.move(.up); return true
        case 123: model.move(.left); return true
        case 124: model.move(.right); return true
        case 48: model.move(flags.contains(.shift) ? .previous : .next); return true
        case 51:
            model.deleteBackward()
            return true
        default: break
        }

        switch model.step {
        case .tvs:
            switch characters {
            case "j": model.move(.down)
            case "k": model.move(.up)
            case "l": model.advance()
            case "r": model.retry()
            case "p": model.powerOff()
            case "1", "2", "3", "4", "5", "6", "7", "8", "9": model.pick(Int(characters)!)
            default: break
            }
            return true
        case .apps:
            let typed = (event.characters ?? "").filter { !$0.isNewline && $0.unicodeScalars.allSatisfy { $0.value >= 32 && $0.value != 127 } }
            if !typed.isEmpty, !(model.filter.isEmpty && typed == " ") { model.type(typed) }
            return true
        }
    }

    // MARK: Ending

    /// Off screen in this very call: no fade, no closing animation. Then quit.
    func end() {
        guard !over else { return }
        over = true
        if let monitor { NSEvent.removeMonitor(monitor) }
        window.animationBehavior = .none
        window.alphaValue = 0
        window.orderOut(nil)
        exit(0)
    }

    /// Clicking anywhere else closes it, like a popover.
    func windowDidResignKey(_ notification: Notification) {
        guard window.isVisible else { return }
        end()
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        end()
        return false
    }
}

final class PickerDelegate: NSObject, NSApplicationDelegate {
    let controller: PickerController
    init(_ controller: PickerController) { self.controller = controller }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = PickerDelegate.menu()
        controller.present()
    }

    /// The hotkey runs `open -a` again: the second press closes it.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        controller.end()
        return false
    }

    func applicationDidResignActive(_ notification: Notification) {
        if controller.window.isVisible { controller.end() }
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        controller.end()
        return .terminateNow
    }

    @objc func closePicker(_ sender: Any?) { controller.end() }

    /// An accessory app shows no menu bar, but these key equivalents still work.
    static func menu() -> NSMenu {
        let main = NSMenu(), item = NSMenuItem(), menu = NSMenu(title: windowTitle)
        menu.addItem(withTitle: "Close", action: #selector(PickerDelegate.closePicker(_:)), keyEquivalent: "w")
        menu.addItem(withTitle: "Quit", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        item.submenu = menu
        main.addItem(item)
        return main
    }
}

/// NSApplication holds its delegate weakly.
private var appDelegate: NSApplicationDelegate?

func runPicker(backend: Backend) -> Never {
    signal(SIGPIPE, SIG_IGN)
    // Started again some other way than `open` (which reopens): a second press closes the first.
    let me = ProcessInfo.processInfo.processIdentifier
    if let id = Bundle.main.bundleIdentifier {
        let others = NSRunningApplication.runningApplications(withBundleIdentifier: id).filter { $0.processIdentifier != me }
        if !others.isEmpty {
            others.forEach { $0.terminate() }
            exit(0)
        }
    }
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    let delegate = PickerDelegate(PickerController(model: PickerModel(backend: backend)))
    appDelegate = delegate
    app.delegate = delegate
    app.run()
    exit(70)
}
