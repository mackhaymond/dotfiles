// The model's tests: PickerModel driven key by key against a backend whose answers
// arrive only when a test hands them over. No window, no `tv`, no TVs.
//
//   build.py --test      compiles this with Backend.swift and Model.swift and runs it
import Foundation

final class FakeBackend: Backend {
    var discovers: [Done<Discovery>] = []
    var sessions: [Done<SessionReply>] = []
    var starts: [(tv: String, airplay: Bool, done: Done<Started>)] = []
    var controls: [(tv: String, command: [String])] = []
    var pairs: [(tv: String, pin: String?, done: Done<PairReply>)] = []

    /// The answers to `controls`, in the same order.
    var controlDones: [Done<Void>] = []
    var handoffs: [Done<HandoffReply>] = []
    var cached: SessionReply?

    func discover(_ done: @escaping Done<Discovery>) { discovers.append(done) }
    func session(_ done: @escaping Done<SessionReply>) { sessions.append(done) }
    func startBloomberg(tv: String, airplay: Bool, _ done: @escaping Done<Started>) { starts.append((tv, airplay, done)) }
    func control(tv: String, _ command: [String], _ done: @escaping Done<Void>) {
        controls.append((tv, command))
        controlDones.append(done)
    }
    func handoff(_ done: @escaping Done<HandoffReply>) { handoffs.append(done) }
    var adjusts: [(tv: String, command: [String], done: Done<Audio?>)] = []
    var audios: [(tv: String, done: (Audio?) -> Void)] = []
    func adjust(tv: TV, _ command: [String], _ done: @escaping Done<Audio?>) { adjusts.append((tv.id, command, done)) }
    func audio(tv: TV, _ done: @escaping (Audio?) -> Void) { audios.append((tv.id, done)) }
    func pair(tv: String, pin: String?, _ done: @escaping Done<PairReply>) { pairs.append((tv, pin, done)) }
    var marks: [(tv: String, flag: TVFlag, on: Bool, done: Done<FlagReply>)] = []
    func mark(tv: String, _ flag: TVFlag, _ on: Bool, _ done: @escaping Done<FlagReply>) { marks.append((tv, flag, on, done)) }
    func cachedSession() -> SessionReply? { cached }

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

/// A TV that is only an AirPlay receiver ("ap-…").
func airplayTV(_ name: String, toPair: Bool = false) -> TV {
    var tv = TV(id: "ap-\(name)", name: name, online: true, kind: "airplay")
    tv.paired = !toPair
    tv.needs = toPair ? "pair" : nil
    return tv
}

/// A Roku that also takes AirPlay.
func rokuAirPlay(_ id: String, paired: Bool) -> TV {
    var roku = tv(id)
    roku.airplay = AirPlayTarget(id: "10:21:23:9B:80:55", paired: paired)
    return roku
}

let lg = airplayTV("lg")
let samsung = airplayTV("samsung", toPair: true)
let sony = airplayTV("sony", toPair: true)
let betaTheta = rokuAirPlay("beta", paired: true)
let chapter = rokuAirPlay("chapter", paired: false)

/// An Apple TV ("atv-…"): `companion` is its own pairing, `airplay` its AirPlay's.
func appleTV(_ name: String, companion: Bool, airplay: Bool) -> TV {
    var tv = TV(id: "atv-\(name)", name: name, model: "AppleTV18,1", host: "192.168.2.229", online: true, kind: "appletv")
    tv.paired = companion
    tv.needs = companion ? nil : "pair"
    tv.airplay = AirPlayTarget(id: name, paired: airplay)
    return tv
}

let ironDome = appleTV("iron", companion: false, airplay: false)
let pairedDome = appleTV("iron", companion: true, airplay: true)
let halfDome = appleTV("iron", companion: true, airplay: false)

func bloomberg(on tv: TV, via: String? = nil) -> Session {
    Session(tv: tv.id, tvName: tv.name, app: Bloomberg.preset, appName: Bloomberg.title, playerApp: Bloomberg.app,
            started: 1_700_000_000, via: via)
}

func decode<T: Decodable>(_ type: T.Type, _ json: String) -> T? { try? JSONDecoder().decode(type, from: Data(json.utf8)) }

func network(_ tvs: [TV], default id: String? = nil) -> Discovery { Discovery(network: "test", defaultID: id, tvs: tvs) }

var failures = 0
var checks = 0

/// The tokens each screen's `switch token` in PickerController.handle matches, read from
/// Window.swift between its `// keys: <step>` and `// keys: end` markers.
func handlerTokens() -> [String: Set<String>] {
    let source = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
        .appendingPathComponent("Window.swift")
    guard let text = try? String(contentsOf: source, encoding: .utf8) else { return [:] }
    var found: [String: Set<String>] = [:]
    var current: String?
    for line in text.split(separator: "\n", omittingEmptySubsequences: false) {
        let trimmed = line.trimmingCharacters(in: .whitespaces)
        if trimmed.hasPrefix("// keys: ") {
            let name = String(trimmed.dropFirst("// keys: ".count))
            current = name == "end" ? nil : name
            if let current { found[current, default: []] = [] }
            continue
        }
        guard let current, trimmed.hasPrefix("case \""), let colon = trimmed.range(of: "\":") else { continue }
        let list = trimmed[trimmed.index(trimmed.startIndex, offsetBy: 5)...colon.lowerBound]
        for literal in list.split(separator: ",") {
            let token = literal.trimmingCharacters(in: .whitespaces).trimmingCharacters(in: CharacterSet(charactersIn: "\""))
            if !token.isEmpty { found[current]?.insert(token) }
        }
    }
    return found
}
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

        // MARK: 6. AirPlay

        test("the AirPlay JSON fields decode") {
            let found = decode(Discovery.self, """
                {"network": "BetaTheta-5G", "default": "X1", "tvs": [
                  {"id": "X1", "name": "Beta Theta TV", "kind": "roku", "host": "192.168.3.19", "power": "PowerOn",
                   "online": true, "last_used": true, "airplay": {"id": "10:21:23:9B:80:55", "paired": false}},
                  {"id": "X2", "name": "Chapter Room", "kind": "roku", "power": "DisplayOff", "online": true,
                   "last_used": false, "airplay": {"id": "AA:BB:CC:DD:EE:FF", "paired": true}},
                  {"id": "X3", "name": "Mack’s Room", "kind": "roku", "power": "Standby", "online": true, "last_used": false},
                  {"id": "ap-a1b2c3d4e5f6", "kind": "airplay", "name": "Living Room", "model": "OLED65C1",
                   "host": "192.168.3.50", "power": null, "online": true, "paired": false, "needs": "pair", "last_used": false}
                ]}
                """)
            check(found?.tvs.count == 4, "four TVs")
            let beta = found?.tvs[0], chapter = found?.tvs[1], plain = found?.tvs[2], living = found?.tvs[3]
            check(beta?.airplay == AirPlayTarget(id: "10:21:23:9B:80:55", paired: false), "a Roku's airplay block")
            check(beta?.isRoku == true && beta?.airplayToPair == true && beta?.airplayPaired == false, "its AirPlay is to pair")
            check(chapter?.airplayPaired == true && chapter?.airplayToPair == false, "a paired one")
            check(plain?.airplay == nil && plain?.airplayToPair == false, "a Roku without AirPlay")
            check(living?.isAirPlay == true && living?.isRoku == false && living?.kindName == "AirPlay", "a pure AirPlay TV")
            check(living?.needsPairing == true && living?.paired == false, "to pair")
            check(living?.powerKnown == false && living?.isOff == false, "power unknown, not off")

            let reply = decode(SessionReply.self, """
                {"network": "n", "session": {"tv": "X1", "tv_name": "Beta Theta TV", "app": "preset:bbtv",
                 "app_name": "Bloomberg TV Live", "player_app": "54000", "started": 1796146015, "via": "airplay",
                 "cast_pid": 4242}, "status": "playing", "live": true, "power": "PowerOn", "active_app": {"id": "586995", "name": "AirPlay"}}
                """)
            check(reply?.session?.via == "airplay" && reply?.session?.viaAirPlay == true, "session via airplay")
            check(reply?.activeApp?.id == "586995", "active app AirPlay")
            let pure = decode(SessionReply.self, """
                {"network": "n", "session": {"tv": "ap-a1b2c3d4e5f6", "app": "preset:bbtv", "via": "airplay"},
                 "status": "paused", "live": null}
                """)
            check(pure?.session?.onAirPlayTV == true && pure?.live == nil && pure?.status == "paused", "a pure AirPlay session")
            check(decode(SessionReply.self, #"{"session": {"tv": "X1", "app": "preset:bbtv"}}"#)?.session?.via == nil,
                  "an older record has no via")

            let fellBack = decode(Started.self, #"{"ok": true, "live": true, "via": "app", "fallback": true}"#)
            check(fellBack == Started(live: true, via: "app", fallback: true), "a start that fell back")
            let cast = decode(Started.self, #"{"ok": true, "live": null, "via": "airplay"}"#)
            check(cast == Started(live: nil, via: "airplay"), "a cast to an AirPlay TV")
            check(decode(HandoffReply.self, #"{"ok": true, "via": "app"}"#) == HandoffReply(via: "app"), "handoff done")
            check(decode(HandoffReply.self, #"{"ok": true, "noop": true}"#) == HandoffReply(noop: true), "handoff noop")
            check(decode(PairReply.self, #"{"ok": true, "pin_shown": true}"#)?.pinShown == true, "pair: PIN shown")
        }

        test("an AirPlay TV to pair is never the default, never paired unasked") {
            check(PickerModel.defaultIndex(network([samsung, sony], default: "ap-samsung")) == nil, "only AirPlay TVs to pair: none")
            check(PickerModel.defaultIndex(network([samsung, offRoku])) == 1, "an offline Roku beats one")
            check(PickerModel.defaultIndex(network([samsung, lg])) == 1, "a paired AirPlay TV can be the default")

            let (model, backend) = shown()
            model.advance()
            model.pick(1)
            backend.answerDiscovery(network([samsung, chapter]))
            check(backend.pairs.isEmpty && model.pairing == nil, "Enter and a digit queued: no PIN")
            check(backend.starts.map(\.tv) == ["chapter"], "the Roku starts")

            let (only, onlyBackend) = shown()
            onlyBackend.answerDiscovery(network([samsung, sony]))
            check(only.tv == nil && only.groupSelected, "the group is highlighted, no TV")
            check(only.pairGroupTitle == "AirPlay TVs to pair", "titled for AirPlay")
            only.advance()
            check(onlyBackend.pairs.isEmpty && only.pairListOpen, "Enter opens it, no PIN")
        }

        test("the group's title follows what is in it") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([roku, den, upstairs]))
            check(model.pairGroupTitle == "Fire TVs to pair", "Fire TVs only: as before")
            model.discover()
            backend.answerDiscovery(network([roku, den, samsung]))
            check(model.pairGroupTitle == "TVs to pair", "mixed")
            check(model.stepOneRows == [.tv(0), .pairGroup], "both folded into one group")
        }

        test("picking an AirPlay TV to pair: the PIN card, then it starts") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([roku, samsung]))
            model.togglePairList()
            model.pick(2)
            check(model.step == .pairing && model.pairing?.title == "Pair AirPlay TV", "Pair AirPlay TV")
            check(backend.pairs.map(\.tv) == ["ap-samsung"] && backend.pairs.first?.pin == nil, "a PIN asked for")
            backend.pairs.removeFirst().done(.success(PairReply(pinShown: true)))
            "1234".forEach(model.typePIN)
            model.submitPIN()
            backend.pairs.removeFirst().done(.success(PairReply(paired: true)))
            check(backend.starts.map(\.tv) == ["ap-samsung"], "then Bloomberg starts on it")
            check(model.tvs.first { $0.id == "ap-samsung" }?.needsPairing == false, "no longer to pair")
        }

        test("pair_required from a start: PIN card, then the start again") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([lg]))
            model.advance()
            check(backend.starts.map(\.tv) == ["ap-lg"], "started")
            backend.starts.removeFirst().done(.failure(BackendError(message: "Pair first", code: "pair_required")))
            check(model.step == .pairing && model.pairing?.tv.id == "ap-lg", "the pairing card")
            check(model.pairing?.title == "Pair AirPlay TV" && model.pairing?.rokuAirPlay == false, "for the AirPlay TV")
            check(backend.pairs.count == 1 && backend.pairs[0].pin == nil, "a PIN asked for")
            backend.pairs.removeFirst().done(.success(PairReply(pinShown: true)))
            "4321".forEach(model.typePIN)
            model.submitPIN()
            check(backend.pairs.first?.pin == "4321", "the PIN went out")
            backend.pairs.removeFirst().done(.success(PairReply(paired: true)))
            check(backend.starts.map(\.tv) == ["ap-lg"], "started again")
            backend.starts.removeFirst().done(.success(Started(live: nil, via: "airplay")))
            check(model.nowPlaying?.session.via == "airplay" && model.nowPlaying?.unverified == true, "cast, unverified")
            check(model.nowPlaying?.switchedToApp == false, "no switch")
            check(model.tvs.first?.power == nil, "an AirPlay TV's power stays unknown")
        }

        test("the default is the Roku app: Enter, a click, a digit never cast") {
            for how in ["enter", "click", "digit"] {
                let (model, backend) = shown()
                backend.answerDiscovery(network([betaTheta, chapter]))
                switch how {
                case "enter": model.advance()
                case "click": model.chooseTV(0)
                default: model.pick(1)
                }
                check(backend.starts.map(\.tv) == ["beta"] && backend.starts.first?.airplay == false,
                      "\(how): the app on the Roku whose AirPlay is paired")
                backend.starts.removeFirst().done(.success(Started(live: true, via: "app")))
                check(model.nowPlaying?.session.via == "app" && model.nowPlaying?.switchedToApp == false, "\(how): via the app")
            }
            // Queued while TVs load, too.
            let (model, backend) = shown()
            model.advance()
            backend.answerDiscovery(network([betaTheta]))
            check(backend.starts.first?.airplay == false && backend.pairs.isEmpty, "queued Enter: the app, no PIN")
            _ = model
        }

        test("A on a Roku whose AirPlay is paired starts it over AirPlay") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([betaTheta, chapter]))
            model.airPlayKey()
            check(backend.starts.map(\.tv) == ["beta"] && backend.starts.first?.airplay == true, "b --airplay")
            check(backend.pairs.isEmpty, "no PIN")
            check(model.activity == .working("Starting over AirPlay…"), "says so while it starts")
            backend.starts.removeFirst().done(.success(Started(live: true, via: "airplay")))
            check(model.nowPlaying?.session.via == "airplay", "cast")
        }

        test("A on a Roku whose AirPlay isn't paired: its PIN, then it starts over AirPlay") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([chapter, roku]))
            check(model.tv?.id == "chapter", "Chapter Room highlighted")
            model.airPlayKey()
            check(backend.starts.isEmpty, "nothing starts yet")
            check(model.step == .pairing && model.pairing?.rokuAirPlay == true, "pairing its AirPlay")
            check(model.pairing?.title == "Pair AirPlay TV", "titled for AirPlay")
            check(backend.pairs.map(\.tv) == ["chapter"] && backend.pairs.first?.pin == nil, "a PIN asked of the Roku")
            backend.pairs.removeFirst().done(.success(PairReply(pinShown: true)))
            "1234".forEach(model.typePIN)
            model.submitPIN()
            backend.pairs.removeFirst().done(.success(PairReply(paired: true)))
            check(backend.starts.map(\.tv) == ["chapter"] && backend.starts.first?.airplay == true, "then b --airplay")
            check(model.step == .playing && model.pairing == nil, "Now playing")
            check(model.tvs.first?.airplayPaired == true, "its AirPlay is paired")
            check(model.tvs.first?.paired == nil && model.tvs.first?.needsPairing == false, "the Roku itself is untouched")
        }

        test("pair_required from b --airplay: PIN, then b --airplay again") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([betaTheta]))  // Paired as far as discovery knew.
            model.airPlayKey()
            backend.starts.removeFirst().done(.failure(BackendError(message: "Pair first", code: "pair_required")))
            check(model.step == .pairing && model.pairing?.rokuAirPlay == true, "the AirPlay pairing card")
            backend.pairs.removeFirst().done(.success(PairReply(pinShown: true)))
            "4321".forEach(model.typePIN)
            model.submitPIN()
            backend.pairs.removeFirst().done(.success(PairReply(paired: true)))
            check(backend.starts.count == 1 && backend.starts.first?.airplay == true, "started over AirPlay again")

            // The app's own start never asks for AirPlay pairing: pair_required there is the TV's.
            let (plain, plainBackend) = shown()
            plainBackend.answerDiscovery(network([lg]))
            plain.advance()
            check(plainBackend.starts.first?.airplay == false, "a pure AirPlay TV needs no flag")
            plainBackend.starts.removeFirst().done(.failure(BackendError(message: "Pair first", code: "pair_required")))
            check(plain.pairing?.rokuAirPlay == false, "its own pairing")
        }

        test("A does nothing without a Roku's AirPlay") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([roku, livingRoom, lg, offRoku]))
            for i in 0..<4 {
                model.tvIndex = i
                model.airPlayKey()
            }
            check(backend.pairs.isEmpty && backend.starts.isEmpty && model.step == .tvs,
                  "no AirPlay, a Fire TV, an AirPlay TV, offline: nothing")
            var offAir = betaTheta
            offAir.online = false
            model.discover()
            backend.answerDiscovery(network([offAir]))
            model.tvIndex = 0
            model.airPlayKey()
            check(backend.starts.isEmpty, "an offline Roku: nothing")
            model.discover()
            backend.answerDiscovery(network([chapter]))
            model.groupSelected = true
            model.airPlayKey()
            check(backend.pairs.isEmpty, "with the group highlighted: nothing")
        }

        test("the row's AirPlay button: that row's Roku over AirPlay") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([roku, betaTheta, chapter]))
            model.startAirPlay(at: 1)
            check(model.tv?.id == "beta" && backend.starts.first?.airplay == true, "Beta Theta over AirPlay")
            let (other, otherBackend) = shown()
            otherBackend.answerDiscovery(network([roku, chapter]))
            other.startAirPlay(at: 1)
            check(other.tv?.id == "chapter" && otherBackend.pairs.map(\.tv) == ["chapter"], "unpaired: its PIN first")
        }

        test("Now playing: switch a Roku between its app and AirPlay") {
            let (model, backend) = casting(on: betaTheta, via: "app")
            check(model.sourceSwitch == "Use AirPlay", "on the app: Use AirPlay")
            model.airPlayKey()
            check(backend.starts.map(\.tv) == ["beta"] && backend.starts.first?.airplay == true, "A: b --airplay")
            check(model.sourceSwitch == nil, "no switch while it starts")
            backend.starts.removeFirst().done(.success(Started(live: true, via: "airplay")))
            check(model.sourceSwitch == "Use Roku app", "casting: Use Roku app")
            model.switchSource()
            check(backend.starts.first?.airplay == false, "the button: b, the app")
            backend.starts.removeFirst().done(.success(Started(live: true, via: "app")))
            check(model.nowPlaying?.session.via == "app" && model.nowPlaying?.switchedToApp == false,
                  "on the app, by choice (not a fallback)")

            let (fell, fellBackend) = casting(on: betaTheta, via: "app")
            fell.nowPlaying?.switchedToApp = true
            check(fell.sourceSwitch == "Use AirPlay", "after a fallback: try AirPlay again")
            _ = fellBackend

            let (unpaired, unpairedBackend) = casting(on: chapter, via: "app")
            unpaired.switchSource()
            check(unpaired.step == .pairing && unpairedBackend.pairs.map(\.tv) == ["chapter"], "unpaired: its PIN first")
        }

        test("no source switch where there is no choice") {
            for (target, via) in [(roku, "app"), (lg, "airplay"), (livingRoom, nil)] as [(TV, String?)] {
                let (model, backend) = casting(on: target, via: via)
                check(model.sourceSwitch == nil, "\(target.id): none")
                model.airPlayKey()
                model.switchSource()
                check(backend.starts.isEmpty && backend.pairs.isEmpty, "\(target.id): A does nothing")
            }
        }

        test("a Roku's AirPlay paired after esc: marked, nothing starts") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([chapter]))
            model.airPlayKey()
            backend.pairs.removeFirst().done(.success(PairReply(pinShown: true)))
            "1234".forEach(model.typePIN)
            model.submitPIN()
            model.cancelPairing()
            backend.pairs.removeFirst().done(.success(PairReply(paired: true)))
            check(model.tvs.first?.airplayPaired == true, "marked paired")
            check(backend.starts.isEmpty && model.step == .tvs, "nothing started")
        }

        /// Now playing on `target` (`via`), its first level read (if any) still out.
        func casting(on target: TV, via: String?) -> (PickerModel, FakeBackend) {
            let (model, backend) = shown()
            backend.answerDiscovery(network([target]))
            backend.sessions.removeLast()(.success(SessionReply(network: "test", session: bloomberg(on: target, via: via),
                                                                status: "playing", live: target.isAirPlay ? nil : true)))
            return (model, backend)
        }

        test("an AirPlay TV's remote: play/pause and Stop, nothing else") {
            let (model, backend) = casting(on: lg, via: "airplay")
            check(model.step == .playing && model.nowPlaying?.session.tv == "ap-lg", "Now playing")
            check(backend.audios.isEmpty && model.shownAudio == nil, "no level asked for or shown")
            check(!model.available(.volumeUp) && !model.available(.volumeDown) && !model.available(.mute)
                  && !model.available(.home), "volume, mute and home are off")
            check(model.available(.play) && model.available(.power), "play/pause and Stop are on")
            model.press(.volumeUp)
            model.press(.volumeDown)
            model.press(.mute)
            model.press(.home)
            model.startHold(.volumeUp)
            model.endHold()
            model.setVolume(40)
            check(backend.controls.isEmpty && backend.adjusts.isEmpty, "none of them sends anything")
            model.press(.play)
            check(backend.controls.map(\.command) == [["play"]], "play/pause goes out")
            backend.controlDones.removeFirst()(.success(()))
            model.press(.power)
            check(backend.controls.map(\.command) == [["play"], ["off"]], "Stop sends off at once")
            check(model.powerArmed == nil, "no confirm")
            backend.controlDones.removeFirst()(.success(()))
            check(model.nowPlaying == nil && model.step == .tvs, "the session is over")
            check(model.tvs.first?.power == nil, "its power stays unknown")
            model.press(.power)
            check(backend.controls.count == 2, "with nothing playing, nothing to stop")
        }

        test("⌘⌫ on an AirPlay TV stops at once too") {
            let (model, backend) = casting(on: lg, via: "airplay")
            model.requestPowerOff()
            check(backend.controls.map(\.command) == [["off"]] && model.powerArmed == nil, "off, unarmed")
        }

        test("a Roku showing an AirPlay cast keeps the whole remote") {
            let (model, backend) = casting(on: betaTheta, via: "airplay")
            check(backend.audios.map(\.tv) == ["beta"], "its level is read (ECP)")
            check(Remote.allCases.allSatisfy(model.available), "every button on")
            model.press(.power)
            check(backend.controls.isEmpty && model.powerArmed == "beta", "power asks twice, as before")
            model.press(.volumeUp)
            check(backend.adjusts.map(\.command) == [["vol", "+1"]], "volume goes out")
        }

        test("a start that fell back says it switched to the Roku app") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([betaTheta]))
            model.airPlayKey()
            check(backend.starts.first?.airplay == true, "asked for AirPlay")
            backend.starts.removeFirst().done(.success(Started(live: true, via: "app", fallback: true)))
            check(model.nowPlaying?.switchedToApp == true, "switched")
            check(model.nowPlaying?.session.via == "app", "via the app")
            check(model.nowPlaying?.status == "playing", "playing")
        }

        test("a cast that became the app (fallback, handoff) says so; a plain start doesn't") {
            let (model, backend) = casting(on: betaTheta, via: "airplay")
            check(model.nowPlaying?.switchedToApp == false, "on AirPlay")
            model.refresh()
            backend.sessions.removeLast()(.success(SessionReply(network: "test", session: bloomberg(on: betaTheta, via: "app"),
                                                                status: "playing", live: true)))
            check(model.nowPlaying?.switchedToApp == true && model.nowPlaying?.session.via == "app", "switched to the app")

            let (plain, plainBackend) = shown()
            plainBackend.answerDiscovery(network([chapter]))
            plain.advance()
            plainBackend.starts.removeFirst().done(.success(Started(live: true, via: "app")))
            check(plain.nowPlaying?.switchedToApp == false && plain.nowPlaying?.session.via == "app", "via the app, no switch")
        }

        test("sleep: an AirPlay cast on a Roku hands off, and sleep waits for it") {
            var done = 0
            let (model, backend) = casting(on: betaTheta, via: "airplay")
            model.sleepHandoff { done += 1 }
            check(backend.handoffs.count == 1 && done == 0, "tv handoff runs; sleep waits")
            backend.handoffs.removeFirst()(.success(HandoffReply(via: "app")))
            check(done == 1, "then sleep goes on, once")
            check(model.nowPlaying?.session.via == "app" && model.nowPlaying?.switchedToApp == true, "on the app now")

            let (failing, failingBackend) = casting(on: betaTheta, via: "airplay")
            done = 0
            failing.sleepHandoff { done += 1 }
            failingBackend.handoffs.removeFirst()(.failure(BackendError(message: "no")))
            check(done == 1 && failing.nowPlaying?.session.via == "airplay", "a failed handoff still lets sleep go on")
        }

        test("sleep: the backend decides, never what the picker remembers") {
            // Each of these may be stale (hidden, the picker stops checking): a cast could
            // have started from the CLI since. The backend's noop is what lets sleep on.
            let cases: [(String, () -> (PickerModel, FakeBackend))] = [
                ("a pure AirPlay TV's cast", { casting(on: lg, via: "airplay") }),
                ("a Roku already on the app", { casting(on: betaTheta, via: "app") }),
                ("a Fire TV session", { casting(on: livingRoom, via: nil) }),
                ("no session at all", {
                    let (model, backend) = shown()
                    backend.answerDiscovery(network([betaTheta]))
                    return (model, backend)
                }),
            ]
            for (what, make) in cases {
                let (model, backend) = make()
                let before = model.nowPlaying
                var done = 0
                model.sleepHandoff { done += 1 }
                check(backend.handoffs.count == 1 && done == 0, "\(what): tv handoff is asked")
                backend.handoffs.removeFirst()(.success(HandoffReply(noop: true)))
                check(done == 1, "\(what): its noop lets sleep go on, once")
                check(model.nowPlaying == before, "\(what): a noop changes nothing shown")
            }

            // Remembered: a Fire TV session; meanwhile `tv --tv beta b` cast via AirPlay.
            let (stale, staleBackend) = casting(on: livingRoom, via: nil)
            var done = 0
            stale.sleepHandoff { done += 1 }
            check(staleBackend.handoffs.count == 1, "the CLI's cast is still handed off")
            staleBackend.handoffs.removeFirst()(.success(HandoffReply(via: "app")))
            check(done == 1, "then sleep goes on")
            check(stale.nowPlaying?.switchedToApp == false, "the remembered Fire TV session isn't marked switched")
        }

        test("a session record that fell back says so when adopted (wake, relaunch)") {
            let backend = FakeBackend()
            let model = PickerModel(backend: backend)
            let record = decode(SessionReply.self, """
                {"network": "test", "session": {"tv": "beta", "app": "preset:bbtv", "via": "app", "fallback": true}}
                """)
            check(record?.session?.fallback == true && record?.session?.fellBack == true, "fallback decodes")
            model.boot(cached: record)
            check(model.nowPlaying?.switchedToApp == true, "adopted as switched to the Roku app")

            let plain = PickerModel(backend: FakeBackend())
            plain.boot(cached: SessionReply(network: "test", session: bloomberg(on: betaTheta, via: "app")))
            check(plain.nowPlaying?.switchedToApp == false, "a plain app session isn't")
            let cast = PickerModel(backend: FakeBackend())
            var airplay = bloomberg(on: betaTheta, via: "airplay")
            airplay.fallback = true  // Meaningless with via airplay.
            cast.boot(cached: SessionReply(network: "test", session: airplay))
            check(cast.nowPlaying?.switchedToApp == false, "a cast isn't")

            // And from a check, even with no AirPlay seen before it (the picker was relaunched).
            let (polled, polledBackend) = casting(on: betaTheta, via: "app")
            check(polled.nowPlaying?.switchedToApp == false, "via the app")
            polled.refresh()
            var fellBack = bloomberg(on: betaTheta, via: "app")
            fellBack.fallback = true
            polledBackend.sessions.removeLast()(.success(SessionReply(network: "test", session: fellBack,
                                                                      status: "playing", live: true)))
            check(polled.nowPlaying?.switchedToApp == true, "a check that says fallback shows the switch")
        }

        test("a session on an AirPlay TV adopted before discovery has no volume") {
            let backend = FakeBackend()
            let model = PickerModel(backend: backend)
            model.boot(cached: SessionReply(network: "test", session: bloomberg(on: lg, via: "airplay")))
            check(model.tv?.isAirPlay == true, "its stand-in is an AirPlay TV")
            check(!model.available(.volumeUp) && model.available(.play), "no volume")
        }

        // MARK: 7. Keys

        test("every key the handler acts on is in KeyTable, and every one listed is handled") {
            let handled = handlerTokens()
            check(handled.count == 3, "found the handler's three screens in Window.swift (\(handled.keys.sorted()))")
            for step in [Step.tvs, .playing, .pairing] {
                let name = "\(step)"
                let listed = KeyTable.tokens(step), cases = handled[name] ?? []
                let undescribed = cases.subtracting(listed), unhandled = listed.subtracting(cases)
                check(undescribed.isEmpty, "\(name): handled but not in KeyTable: \(undescribed.sorted())")
                check(unhandled.isEmpty, "\(name): in KeyTable but not handled: \(unhandled.sorted())")
            }
            check(!KeyTable.handles("⌘w", on: .tvs) && !KeyTable.handles("⌘q", on: .playing), "⌘W and ⌘Q stay the menu's")
            check(!KeyTable.handles("x", on: .tvs) && !KeyTable.handles("a", on: .pairing), "unlisted keys don't act")
            // Window.swift swallows these where they do nothing (as before the table), so no beep.
            let chords = Set([Step.tvs, .playing, .pairing].flatMap { KeyTable.tokens($0) }
                .filter { $0.hasPrefix("⌘") || $0.hasPrefix("⌃") })
            check(chords == ["⌘↑", "⌘↓", "⌘m", "⌘p", "⌘⇧h", "⌘⌫", "⌘r", "⌘←", "⌘[", "⌃n", "⌃p"], "the chords: \(chords.sorted())")
        }

        test("KeyTable: one entry per key; only ⌘ chords go unhinted") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([betaTheta, chapter]))
            for step in [Step.tvs, .playing, .pairing] {
                let entries = KeyTable.entries(step)
                let all = entries.flatMap { $0.keys + $0.aliases } + (KeyTable.unhinted[step] ?? [])
                check(all.count == Set(all).count, "\(step): no key listed twice")
                check(entries.allSatisfy { !$0.keys.isEmpty && !$0.cap(model).isEmpty }, "\(step): every entry has a key and a cap")
                check((KeyTable.unhinted[step] ?? []).allSatisfy { $0.hasPrefix("⌘") }, "\(step): only ⌘ chords unhinted")
                // A plain key is an alias only of a hint that does the same thing.
                let plainAliases = entries.flatMap(\.aliases).filter { !$0.hasPrefix("⌘") && !$0.hasPrefix("⌃") }
                check(Set(plainAliases).isSubset(of: ["→", "l", "j", "k", "tab", "⇧tab", "⌫", "←"]), "\(step): \(plainAliases)")
            }
        }

        func bar(_ model: PickerModel) -> [String] { KeyTable.bar(model).map { "\($0.cap) \($0.label)" } }

        test("the TV list's bar has every key that does something") {
            let (loading, loadingBackend) = shown()
            check(bar(loading) == ["↩ Play", "1–9 Pick", "R Refresh", "esc Close"], "loading: \(bar(loading))")
            let asked = loadingBackend.discovers.count
            loading.retry()
            check(loadingBackend.discovers.count == asked + 1, "R while loading asks again")
            loading.pick(2)
            loadingBackend.answerDiscovery(network([roku, tv("second")]))
            check(loadingBackend.starts.map(\.tv) == ["second"], "a digit while loading plays that TV once they're in")

            let (failed, failedBackend) = shown()
            failedBackend.discovers.removeLast()(.failure(BackendError(message: "no")))
            check(bar(failed) == ["R Retry", "esc Close"], "failed: \(bar(failed))")

            let (list, listBackend) = shown()
            listBackend.answerDiscovery(network([betaTheta, roku, livingRoom, den]))
            check(bar(list) == ["↩ Play", "1–3 Pick", "↑↓ Move", "P Turn off", "A AirPlay", "F Favorite", "H Hide", "R Refresh", "esc Close"],
                  "a Roku with AirPlay: \(bar(list))")
            list.move(.down)
            check(bar(list) == ["↩ Play", "1–3 Pick", "↑↓ Move", "P Turn off", "F Favorite", "H Hide", "R Refresh", "esc Close"],
                  "a plain Roku: \(bar(list))")
            list.move(.down)
            check(!bar(list).contains("A AirPlay"), "a Fire TV: no A")
            list.move(.down)
            check(bar(list) == ["↩ Show", "↑↓ Move", "R Refresh", "esc Close"], "the group: \(bar(list))")

            let (off, offBackend) = shown()
            offBackend.answerDiscovery(network([tv("off", power: "PowerOff"), tv("gone", online: false)]))
            check(bar(off).contains("P Turn on"), "an off Roku: \(bar(off))")
            off.move(.down)
            check(!bar(off).contains { $0.hasPrefix("P ") || $0.hasPrefix("A ") }, "an offline TV: no P or A: \(bar(off))")
        }

        test("Now playing's bar has the whole remote, A with the switch's words") {
            let (app, _) = casting(on: betaTheta, via: "app")
            check(bar(app) == ["↑↓ Volume", "M Mute", "space Play/Pause", "P Turn off", "⇧⌘H Home", "A Use AirPlay",
                               "← Change TV", "esc Close"], "a Roku on the app: \(bar(app))")
            let (cast, _) = casting(on: betaTheta, via: "airplay")
            check(bar(cast).contains("A Use Roku app"), "a Roku casting: \(bar(cast))")
            let (plain, _) = casting(on: roku, via: "app")
            check(!bar(plain).contains { $0.hasPrefix("A ") }, "no switch, no A: \(bar(plain))")
            let (pure, _) = casting(on: lg, via: "airplay")
            check(bar(pure) == ["space Play/Pause", "P Stop", "← Change TV", "esc Close"], "an AirPlay TV: \(bar(pure))")
        }

        test("pairing's bar is as it was") {
            let (pairing, pairingBackend) = shown()
            pairingBackend.answerDiscovery(network([chapter]))
            pairing.airPlayKey()
            check(bar(pairing) == ["0–9 PIN", "↩ Pair", "R New PIN", "esc Back"], "pairing: \(bar(pairing))")
        }

        // MARK: 8. Apple TV

        test("an Apple TV from discovery: its kind, its pairing, its AirPlay") {
            let json = """
            {"network":"n","tvs":[{"id":"atv-6ac6a5fdedbf","name":"Iron Dome","model":"AppleTV18,1","host":"192.168.2.229",
             "power":null,"online":true,"last_used":false,"kind":"appletv","paired":false,"needs":"pair","adb":null,
             "airplay":{"id":"6ac6a5fdedbf","paired":false}}]}
            """
            let found = decode(Discovery.self, json)
            let tv = found?.tvs.first
            check(tv?.isAppleTV == true && tv?.isRoku == false && tv?.kindName == "Apple TV", "an Apple TV, not a Roku")
            check(tv?.needsPairing == true && tv?.twoWays == true && tv?.airplayToPair == true, "to pair, AirPlay to pair")
            check(tv?.isOff == false && tv?.powerKnown == false, "power unknown, never \"Turn on\"")
            check(decode(PairReply.self, #"{"ok":true,"paired":false,"pin_shown":true,"step":"airplay"}"#)?.nextPIN == true,
                  "a second PIN reads as one")
            check(decode(PairReply.self, #"{"ok":true,"paired":true,"airplay_paired":false}"#)
                  == PairReply(paired: true, airplayPaired: false), "the last answer")
        }

        test("an Apple TV still to pair is never the default; it waits in Apple TVs to pair") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([ironDome], default: ironDome.id))
            check(model.tv == nil && model.groupSelected, "nothing highlighted but the group")
            check(model.pairGroupTitle == "Apple TVs to pair", model.pairGroupTitle)
            model.advance()
            check(model.pairListOpen && backend.pairs.isEmpty, "Enter opens the group, pairs nothing")
            let (other, otherBackend) = shown()
            otherBackend.answerDiscovery(network([ironDome, roku], default: ironDome.id))
            check(other.tv?.id == "roku", "the Roku is the default")
            other.pick(2)  // Its number is past the Roku's only while the group is open.
            check(otherBackend.pairs.isEmpty && otherBackend.starts.isEmpty, "a digit never pairs it")
            other.airPlayKey()
            check(otherBackend.pairs.isEmpty, "A never pairs it either")
        }

        func pairDome() -> (PickerModel, FakeBackend) {
            let (model, backend) = shown()
            backend.answerDiscovery(network([roku, ironDome]))
            model.togglePairList()
            model.chooseTV(1)
            return (model, backend)
        }

        test("pairing an Apple TV: two PINs in a row, then the Bloomberg app") {
            let (model, backend) = pairDome()
            check(model.step == .pairing && model.pairing?.title == "Pair Apple TV", "Pair Apple TV")
            check(backend.pairs.map(\.tv) == ["atv-iron"] && backend.pairs.first?.pin == nil, "asks for the first PIN")
            backend.pairs.removeFirst().done(.success(PairReply(pinShown: true, step: "companion")))
            check(model.pairing?.stage == "companion" && model.pairing?.firstOfTwo == true, "the first of two")
            check(model.pairing?.prompt.contains("1 of 2") == true, model.pairing?.prompt ?? "")
            "1234".forEach(model.typePIN)
            model.submitPIN()
            backend.pairs.removeFirst().done(.success(PairReply(pinShown: true, paired: false, step: "airplay")))
            check(model.step == .pairing && model.pairing?.second == true && model.pairing?.pin == ""
                  && model.pairing?.phase == .ready, "the card stays, empty, for the second PIN")
            check(model.pairing?.typeHint == "Enter the second code (AirPlay), then press Return.", model.pairing?.typeHint ?? "")
            check(model.pairing?.title == "Pair Apple TV" && model.pairing?.prompt.contains("2 of 2") == true, "2 of 2")
            check(model.tvs[1].needsPairing == false, "the TV itself is paired already")
            check(backend.starts.isEmpty, "nothing starts between the two")
            "9999".forEach(model.typePIN)
            model.submitPIN()
            backend.pairs.removeFirst().done(.failure(BackendError(message: "no", code: "bad_pin")))
            check(model.pairing?.wrong == true && model.pairing?.second == true, "a wrong second PIN: still the second")
            "5678".forEach(model.typePIN)
            model.submitPIN()
            check(backend.pairs.last?.pin == "5678", "the second PIN goes to the same pair command")
            backend.pairs.removeFirst().done(.success(PairReply(paired: true, airplayPaired: true)))
            check(model.pairing == nil && backend.starts.map(\.tv) == ["atv-iron"] && backend.starts.first?.airplay == false,
                  "then Bloomberg on its app")
            check(model.tvs[1].airplayPaired, "its AirPlay marked paired")
        }

        test("an Apple TV with only one PIN to give (its AirPlay paired already) pairs in one") {
            var dome = ironDome
            dome.airplay?.paired = true
            let (model, backend) = shown()
            backend.answerDiscovery(network([roku, dome]))
            model.togglePairList()
            model.chooseTV(1)
            backend.pairs.removeFirst().done(.success(PairReply(pinShown: true, step: "companion")))
            check(model.pairing?.firstOfTwo == false && model.pairing?.prompt.contains("of 2") == false, "no 1 of 2")
            "1234".forEach(model.typePIN)
            model.submitPIN()
            backend.pairs.removeFirst().done(.success(PairReply(paired: true, airplayPaired: true)))
            check(backend.starts.map(\.tv) == ["atv-iron"], "starts")
        }

        test("esc after an Apple TV's first PIN: it stays paired, nothing starts") {
            let (model, backend) = pairDome()
            backend.pairs.removeFirst().done(.success(PairReply(pinShown: true, step: "companion")))
            "1234".forEach(model.typePIN)
            model.submitPIN()
            model.cancelPairing()
            backend.pairs.removeFirst().done(.success(PairReply(pinShown: true, paired: false, step: "airplay")))
            check(model.tvs.first { $0.id == "atv-iron" }?.needsPairing == false, "paired")
            check(model.tvs.first { $0.id == "atv-iron" }?.airplayPaired == false, "its AirPlay not")
            check(backend.starts.isEmpty && model.step == .tvs, "nothing starts")
        }

        test("an Apple TV plays on its Bloomberg app by default; A casts, and switches back") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([pairedDome, roku]))
            check(model.tv?.id == "atv-iron", "a paired Apple TV can be the default")
            check(bar(model).contains("A AirPlay") && bar(model).contains("P Turn off"), "list bar: \(bar(model))")
            model.advance()
            check(backend.starts.last?.airplay == false, "Enter: its app")
            backend.starts.removeFirst().done(.success(Started(live: true, via: "app")))
            check(model.nowPlaying?.session.via == "app" && model.sourceSwitch == "Use AirPlay", "Use AirPlay")
            model.airPlayKey()
            check(backend.starts.last?.airplay == true, "A: b --airplay")
            backend.starts.removeFirst().done(.success(Started(live: nil, via: "airplay")))
            check(model.nowPlaying?.status == "unverified" && model.sourceSwitch == "Use Bloomberg app", "\(String(describing: model.sourceSwitch))")
            check(bar(model).contains("A Use Bloomberg app"), "bar: \(bar(model))")
            model.airPlayKey()
            check(backend.starts.last?.airplay == false, "back to the app")
            backend.starts.removeFirst().done(.success(Started(live: true, via: "app", fallback: true)))
            check(model.ack == "Bloomberg TV is on, on the Bloomberg app", model.ack ?? "")
        }

        test("A on an Apple TV whose AirPlay isn't paired: its AirPlay PIN, then the cast") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([halfDome]))
            model.airPlayKey()
            check(model.step == .pairing && model.pairing?.rokuAirPlay == true && model.pairing?.title == "Pair Apple TV",
                  "pairing its AirPlay")
            check(model.pairing?.prompt.hasPrefix("Pairing AirPlay on iron") == true, model.pairing?.prompt ?? "")
            backend.pairs.removeFirst().done(.success(PairReply(pinShown: true, step: "airplay")))
            "1234".forEach(model.typePIN)
            model.submitPIN()
            backend.pairs.removeFirst().done(.success(PairReply(paired: true, airplayPaired: true)))
            check(backend.starts.map(\.airplay) == [true], "then over AirPlay")
        }

        test("an Apple TV that forgot the Mac (pair_required): its PINs, then the start again") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([pairedDome]))
            model.advance()
            backend.starts.removeFirst().done(.failure(BackendError(message: "Pair first", code: "pair_required")))
            check(model.step == .pairing && model.pairing?.rokuAirPlay == false, "the pairing card")
            backend.pairs.removeFirst().done(.success(PairReply(pinShown: true, step: "companion")))
            "1234".forEach(model.typePIN)
            model.submitPIN()
            backend.pairs.removeFirst().done(.success(PairReply(paired: true, airplayPaired: true)))
            check(backend.starts.map(\.airplay) == [false], "the app again")
        }

        test("app_missing: the CLI's words, back on the list") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([pairedDome]))
            model.advance()
            backend.starts.removeFirst().done(.failure(BackendError(message: "Install Bloomberg on Iron Dome from the App Store",
                                                                    code: "app_missing")))
            check(model.activity == .failed("Install Bloomberg on Iron Dome from the App Store") && model.step == .tvs,
                  "\(model.activity)")
        }

        test("an Apple TV's remote: no mute, no level read; volume until it says unsupported") {
            let (model, backend) = casting(on: pairedDome, via: "app")
            check(!model.available(.mute) && model.available(.volumeUp) && model.available(.home) && model.available(.power),
                  "mute off, the rest on")
            check(bar(model) == ["↑↓ Volume", "space Play/Pause", "P Turn off", "⇧⌘H Home", "A Use AirPlay",
                                 "← Change TV", "esc Close"], "bar: \(bar(model))")
            check(backend.audios.isEmpty && model.shownAudio == nil, "no level asked of it, none shown")
            model.press(.mute)
            check(backend.controls.isEmpty && backend.adjusts.isEmpty, "M does nothing")
            model.press(.volumeUp)
            check(backend.adjusts.map(\.command) == [["vol", "+1"]], "vol +1")
            backend.adjusts.removeFirst().done(.success(nil))
            check(model.ack == "Volume up" && model.available(.volumeUp), "said so; still offered")
            model.press(.volumeDown)
            backend.adjusts.removeFirst().done(.failure(BackendError(message: "Volume isn’t available on Iron Dome", code: "unsupported")))
            check(!model.available(.volumeUp) && !model.available(.volumeDown), "then no volume on it")
            check(model.activity == .failed("Volume isn’t available on Iron Dome"), "with its words")
            check(!bar(model).contains("↑↓ Volume"), "nor its hint: \(bar(model))")
            model.press(.volumeUp)
            check(backend.adjusts.isEmpty, "↑ does nothing now")
            let (other, _) = casting(on: roku, via: "app")
            check(other.available(.volumeUp), "a Roku keeps its volume")
        }

        test("an Apple TV session adopted before discovery: an Apple TV stand-in") {
            let model = PickerModel(backend: FakeBackend())
            model.boot(cached: SessionReply(network: "test", session: bloomberg(on: pairedDome, via: "app")))
            check(model.tv?.isAppleTV == true && !model.available(.mute), "no mute meanwhile")
        }

        // MARK: 9. Favorites and hidden TVs

        func flagged(_ id: String, favorite: Bool = false, hidden: Bool = false, lastUsed: Bool = false) -> TV {
            var t = tv(id, lastUsed: lastUsed)
            t.favorite = favorite
            t.hidden = hidden
            return t
        }
        func names(_ model: PickerModel) -> [String] {
            model.stepOneRows.map { row in
                switch row {
                case .tv(let i): return model.tvs[i].id
                case .pairGroup: return "[to pair]"
                case .hiddenGroup: return "[hidden]"
                }
            }
        }

        test("favorite and hidden come from discovery") {
            let found = decode(Discovery.self, #"{"tvs":[{"id":"a","favorite":true,"hidden":false},{"id":"b","hidden":true},{"id":"c"}]}"#)
            check(found?.tvs.map(\.favorite) == [true, false, false] && found?.tvs.map(\.hidden) == [false, true, false], "decoded, default false")
            check(decode(FlagReply.self, #"{"ok":true,"tv":"a","name":"A","favorite":false,"hidden":true}"#)
                  == FlagReply(tv: "a", favorite: false, hidden: true), "the fav/hide answer")
        }

        test("favorites first; hidden TVs fold into Hidden, last, without numbers") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([tv("one"), flagged("gone", hidden: true), flagged("star", favorite: true), den,
                                             flagged("away", hidden: true)]))
            check(names(model) == ["star", "one", "[to pair]", "[hidden]"], "\(names(model))")
            check(model.numbered.map { model.tvs[$0].id } == ["star", "one"], "1 and 2 are the visible TVs")
            model.toggleHiddenList()
            check(names(model) == ["star", "one", "[to pair]", "[hidden]", "gone", "away"], "open: \(names(model))")
            check(model.numbered.map { model.tvs[$0].id } == ["star", "one"], "hidden rows never take a number")
            model.pick(3)
            check(backend.starts.isEmpty, "3 picks nothing")
        }

        test("the default: last used unless hidden, else the first favorite; never a hidden TV") {
            let used = PickerModel.defaultIndex(network([tv("a"), flagged("fav", favorite: true), flagged("last", lastUsed: true)]))
            check(used == 2, "last used")
            let hiddenLast = PickerModel.defaultIndex(network([tv("a"), flagged("fav", favorite: true),
                                                              flagged("last", hidden: true, lastUsed: true)]))
            check(hiddenLast == 1, "last used is hidden: the favorite")
            check(PickerModel.defaultIndex(network([flagged("x", hidden: true)], default: "x")) == nil, "never a hidden one, even the default")
            let (model, backend) = shown()
            backend.answerDiscovery(network([flagged("x", hidden: true), flagged("y", hidden: true)]))
            check(model.tv == nil && model.hiddenSelected, "all hidden: the Hidden group is highlighted")
            model.advance()
            check(model.hiddenListOpen && backend.starts.isEmpty, "Enter opens it, starts nothing")
            model.move(.down)
            check(model.tv?.id == "x", "↓ reaches its first TV")
            model.advance()
            check(backend.starts.map(\.tv) == ["x"], "picked from the open group, it plays")
        }

        test("F favorites the highlighted TV at once; the CLI's answer settles it") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([tv("a", lastUsed: true), tv("b")]))
            model.move(.down)
            check(model.tv?.id == "b" && bar(model).contains("F Favorite") && bar(model).contains("H Hide"), "bar: \(bar(model))")
            model.toggleFavorite()
            check(backend.marks.map { "\($0.tv) \($0.flag.rawValue) \($0.on)" } == ["b fav true"], "tv fav on")
            check(names(model) == ["b", "a"] && model.tv?.id == "b", "starred, on top, still highlighted")
            check(bar(model).contains("F Unfavorite"), "F now unfavorites")
            backend.marks.removeFirst().done(.success(FlagReply(tv: "b", favorite: true, hidden: false)))
            check(model.tvs.first { $0.id == "b" }?.favorite == true && model.activity == .idle, "kept")
        }

        test("H hides the highlighted TV: the next row takes the highlight") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([tv("a", lastUsed: true), tv("b"), tv("c")]))
            model.toggleHidden()
            check(backend.marks.first?.flag == .hidden && backend.marks.first?.on == true, "tv hide on")
            check(names(model) == ["b", "c", "[hidden]"] && model.tv?.id == "b", "folded away; b highlighted: \(names(model))")
            model.move(.down)
            model.toggleHidden()
            check(model.tv?.id == "b" && names(model) == ["b", "[hidden]"], "the last row hidden: the one before")
            backend.marks.removeAll()
            let (fav, favBackend) = shown()
            favBackend.answerDiscovery(network([flagged("s", favorite: true), tv("t")]))
            fav.toggleHidden()
            check(fav.tvs.first { $0.id == "s" }?.favorite == false, "hiding a favorite unfavorites it")
        }

        test("a refused change goes back, and says why") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([tv("a", lastUsed: true), tv("b")]))
            model.toggleHidden()
            check(model.tvs.first { $0.id == "a" }?.hidden == true, "hidden at once")
            backend.marks.removeFirst().done(.failure(BackendError(message: "Couldn’t save it")))
            check(model.tvs.first { $0.id == "a" }?.hidden == false && names(model) == ["a", "b"], "back in the list")
            check(model.activity == .failed("Couldn’t save it"), "with the CLI's words")
            check(model.tv?.id == "b", "the highlight stayed on b")
            model.toggleFavorite()
            model.toggleFavorite()
            check(backend.marks.count == 1 && backend.marks.first?.on == true, "one at a time: fav on goes first")
            check(model.tvs.first { $0.id == "b" }?.favorite == false, "shown as the last press left it")
            backend.marks.removeFirst().done(.success(FlagReply(tv: "b", favorite: true, hidden: false)))
            check(model.tvs.first { $0.id == "b" }?.favorite == false, "fav on's answer doesn't undo the off still to go")
            check(backend.marks.count == 1 && backend.marks.first?.on == false, "then fav off")
            backend.marks.removeFirst().done(.success(FlagReply(tv: "b", favorite: false, hidden: false)))
            check(model.tvs.first { $0.id == "b" }?.favorite == false && backend.marks.isEmpty, "settled, in order")
            model.toggleFavorite()
            model.toggleHidden()
            backend.marks.removeFirst().done(.failure(BackendError(message: "no")))
            check(backend.marks.isEmpty, "a refusal drops what waited behind it for that TV")
            check(model.tvs.first { $0.id == "b" }.map { !$0.favorite && !$0.hidden } == true, "b back to before both")
        }

        test("unhiding from the open Hidden group; favoriting a hidden TV unhides it") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([tv("a"), flagged("h", hidden: true), flagged("k", hidden: true)]))
            model.toggleHiddenList()
            model.move(.down)
            model.move(.down)
            check(model.tv?.id == "h" && bar(model).contains("H Unhide") && bar(model).contains("F Favorite"), "bar: \(bar(model))")
            model.toggleHidden()
            check(names(model) == ["a", "h", "[hidden]", "k"] && model.tv?.id == "h", "back in the list, still highlighted")
            model.toggleFavorite(at: model.tvs.firstIndex { $0.id == "k" }!)
            check(names(model) == ["k", "a", "h"], "k: favorite, unhidden, on top: \(names(model))")
            check(backend.marks.map(\.flag) == [.hidden], "one at a time")
            backend.marks.removeFirst().done(.success(FlagReply(tv: "h", favorite: false, hidden: false)))
            check(backend.marks.map(\.flag) == [.favorite], "then the next")
        }

        test("Hidden and its group close: H on a hidden TV's group does nothing; F/H only on a TV") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([flagged("x", hidden: true), tv("y")]))
            model.move(.down)
            check(model.hiddenSelected, "on the group")
            model.toggleHidden()
            model.toggleFavorite()
            check(backend.marks.isEmpty && !bar(model).contains { $0.hasPrefix("F ") || $0.hasPrefix("H ") }, "nothing to flag")
        }

        test("a mark refused during a start doesn't touch the start") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([tv("a", lastUsed: true), tv("b")]))
            model.toggleFavorite()
            model.advance()
            check(model.starting, "starting")
            backend.marks.removeFirst().done(.failure(BackendError(message: "no")))
            check(model.activity.busy, "still starting, no error over it")
            model.advance()
            check(backend.starts.count == 1, "no second start")
        }

        test("a group left empty: its header's highlight moves, and it closes") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([tv("a"), flagged("h", hidden: true)]))
            model.toggleHiddenList()
            model.move(.down)
            check(model.hiddenSelected, "the Hidden header")
            model.toggleHidden(at: 1)
            check(model.hiddenIndices.isEmpty && !model.hiddenListOpen, "the group is gone, closed")
            check(model.selectedRow.map { model.stepOneRows.contains($0) } == true && model.tv != nil, "a TV is highlighted: \(names(model))")
            backend.marks.removeFirst().done(.failure(BackendError(message: "no")))
            check(model.hiddenIndices == [1] && model.selectedRow.map { model.stepOneRows.contains($0) } == true, "rolled back, still on screen")
        }

        test("the hand-off after H skips a TV to pair") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([tv("a", lastUsed: true), den]))
            model.togglePairList()
            model.toggleHidden()
            check(model.tv?.id != "den", "not Den (to pair): \(String(describing: model.selectedRow))")
            check(model.groupSelected, "its group header instead")
            _ = backend
        }

        test("a discovery read before a mark was written doesn't undo it") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([tv("a", lastUsed: true), tv("b")]))
            model.discover()  // Out before the mark.
            model.toggleFavorite()
            backend.marks.removeFirst().done(.success(FlagReply(tv: "a", favorite: true, hidden: false)))
            backend.answerDiscovery(network([tv("a", lastUsed: true), tv("b")]))  // Read before the write.
            check(model.tvs.first { $0.id == "a" }?.favorite == true, "still a favorite")
            model.discover()  // Out after: it is the file's word.
            backend.answerDiscovery(network([tv("a", lastUsed: true), tv("b")]))
            check(model.tvs.first { $0.id == "a" }?.favorite == false, "a later discovery's word stands")
        }

        test("back from a session on a hidden TV: its group opens so the highlight shows") {
            let (model, backend) = shown()
            backend.answerDiscovery(network([tv("a"), flagged("h", hidden: true)]))
            model.adopt(bloomberg(on: flagged("h", hidden: true)), network: "test")
            check(model.step == .playing && model.tv?.id == "h", "playing on h")
            model.back()
            check(model.hiddenListOpen && model.tv?.id == "h" && model.selectedRow == .tv(1), "Hidden open, h highlighted")
            check(model.playableRow, "P/A act on a TV that is on screen")
        }

        Busy.clear()
        print("\(checks - failures)/\(checks) checks passed")
        exit(failures == 0 ? 0 : 1)
    }
}
