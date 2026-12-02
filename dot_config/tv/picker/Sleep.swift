// The Mac going to sleep: an AirPlay cast to a Roku lives in a process on this Mac,
// so sleep would end it. Before the Mac sleeps, `tv handoff` switches the TV to the
// Roku app, which keeps playing on its own. Sleep waits for that, but never long:
// 28 s at most, and at once when there is nothing to hand off. Measured on a TCL Roku:
// the app opens ~2 s in, the live keys go out ~16 s in, and a retry (when the first
// keys don't take) ~26 s in, so 28 s lets the retry go out before the network drops.
//
// Only the running app registers (runPicker); --render, --bench-show and the model's
// tests never do.
import Foundation
import IOKit
import IOKit.pwr_mgt

final class SleepWatcher {
    /// The longest sleep waits for the handoff (macOS itself gives up at 30 s).
    static let limit: TimeInterval = 28

    // <IOKit/IOMessage.h>: iokit_common_msg(0x270) and (0x280); macros Swift can't import.
    private static let canSystemSleep: UInt32 = 0xE000_0270
    private static let systemWillSleep: UInt32 = 0xE000_0280

    private let model: PickerModel
    private var root: io_connect_t = 0
    private var port: IONotificationPortRef?
    private var notifier: io_object_t = 0

    init(model: PickerModel) { self.model = model }

    /// Lives as long as the app: nothing deregisters it.
    func start() {
        guard root == 0 else { return }
        let refcon = Unmanaged.passUnretained(self).toOpaque()
        root = IORegisterForSystemPower(refcon, &port, { refcon, _, message, argument in
            guard let refcon else { return }
            Unmanaged<SleepWatcher>.fromOpaque(refcon).takeUnretainedValue().received(message, argument)
        }, &notifier)
        guard root != 0, let port else {
            trace("sleep: IORegisterForSystemPower failed; no AirPlay handoff before sleep")
            return
        }
        CFRunLoopAddSource(CFRunLoopGetMain(), IONotificationPortGetRunLoopSource(port).takeUnretainedValue(),
                           .commonModes)
    }

    /// On the main run loop (where the port's source is).
    private func received(_ message: UInt32, _ argument: UnsafeMutableRawPointer?) {
        let notification = Int(bitPattern: argument)
        switch message {
        case SleepWatcher.canSystemSleep:
            IOAllowPowerChange(root, notification)
        case SleepWatcher.systemWillSleep:
            // Allowed exactly once: when the handoff has answered or at the limit,
            // whichever comes first.
            var allowed = false
            let started = Date()
            let allow = { [root] (why: String) in
                guard !allowed else { return }
                allowed = true
                trace(String(format: "sleep: allowed after %.2f s (%@)", Date().timeIntervalSince(started), why))
                IOAllowPowerChange(root, notification)
            }
            trace("sleep: will sleep")
            DispatchQueue.main.asyncAfter(deadline: .now() + SleepWatcher.limit) { allow("timed out") }
            model.sleepHandoff { allow("handoff done") }
        default:
            break
        }
    }
}
