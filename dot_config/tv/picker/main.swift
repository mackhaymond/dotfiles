// TV Picker: which Roku TV, then what to put on it, plus a small remote. `tv picker`
// builds this folder into ~/.local/share/tv/TV Picker.app (build.py) and opens it;
// opening it again while it is up closes it.
//
//   (no arguments)        the picker, backed by ~/.local/bin/tv (TV_PICKER_CLI overrides)
//   --fixture DIR         fixture JSON instead of the CLI, launches only pretended
//                         (also TV_PICKER_FIXTURE=DIR)
//   --render OUT.png --step 1|2 --fixture DIR [--state S] [--filter TEXT]
//            [--select N] [--app N] [--appearance light|dark]
//                         draw the card offscreen to a PNG; no window is shown.
//                         S: ready (default), loading, empty, error, working, done, off,
//                         apps-failed, ack
import Foundation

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
runPicker(backend: backend)
