// TV Picker: pick a Roku TV and Bloomberg TV Live starts on it (`tv b`); then Now
// playing, with a remote. It runs resident (LaunchAgent co.mackhaymond.tv-picker,
// `--resident`) with its window hidden; hyper+y sends SIGUSR1 to toggle it. `tv picker`
// builds this folder into ~/.local/share/tv/TV Picker.app (build.py) and opens it
// when it isn't running.
//
//   (no arguments)        show now, then stay resident; backed by ~/.local/bin/tv
//                         (TV_PICKER_CLI overrides). With a copy already running,
//                         toggle that one instead and leave.
//   --resident            start hidden and warm up (the LaunchAgent)
//   --fixture DIR         fixture JSON instead of the CLI, starts only pretended
//                         (also TV_PICKER_FIXTURE=DIR)
//   --bench-show N        time N shows (signal → first frame) offscreen, never activating
//   --render OUT.png --fixture DIR [--state S] [--session NAME] [--select N]
//            [--appearance light|dark]
//                         draw the card offscreen to a PNG; no window is shown.
//                         S: ready (default), loading, empty, error, app-missing, armed,
//                         starting, installing, started, fallback, ack, volume,
//                         volume-moving, muted, group, expanded, hidden, hidden-open,
//                         pairing[-typing|-bad|-renewing|
//                         -asking|-failed|-checking|-airplay|-second|-second-bad], cached and
//                         switched (with --session).
//                         NAME: <DIR>/session-NAME.json (playing, paused, ended,
//                         unreachable, unverified; fixtures/airplay: airplay,
//                         airplay-tv, app, plus, full, airplay-tv-full;
//                         fixtures/appletv-paired: app, airplay, full)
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
