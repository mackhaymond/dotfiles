// TV Picker: which Roku TV, then what to put on it, plus a small remote. It runs
// resident (LaunchAgent co.mackhaymond.tv-picker, `--resident`) with its window
// hidden; hyper+y sends SIGUSR1 to toggle it. `tv picker` builds this folder into
// ~/.local/share/tv/TV Picker.app (build.py) and opens it when it isn't running.
//
//   (no arguments)        show now, then stay resident; backed by ~/.local/bin/tv
//                         (TV_PICKER_CLI overrides). With a copy already running,
//                         toggle that one instead and leave.
//   --resident            start hidden and warm up (the LaunchAgent)
//   --fixture DIR         fixture JSON instead of the CLI, launches only pretended
//                         (also TV_PICKER_FIXTURE=DIR)
//   --bench-show N        time N shows (signal → first frame) offscreen, never activating
//   --render OUT.png --step 1|2 --fixture DIR [--state S] [--session NAME]
//            [--filter TEXT] [--select N] [--app N] [--focus apps|remote]
//            [--appearance light|dark]
//                         draw the card offscreen to a PNG; no window is shown.
//                         S: ready (default), loading, empty, error, working, done,
//                         armed, off, apps-failed, ack, cached (with --session).
//                         NAME: fixtures/session-NAME.json (playing, paused, ended,
//                         unreachable)
//
// Tracing (show/hide/signals, and whether the window really got the keys) goes to
// ~/.local/state/tv/picker.log when TV_PICKER_TRACE=1 is set or the file
// ~/.local/state/tv/picker.trace exists.
import Foundation

// First of all: SIGUSR1's default action is to terminate, and the hotkey may send it
// at any moment from here on (login warm-up, a kickstart, a double tap). The handler
// that turns it into a toggle is installed in runPicker before anything slow runs.
signal(SIGUSR1, SIG_IGN)

let arguments = Array(CommandLine.arguments.dropFirst())

func option(_ name: String) -> String? {
    guard let i = arguments.firstIndex(of: name), i + 1 < arguments.count else { return nil }
    return arguments[i + 1]
}

if let out = option("--render") {
    renderCard(to: out)
}

let fixture = option("--fixture") ?? ProcessInfo.processInfo.environment["TV_PICKER_FIXTURE"]
let backend: Backend = fixture.map { FixtureBackend(URL(fileURLWithPath: ($0 as NSString).expandingTildeInPath, isDirectory: true)) }
    ?? CLIBackend()

if let rounds = option("--bench-show").flatMap(Int.init) {
    runBench(backend: backend, rounds: rounds)
}

let resident = arguments.contains("--resident")
handOffToRunningCopy(resident: resident)
runPicker(backend: backend, resident: resident)
