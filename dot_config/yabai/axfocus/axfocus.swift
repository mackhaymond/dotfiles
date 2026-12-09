// yabai-axfocus <pid> <window-id>
//
// Make one window of an app its main/key window through Accessibility only
// (AXMain = true, then AXRaise). Used by yabai_workspace.sh for the browsers
// (Zen, Arc) in place of `yabai -m window --focus`.
//
// Why not yabai: yabai keys a window by posting fake left-mouse-down/up event
// records to the app (window_manager_make_key_window, SLPSPostEventRecordTo).
// Measured 2026-12-05 on Zen 1.25b: either record on its own leaves the app
// deaf to mouse moves (no page hover, the compact sidebar won't open on edge
// hover) until the app is deactivated and reactivated, e.g. by Mission
// Control; a real click does not clear it. Arc did the same. This path posts no
// events, and still keys the right window fast enough to beat Zen keying its
// last-used window after a space switch (race harness: 9/9 clean).
//
// Exit status: 0 = both AX calls succeeded; 1 = bad arguments; 2 = window not
// found among the app's AX windows; 3 = an AX call failed. The caller falls
// back to yabai's focus on any non-zero status.
//
// Built by .chezmoiscripts/run_onchange_after_build-yabai-axfocus.sh.tmpl into
// ~/.local/bin/yabai-axfocus. Needs Accessibility, which the calling process
// already has (Karabiner-Console-User-Server, which runs the hyper keys that call
// yabai_workspace.sh). Without it the first AX call fails (exit 2) and the caller
// falls back.

import ApplicationServices

@_silgen_name("_AXUIElementGetWindow")
func _AXUIElementGetWindow(_ element: AXUIElement, _ wid: UnsafeMutablePointer<CGWindowID>) -> AXError

let args = CommandLine.arguments
guard args.count == 3, let pid = pid_t(args[1]), let wid = CGWindowID(args[2]) else {
    FileHandle.standardError.write("usage: yabai-axfocus <pid> <window-id>\n".data(using: .utf8)!)
    exit(1)
}

let app = AXUIElementCreateApplication(pid)
AXUIElementSetMessagingTimeout(app, 0.5)
var value: CFTypeRef?
guard AXUIElementCopyAttributeValue(app, kAXWindowsAttribute as CFString, &value) == .success,
      let windows = value as? [AXUIElement] else { exit(2) }

for window in windows {
    var id: CGWindowID = 0
    guard _AXUIElementGetWindow(window, &id) == .success, id == wid else { continue }
    let main = AXUIElementSetAttributeValue(window, kAXMainAttribute as CFString, kCFBooleanTrue)
    let raise = AXUIElementPerformAction(window, kAXRaiseAction as CFString)
    exit(main == .success && raise == .success ? 0 : 3)
}
exit(2)
