// yabai-hover-reset <window-id>
//
// Give a browser window its hover back after yabai focused it. Run by the
// yabairc window_focused signal for Zen and Arc.
//
// The bug: `yabai -m window --focus` (hyper+h/j/k/l, the stack keys, yabai's
// own focus moves, agent tools that front a window through yabai) keys the
// window by posting fake mouse-down/up event records to the app. After either
// record, Zen and Arc treat the pointer as having LEFT the window: no page
// hover, and the compact sidebar won't open on edge hover. macOS only tells
// them the pointer is back when it really leaves the window and comes back in.
// A full-screen browser rarely sees that, so it looked stuck until Mission
// Control. Upstream yabai's fix for the click position (933237b, (-1e6,-1e6))
// does not help; any location does it. Measured 2026-12-05 with a page
// mousemove counter: frozen after the record, back after a real pointer
// exit + re-enter, including one with no delay between the two moves.
//
// So: when the pointer is over the focused window and no mouse button is
// held, post one mouse move just outside the window (the menu bar row above
// it, else beside or below it) and one straight back to where the pointer
// was. The jump takes microseconds; the page sees one mouseout/mouseover.
// A pointer outside the window needs nothing: its real entry later fixes it.
//
// Built by .chezmoiscripts/run_onchange_after_build-yabai-axfocus.sh.tmpl into
// ~/.local/bin/yabai-hover-reset. Posting events needs Accessibility, which the
// calling process (yabai) has.

import CoreGraphics
import Foundation

let args = CommandLine.arguments
guard args.count == 2, let wid = CGWindowID(args[1]) else {
    FileHandle.standardError.write("usage: yabai-hover-reset <window-id>\n".data(using: .utf8)!)
    exit(1)
}

// Let the app take the fake records off its queue before the moves arrive.
usleep(30_000)

// Never move the pointer under a held button (a drag, or the click that focused it).
for button in [CGMouseButton.left, .right, .center] {
    if CGEventSource.buttonState(.combinedSessionState, button: button) { exit(0) }
}

guard let info = (CGWindowListCopyWindowInfo([.optionIncludingWindow], wid) as? [[String: Any]])?.first,
      let boundsDict = info[kCGWindowBounds as String] as? NSDictionary,
      let frame = CGRect(dictionaryRepresentation: boundsDict as CFDictionary),
      let here = CGEvent(source: nil)?.location,
      frame.contains(here) else { exit(0) }

var count: UInt32 = 0
CGGetActiveDisplayList(0, nil, &count)
var ids = [CGDirectDisplayID](repeating: 0, count: Int(count))
CGGetActiveDisplayList(count, &ids, &count)
let displays = ids.map { CGDisplayBounds($0) }

// A point on some display, outside the window: above, left, right, then below.
let candidates = [
    CGPoint(x: here.x, y: frame.minY - 3),
    CGPoint(x: frame.minX - 3, y: here.y),
    CGPoint(x: frame.maxX + 2, y: here.y),
    CGPoint(x: here.x, y: frame.maxY + 2),
]
guard let out = candidates.first(where: { p in
    !frame.contains(p) && displays.contains(where: { $0.contains(p) })
}) else { exit(0) } // the window fills every display (native fullscreen): nothing to do

func move(_ p: CGPoint) {
    CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)?
        .post(tap: .cghidEventTap)
}
move(out)
move(here)
exit(0)
