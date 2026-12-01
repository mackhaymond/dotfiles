// The model's tests: PickerModel driven key by key against a backend whose answers
// arrive only when a test hands them over. No window, no `tv`, no TVs.
//
//   build.py --test      compiles this with Backend.swift and Model.swift and runs it
import Foundation

final class FakeBackend: Backend {
    var discovers: [Done<Discovery>] = []
    var sessions: [Done<SessionReply>] = []
    var starts: [(tv: String, done: Done<Started>)] = []
    var controls: [(tv: String, command: [String])] = []
    var pairs: [(tv: String, pin: String?, done: Done<PairReply>)] = []

    func discover(_ done: @escaping Done<Discovery>) { discovers.append(done) }
    func session(_ done: @escaping Done<SessionReply>) { sessions.append(done) }
    func startBloomberg(tv: String, _ done: @escaping Done<Started>) { starts.append((tv, done)) }
    func control(tv: String, _ command: [String], _ done: @escaping Done<Void>) { controls.append((tv, command)) }
    var adjusts: [(tv: String, command: [String], done: Done<Audio?>)] = []
    var audios: [(tv: String, done: (Audio?) -> Void)] = []
    func adjust(tv: TV, _ command: [String], _ done: @escaping Done<Audio?>) { adjusts.append((tv.id, command, done)) }
    func audio(tv: TV, _ done: @escaping (Audio?) -> Void) { audios.append((tv.id, done)) }
    func pair(tv: String, pin: String?, _ done: @escaping Done<PairReply>) { pairs.append((tv, pin, done)) }
    func cachedSession() -> SessionReply? { nil }

    /// Answers the latest discovery (the model drops older ones anyway).
    func answerDiscovery(_ found: Discovery) { discovers.removeLast()(.success(found)) }
}

func tv(_ id: String, kind: String = "roku", online: Bool = true, power: String? = "PowerOn",
        toPair: Bool = false, lastUsed: Bool = false) -> TV {
    var tv = TV(id: id, name: id, power: power, online: online, lastUsed: lastUsed, kind: kind)
    if kind == "firetv" {
        tv.paired = !toPair
        tv.needs = toPair ? "pair" : nil
        tv.adb = false
    }
    return tv
}

let roku = tv("roku")
let offRoku = tv("offline-roku", online: false, power: nil)
let den = tv("den", kind: "firetv", power: nil, toPair: true)
let upstairs = tv("upstairs", kind: "firetv", power: nil, toPair: true)
let livingRoom = tv("living", kind: "firetv", power: nil)

func network(_ tvs: [TV], default id: String? = nil) -> Discovery { Discovery(network: "test", defaultID: id, tvs: tvs) }

var failures = 0
var checks = 0
func check(_ ok: Bool, _ what: String, line: Int = #line) {
    checks += 1
    if !ok {
        failures += 1
        print("FAIL (line \(line)): \(what)")
    }
}

/// A shown picker with its first discovery out, unanswered.
func shown() -> (PickerModel, FakeBackend) {
    let backend = FakeBackend()
    let model = PickerModel(backend: backend)
    model.boot(cached: nil)
    model.refreshOnShow(token: model.prepareForShow())
    return (model, backend)
}

func test(_ name: String, _ body: () -> Void) {
    let before = failures
    body()
    print(failures == before ? "ok   \(name)" : "FAIL \(name)")
}

@main
enum ModelTests {
    static func main() {
        Busy.file = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("tv-picker-tests-\(getpid()).busy")

        // MARK: 1. Never pair a TV nobody picked

        test("default is never a Fire TV to pair") {
            check(PickerModel.defaultIndex(network([den, upstairs], default: "den")) == nil, "only TVs to pair: no default")
            check(PickerModel.defaultIndex(network([den, offRoku])) == 1, "an offline Roku beats a TV to pair")
            check(PickerModel.defaultIndex(network([den, offRoku, roku])) == 2, "an online TV first")
            check(PickerModel.defaultIndex(network([den, roku], default: "den")) == 1, "a configured default that is to pair is skipped")
            check(PickerModel.defaultIndex(network([offRoku, den, livingRoom])) == 2, "a paired Fire TV is a default")
        }

        test("only TVs to pair: nothing highlighted, the group is; Enter opens it") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([den, upstairs], default: "den"))
            check(model.tv == nil, "no TV highlighted")
            check(model.groupSelected, "the group is highlighted")
            check(!model.pairListOpen, "the group starts closed")
            model.advance()
            check(model.pairListOpen, "Enter opens the group")
            check(backend.pairs.isEmpty && model.pairing == nil && model.step == .tvs, "and pairs nothing")
            model.advance()
            check(!model.pairListOpen && backend.pairs.isEmpty, "Enter again closes it, still pairing nothing")
        }

        test("Enter queued while TVs load never pairs") {
            let (model, backend) = shown()
            model.advance()
            backend.answerDiscovery(network([den, upstairs]))
            check(backend.pairs.isEmpty, "no PIN asked for")
            check(model.pairing == nil && model.step == .tvs, "still on the TVs")
            check(!model.pairListOpen, "the group isn't opened either")
            check(backend.starts.isEmpty, "nothing started")
        }

        test("Enter queued with a TV to pair first in the list starts the ready TV") {
            let (model, backend) = shown()
            model.advance()
            backend.answerDiscovery(network([den, roku]))
            check(backend.pairs.isEmpty, "no PIN asked for")
            check(backend.starts.map(\.tv) == ["roku"], "Bloomberg starts on the Roku")
            backend.starts.removeLast().done(.success(Started(live: true)))
        }

        test("Enter queued with only an offline Roku besides TVs to pair") {
            let (model, backend) = shown()
            model.advance()
            backend.answerDiscovery(network([den, offRoku, upstairs]))
            check(backend.pairs.isEmpty, "no PIN asked for")
            check(model.tv?.id == "offline-roku", "the offline Roku is highlighted")
        }

        test("digits queued while TVs load never pair") {
            for number in 1...9 {
                let (model, backend) = shown()
                model.pick(number)
                backend.answerDiscovery(network([den, upstairs]))
                check(backend.pairs.isEmpty && model.pairing == nil, "\(number): no PIN asked for")
                check(backend.starts.isEmpty, "\(number): nothing started")
            }
            // Even with the group opened while loading, so its TVs are numbered.
            let (model, backend) = shown()
            model.togglePairList()
            model.pick(2)
            backend.answerDiscovery(network([roku, den]))
            check(model.numbered == [0, 1], "the group's TV is numbered 2")
            check(backend.pairs.isEmpty && model.pairing == nil, "digit 2 queued: no PIN asked for")
            check(backend.starts.isEmpty, "digit 2 queued: nothing started")
        }

        test("a queued digit naming no TV does nothing (not the default)") {
            let (model, backend) = shown()
            model.pick(7)
            backend.answerDiscovery(network([roku, den]))
            check(backend.starts.isEmpty && backend.pairs.isEmpty, "nothing started or paired")
            check(model.tv?.id == "roku", "the default stays highlighted")
        }

        test("a queued digit naming a ready TV starts it") {
            let (model, backend) = shown()
            model.pick(2)
            backend.answerDiscovery(network([roku, livingRoom, den]))
            check(backend.starts.map(\.tv) == ["living"], "Bloomberg starts on TV 2")
            check(backend.pairs.isEmpty, "no PIN asked for")
            backend.starts.removeLast().done(.success(Started(live: nil)))
            check(model.nowPlaying?.unverified == true, "a Fire TV without ADB: unverified")
        }

        test("pairing starts from picking a visible row only") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([roku, den, upstairs]))
            model.chooseTV(1)  // A click can't land on a folded row; even so.
            check(backend.pairs.isEmpty, "a hidden row's TV is not paired")
            model.pick(2)
            check(backend.pairs.isEmpty, "2 names no TV while the group is closed")
            model.press(.power)
            check(backend.controls.isEmpty || backend.controls.allSatisfy { $0.tv == "roku" }, "power goes to the Roku only")
            model.move(.down)
            check(model.groupSelected, "↓ reaches the group")
            model.advance()
            check(model.pairListOpen && backend.pairs.isEmpty, "Enter opens it")
            model.move(.down)
            check(model.tv?.id == "den" && !model.groupSelected, "↓ reaches Den")
            let controls = backend.controls.count
            model.press(.power)
            model.press(.mute)
            check(backend.controls.count == controls && backend.pairs.isEmpty, "remote keys on a TV to pair do nothing")
            model.advance()
            check(backend.pairs.count == 1 && backend.pairs.first?.tv == "den" && backend.pairs.first?.pin == nil,
                  "Enter on the visible row asks Den for a PIN")
            check(model.step == .pairing, "the pairing card is up")
        }

        test("closing the group with its TV highlighted highlights the group; Enter doesn't pair") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([roku, den]))
            model.togglePairList()
            model.pick(2)
            check(backend.pairs.count == 1, "digit 2 on a visible row pairs (explicit pick)")
            model.cancelPairing()
            model.togglePairList()
            check(model.groupSelected, "the group is highlighted")
            model.advance()
            check(backend.pairs.count == 1, "Enter on the group opens it, no new PIN")
        }

        test("a highlighted TV that becomes one to pair, folded away, is not paired by Enter") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([roku, livingRoom]))
            model.move(.down)
            check(model.tv?.id == "living", "Living Room highlighted")
            var forgot = livingRoom
            forgot.paired = false
            forgot.needs = "pair"
            model.discover()
            backend.answerDiscovery(network([roku, forgot]))
            check(model.groupSelected, "its group stands for it")
            model.advance()
            check(backend.pairs.isEmpty && model.pairListOpen, "Enter opens the group, no PIN")
        }

        test("↑/↓ with nothing highlighted") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([den, upstairs]))
            model.groupSelected = false  // As if nothing at all were highlighted.
            model.move(.down)
            check(model.groupSelected, "↓ lands on the first row (the group)")
        }

        // MARK: 2. A Fire TV session started from the CLI

        test("an unverified session is adopted on show") {
            let (model, backend) = shown()
            check(backend.sessions.count == 1, "the show looks for a session")
            let session = Session(tv: "living", tvName: "Living Room", app: Bloomberg.preset, appName: Bloomberg.title,
                                  playerApp: Bloomberg.app, started: 1_700_000_000)
            backend.sessions.removeLast()(.success(SessionReply(network: "test", session: session, status: "unverified")))
            check(model.nowPlaying?.session.tv == "living", "adopted")
            check(model.nowPlaying?.unverified == true, "as unverified")
            check(model.step == .playing, "Now playing is shown")
        }

        test("an ended session is not adopted") {
            let (model, backend) = shown()
            backend.sessions.removeLast()(.success(SessionReply(network: "test", session: nil, status: "ended")))
            check(model.nowPlaying == nil && model.step == .tvs, "still the TVs")
        }

        // MARK: 3. Power

        test("power unknown only for a Fire TV") {
            check(tv("r", power: nil).isOff, "a Roku reporting no power counts as off (Turn on)")
            check(!tv("f", kind: "firetv", power: nil).isOff, "a Fire TV reporting none is unknown (Turn off)")
            check(tv("f", kind: "firetv", power: "off").isOff, "a Fire TV known off is off")
            check(!tv("r", power: "PowerOn").isOff, "a Roku on is on")
            check(!tv("r", online: false, power: nil).isOff, "an offline TV is neither")
        }

        test("P on a Roku with no power turns it on") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([tv("quiet", power: nil)]))
            model.press(.power)
            check(backend.controls.map(\.command) == [["on"]], "sends on, not an armed off")
            check(model.powerArmed == nil, "nothing armed")
        }

        // MARK: 4. Esc while the PIN is being checked

        test("a PIN verified after esc still marks the TV paired") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([roku, den]))
            model.togglePairList()
            model.pick(2)
            backend.pairs.removeFirst().done(.success(PairReply(pinShown: true)))
            "1234".forEach(model.typePIN)
            model.submitPIN()
            check(backend.pairs.last?.pin == "1234", "the PIN went out")
            model.cancelPairing()
            let discoveries = backend.discovers.count
            backend.pairs.removeLast().done(.success(PairReply(paired: true)))
            check(model.tvs.first { $0.id == "den" }?.needsPairing == false, "Den no longer says Not paired")
            check(backend.discovers.count == discoveries + 1, "discovery asked again")
            check(backend.starts.isEmpty, "nothing started")
            check(model.step == .tvs && model.pairing == nil, "still on the TVs")
        }

        test("a PIN refused after esc changes nothing") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([roku, den]))
            model.togglePairList()
            model.pick(2)
            backend.pairs.removeFirst().done(.success(PairReply(pinShown: true)))
            "9999".forEach(model.typePIN)
            model.submitPIN()
            model.cancelPairing()
            backend.pairs.removeLast().done(.failure(BackendError(message: "bad", code: "bad_pin")))
            check(model.tvs.first { $0.id == "den" }?.needsPairing == true, "Den is still to pair")
            check(model.pairing == nil && model.step == .tvs, "no pairing card comes back")
        }

        // MARK: 5. Volume

        /// Now playing on `target`, its first level read (if any) still out.
        func playing(on target: TV) -> (PickerModel, FakeBackend) {
            let (model, backend) = shown()
            backend.answerDiscovery(network([target]))
            let session = Session(tv: target.id, tvName: target.name, app: Bloomberg.preset, appName: Bloomberg.title,
                                  playerApp: Bloomberg.app, started: 1_700_000_000)
            backend.sessions.removeLast()(.success(SessionReply(network: "test", session: session, status: "playing")))
            return (model, backend)
        }

        test("the level is read on opening Now playing") {
            let (model, backend) = playing(on: roku)
            check(model.step == .playing, "Now playing")
            check(backend.audios.map(\.tv) == ["roku"], "the Roku's level is asked for")
            backend.audios.removeLast().done(Audio(volume: 19, muted: false))
            check(model.shownAudio == Audio(volume: 19, muted: false), "and shown")
        }

        test("volume presses move the level at once and join the command waiting") {
            let (model, backend) = playing(on: roku)
            backend.audios.removeLast().done(Audio(volume: 19, muted: false))
            model.press(.volumeUp)
            check(model.shownAudio?.volume == 20, "shown 20 before the TV answers")
            check(backend.adjusts.map(\.command) == [["vol", "+1"]], "one step out")
            model.press(.volumeUp); model.press(.volumeUp); model.press(.volumeUp)
            check(model.shownAudio?.volume == 23, "shown 23")
            check(backend.adjusts.count == 1, "the rest wait, merged")
            model.refresh()
            check(backend.audios.isEmpty, "no level read while presses are out")
            backend.adjusts.removeFirst().done(.success(Audio(volume: 20, muted: false)))
            check(backend.adjusts.map(\.command) == [["vol", "+3"]], "the three waiting go as one +3")
            check(model.shownAudio?.volume == 23, "still drawn where they will leave it")
            backend.adjusts.removeFirst().done(.success(Audio(volume: 23, muted: false)))
            check(model.volumeTarget == nil && model.shownAudio?.volume == 23, "settled on the TV's word")
            check(model.ack == nil, "no words: the level says it")
        }

        test("down after a waiting up cancels it") {
            let (model, backend) = playing(on: roku)
            backend.audios.removeLast().done(Audio(volume: 19, muted: false))
            model.press(.volumeUp)
            model.press(.volumeUp)
            model.press(.volumeDown)
            check(model.shownAudio?.volume == 20, "back to 20")
            backend.adjusts.removeFirst().done(.success(Audio(volume: 20, muted: false)))
            check(backend.adjusts.isEmpty, "nothing more sent")
            check(model.volumeTarget == nil, "settled")
        }

        test("auto-repeat counts at most 10 a second; the ends hold") {
            let (model, backend) = playing(on: roku)
            backend.audios.removeLast().done(Audio(volume: 99, muted: false))
            for _ in 0..<5 { model.press(.volumeUp, repeating: true) }
            check(model.shownAudio?.volume == 100, "one repeat counted")
            model.press(.volumeUp)
            check(model.shownAudio?.volume == 100, "not past 100")
            check(backend.adjusts.count == 1 && backend.adjusts.first?.command == ["vol", "+1"], "one step sent")
        }

        test("holding volume repeats until let go") {
            let (model, backend) = playing(on: roku)
            backend.audios.removeLast().done(Audio(volume: 19, muted: false))
            var tvLevel = 19
            func answer(for seconds: TimeInterval) {  // The TV answers each command 40 ms later.
                let end = Date().addingTimeInterval(seconds)
                while Date() < end {
                    RunLoop.main.run(until: Date().addingTimeInterval(0.04))
                    if !backend.adjusts.isEmpty {
                        let next = backend.adjusts.removeFirst()
                        tvLevel += Int(next.command[1]) ?? 0
                        next.done(.success(Audio(volume: tvLevel, muted: false)))
                    }
                }
            }
            model.startHold(.volumeUp)
            answer(for: 0.3)
            check(model.shownAudio?.volume == 20, "one step at once, then a pause")
            answer(for: 0.7)
            let held = model.shownAudio?.volume ?? 0
            check(held >= 25, "repeating while held (at \(held))")
            model.endHold()
            answer(for: 0.4)
            check(model.shownAudio?.volume == tvLevel && tvLevel == held, "stops when let go, TV agrees (\(tvLevel))")
        }

        test("a level read before a press is dropped") {
            let (model, backend) = playing(on: roku)
            let first = backend.audios.removeLast()
            first.done(Audio(volume: 19, muted: false))
            model.refresh()
            let stale = backend.audios.removeLast()
            model.press(.volumeUp)
            stale.done(Audio(volume: 19, muted: false))
            check(model.shownAudio?.volume == 20, "the press's level stands")
        }

        test("a click on the bar sets a level in one command") {
            let (model, backend) = playing(on: roku)
            backend.audios.removeLast().done(Audio(volume: 19, muted: false))
            model.setVolume(40)
            check(model.shownAudio?.volume == 40, "shown 40")
            check(backend.adjusts.map(\.command) == [["vol", "+21"]], "+21 sent")
        }

        test("mute shows at once") {
            let (model, backend) = playing(on: roku)
            backend.audios.removeLast().done(Audio(volume: 19, muted: false))
            model.press(.mute)
            check(model.shownAudio?.muted == true, "shown muted")
            check(backend.adjusts.map(\.command) == [["mute"]], "mute sent")
            backend.adjusts.removeFirst().done(.success(Audio(volume: 19, muted: true)))
            check(model.muteTarget == nil && model.shownAudio?.muted == true, "settled")
        }

        test("a Fire TV has no level: presses go out one by one, with words") {
            let (model, backend) = playing(on: livingRoom)
            check(backend.audios.isEmpty, "not asked")
            model.press(.volumeUp)
            model.press(.volumeUp)
            check(model.shownAudio == nil, "no level drawn")
            check(backend.adjusts.map(\.command) == [["vol", "+1"]], "one out")
            backend.adjusts.removeFirst().done(.success(nil))
            check(backend.adjusts.map(\.command) == [["vol", "+1"]], "the next")
            check(model.ack == "Volume up", "acknowledged in words")
        }

        Busy.clear()
        print("\(checks - failures)/\(checks) checks passed")
        exit(failures == 0 ? 0 : 1)
    }
}
