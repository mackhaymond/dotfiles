// The card itself, in the seasnet-vpn sign-in card's visual language: a popover
// material, a soft accent wash from the top, a gradient tile, 17-pt headings and
// 12-pt continuous rounded rows.
import AppKit
import SwiftUI

// MARK: - Look

enum Metrics {
    static let width: CGFloat = 420
    static func height(_ step: Step) -> CGFloat { step == .tvs ? 488 : 352 }
    static func size(_ step: Step) -> NSSize { NSSize(width: width, height: height(step)) }
}

extension Color {
    static func pair(_ light: UInt32, _ dark: UInt32) -> Color {
        func rgb(_ v: UInt32) -> NSColor {
            NSColor(srgbRed: CGFloat(v >> 16 & 255) / 255, green: CGFloat(v >> 8 & 255) / 255,
                    blue: CGFloat(v & 255) / 255, alpha: 1)
        }
        return Color(nsColor: NSColor(name: nil) {
            rgb($0.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? dark : light)
        })
    }
    static let accent = pair(0x6A2FC0, 0xB394F2)
    static let accentFill = pair(0x6A2FC0, 0x7B4BCB)
    static let live = pair(0xE0362C, 0xFF5147)
    static let online = pair(0x2FA84F, 0x3CC764)
}

struct Tile: View {
    var size: CGFloat
    var symbol = "play.tv.fill"
    var body: some View {
        RoundedRectangle(cornerRadius: size * 0.27, style: .continuous)
            .fill(LinearGradient(colors: [Color(red: 0.55, green: 0.33, blue: 0.88),
                                          Color(red: 0.33, green: 0.14, blue: 0.62)],
                                 startPoint: .top, endPoint: .bottom))
            .overlay(RoundedRectangle(cornerRadius: size * 0.27, style: .continuous)
                .strokeBorder(.white.opacity(0.22), lineWidth: 0.75))
            .overlay(Image(systemName: symbol)
                .font(.system(size: size * 0.46, weight: .medium)).foregroundStyle(.white))
            .frame(width: size, height: size)
            .shadow(color: .black.opacity(0.18), radius: size * 0.1, y: size * 0.04)
            .accessibilityHidden(true)
    }
}

struct KeyCap: View {
    let key: String
    var body: some View {
        Text(key).font(.system(size: 10.5, weight: .medium, design: .rounded)).foregroundStyle(.secondary)
            .padding(.horizontal, 5).frame(minWidth: 18, minHeight: 18)
            .background(RoundedRectangle(cornerRadius: 5, style: .continuous).fill(.primary.opacity(0.06)))
            .overlay(RoundedRectangle(cornerRadius: 5, style: .continuous).strokeBorder(.primary.opacity(0.1), lineWidth: 0.5))
            .fixedSize()
    }
}

struct Hints: View {
    let items: [(String, String)]
    var body: some View {
        HStack(spacing: 14) {
            ForEach(items.indices, id: \.self) { i in
                HStack(spacing: 5) {
                    KeyCap(key: items[i].0)
                    Text(items[i].1).font(.system(size: 11)).foregroundStyle(.secondary).fixedSize()
                }
            }
        }
        .frame(height: 28)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(items.map { "\($0.1): \($0.0)" }.joined(separator: ", "))
    }
}

/// A row's shared frame: quiet at rest, accent-tinted when highlighted.
struct RowBackground: ViewModifier {
    let selected: Bool
    var radius: CGFloat = 12
    func body(content: Content) -> some View {
        content
            .background(RoundedRectangle(cornerRadius: radius, style: .continuous)
                .fill(selected ? AnyShapeStyle(Color.accent.opacity(0.15)) : AnyShapeStyle(.primary.opacity(0.045))))
            .overlay(RoundedRectangle(cornerRadius: radius, style: .continuous)
                .strokeBorder(selected ? AnyShapeStyle(Color.accent.opacity(0.55)) : AnyShapeStyle(.primary.opacity(0.07)),
                              lineWidth: selected ? 1.25 : 1))
            .contentShape(RoundedRectangle(cornerRadius: radius, style: .continuous))
    }
}

/// The Bloomberg app's own artwork from the TV, or a stand-in until it has been fetched.
struct BloombergArt: View {
    let image: NSImage?
    var width: CGFloat = 128
    var radius: CGFloat = 14

    var body: some View {
        let height = (width * 0.75).rounded()
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        Group {
            if let image {
                Image(nsImage: image).resizable().interpolation(.high).aspectRatio(contentMode: .fill)
            } else {
                shape.fill(Color.black)
                    .overlay(VStack(spacing: 4) {
                        Image(systemName: "chart.line.uptrend.xyaxis").font(.system(size: height * 0.3, weight: .semibold))
                        Text("Bloomberg").font(.system(size: height * 0.16, weight: .bold))
                    }
                    .foregroundStyle(.white))
            }
        }
        .frame(width: width, height: height)
        .clipShape(shape)
        .overlay(shape.strokeBorder(.primary.opacity(0.09), lineWidth: 0.5))
        .accessibilityHidden(true)
    }
}

struct LiveBadge: View {
    var body: some View {
        HStack(spacing: 3) {
            Circle().fill(.white).frame(width: 4, height: 4)
            Text("LIVE").font(.system(size: 9, weight: .heavy)).tracking(0.4)
        }
        .foregroundStyle(.white)
        .padding(.horizontal, 5).frame(height: 15)
        .background(Capsule().fill(Color.live))
        .fixedSize()
    }
}

/// The small power control on a TV row: off (asks twice) when on, on when off.
struct PowerButton: View {
    let on: Bool
    let armed: Bool
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Image(systemName: "power").font(.system(size: 11, weight: .bold))
                if armed { Text("Press again").font(.system(size: 11.5, weight: .semibold)) }
            }
            .foregroundStyle(armed ? AnyShapeStyle(.white) : on ? AnyShapeStyle(Color.live) : AnyShapeStyle(.secondary))
            .padding(.horizontal, armed ? 10 : 0)
            .frame(minWidth: 26, minHeight: 26)
            .background(Capsule().fill(armed ? AnyShapeStyle(Color.live) : AnyShapeStyle(.primary.opacity(0.06))))
            .overlay(Capsule().strokeBorder(.primary.opacity(armed ? 0 : 0.1), lineWidth: 0.5))
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .help(on ? "Turn off the TV (P, twice)" : "Turn on the TV (P)")
        .accessibilityLabel(armed ? "Press again to turn off" : on ? "Turn off the TV" : "Turn on the TV")
    }
}

// MARK: - Rows

struct TVRow: View {
    let tv: TV
    let number: Int
    let selected: Bool
    let busy: Bool
    let armed: Bool
    let choose: () -> Void
    let power: () -> Void

    private var state: String {
        if !tv.online { return "Offline" }
        return tv.isOn ? "On" : "Off — will turn on"
    }

    var body: some View {
        HStack(spacing: 12) {
            RoundedRectangle(cornerRadius: 9, style: .continuous)
                .fill(Color.accent.opacity(selected ? 0.2 : 0.11))
                .frame(width: 34, height: 34)
                .overlay(Image(systemName: tv.isOn ? "tv.fill" : "tv").font(.system(size: 15, weight: .medium))
                    .foregroundStyle(Color.accent))
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(tv.name).font(.system(size: 13.5, weight: .semibold)).lineLimit(1)
                    Circle().fill(tv.online ? AnyShapeStyle(Color.online) : AnyShapeStyle(.clear))
                        .overlay(Circle().strokeBorder(tv.online ? AnyShapeStyle(.clear) : AnyShapeStyle(.tertiary), lineWidth: 1))
                        .frame(width: 7, height: 7)
                }
                Text([tv.model, state, tv.lastUsed ? "Last used" : nil].compactMap { $0 }.joined(separator: " · "))
                    .font(.system(size: 11.5)).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer(minLength: 0)
            if selected, tv.online, !busy { PowerButton(on: tv.isOn, armed: armed, action: power) }
            if number <= 9 { KeyCap(key: "\(number)") }
        }
        .padding(.horizontal, 10)
        .frame(height: 54)
        .modifier(RowBackground(selected: selected))
        .opacity(tv.online ? 1 : 0.6)
        .onTapGesture(perform: choose)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
    }
}

// MARK: - Remote

/// Remote buttons that act on the TV and leave the picker open. Volume repeats
/// while held, like the key.
struct ControlBar: View {
    @ObservedObject var model: PickerModel

    var body: some View {
        let tv = model.tv
        let usable = tv?.online == true
        let on = tv?.isOn == true
        let armed = tv != nil && model.powerArmed == tv?.id
        HStack(spacing: 2) {
            ForEach(Remote.allCases) { remote in
                RemoteButton(remote: remote, lit: model.flash == remote, armed: remote == .power && armed,
                             hides: model.hides,
                             label: remote == .power ? (armed ? "Confirm" : on ? "Turn off" : "Turn on") : remote.label,
                             tint: remote == .power && on ? Color.live : nil,
                             tip: remote == .power ? (on ? "Turn off the TV: press twice (⌘⌫)" : "Turn on the TV")
                                 : "\(remote.label) (\(remote.shortcut))") { repeating in
                    model.press(remote, repeating: repeating)
                }
                .disabled(remote == .power && model.starting)
                .opacity(remote == .power && model.starting ? 0.35 : 1)
                if remote == .power { Divider().frame(height: 26).padding(.horizontal, 2) }
            }
        }
        .opacity(usable ? 1 : 0.45)
        .allowsHitTesting(usable)
    }
}

struct RemoteButton: View {
    let remote: Remote
    let lit: Bool
    var armed = false
    /// The window's hide count: a hide while held ends the hold (no mouse-up comes).
    var hides = 0
    let label: String
    let tint: Color?
    let tip: String
    let press: (_ repeating: Bool) -> Void
    @State private var held = false
    @State private var timer: Timer?

    var body: some View {
        VStack(spacing: 3) {
            Image(systemName: remote.symbol).font(.system(size: 14, weight: .medium))
                .foregroundStyle(armed ? AnyShapeStyle(.white)
                                 : tint.map { AnyShapeStyle($0) } ?? AnyShapeStyle(lit ? .primary : .secondary))
                .frame(height: 18)
            Text(label).font(.system(size: 10, weight: armed ? .semibold : .medium))
                .foregroundStyle(armed ? AnyShapeStyle(.white) : AnyShapeStyle(lit ? .primary : .secondary))
                .lineLimit(1).fixedSize()
        }
        .frame(maxWidth: .infinity).frame(height: 46)
        .background(RoundedRectangle(cornerRadius: 10, style: .continuous)
            .fill(armed ? AnyShapeStyle(Color.live) : lit || held ? AnyShapeStyle(Color.accent.opacity(0.2)) : AnyShapeStyle(.clear)))
        .contentShape(Rectangle())
        .gesture(DragGesture(minimumDistance: 0)
            .onChanged { _ in
                guard !held else { return }
                held = true
                press(false)
                guard remote.repeats else { return }
                timer = Timer.scheduledTimer(withTimeInterval: 0.4, repeats: false) { _ in
                    let started = Date()  // A held button never runs away (a lost mouse-up, a hidden window).
                    timer = Timer.scheduledTimer(withTimeInterval: 0.15, repeats: true) { repeating in
                        guard held, Date().timeIntervalSince(started) < 6 else { return repeating.invalidate() }
                        press(true)
                    }
                }
            }
            .onEnded { _ in stop() })
        .onDisappear { stop() }
        .onChange(of: hides) { _, _ in stop() }
        .help(tip)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { press(false) }
    }

    private func stop() {
        held = false
        timer?.invalidate()
        timer = nil
    }
}

/// What is on: Bloomberg's artwork, LIVE, how it is going, where and since when, and
/// the remote right under it.
struct NowPlayingCard: View {
    @ObservedObject var model: PickerModel
    let nowPlaying: NowPlaying

    var body: some View {
        let session = nowPlaying.session
        let tvName = session.tvName ?? model.tv?.name ?? "the TV"
        let dim = nowPlaying.unreachable
        VStack(spacing: 12) {
            HStack(spacing: 16) {
                BloombergArt(image: model.icon, width: 128, radius: 14)
                    .overlay(alignment: .topLeading) { if nowPlaying.showsLive { LiveBadge().padding(7) } }
                    .overlay {
                        if nowPlaying.starting {
                            RoundedRectangle(cornerRadius: 14, style: .continuous).fill(.black.opacity(0.55))
                                .overlay(ProgressView().controlSize(.regular).environment(\.colorScheme, .dark))
                        }
                    }
                    .shadow(color: .black.opacity(0.16), radius: 6, y: 2)
                    .saturation(dim ? 0 : 1)
                    .opacity(dim ? 0.5 : 1)
                VStack(alignment: .leading, spacing: 5) {
                    Text(session.title).font(.system(size: 17, weight: .semibold)).lineLimit(2)
                        .opacity(dim ? 0.55 : 1)
                    status(tvName)
                    Text(["on \(tvName)", nowPlaying.starting ? nil : NowPlayingCard.since(session.started)]
                        .compactMap { $0 }.joined(separator: " · "))
                        .font(.system(size: 11.5)).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer(minLength: 0)
            }
            Divider().opacity(0.6)
            ControlBar(model: model)
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: 18, style: .continuous).fill(.primary.opacity(0.045)))
        .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(.primary.opacity(0.08), lineWidth: 1))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Now playing: \(session.title) on \(tvName)")
    }

    @ViewBuilder
    private func status(_ tvName: String) -> some View {
        if nowPlaying.starting {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                ProgressView().controlSize(.mini)
                Text(startingLabel).font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
                    .lineLimit(2).fixedSize(horizontal: false, vertical: true)
            }
        } else {
            switch nowPlaying.status {
            case "playing"?:
                label("play.fill", "Playing", Color.online)
            case "paused"?:
                label("pause.fill", "Paused", .secondary)
            case "unreachable"?:
                label("wifi.exclamationmark", "Can’t reach \(tvName)", .orange)
            default:
                label("dot.radiowaves.left.and.right", "On now", .secondary)
            }
        }
    }

    private var startingLabel: String {
        if case .working(let label) = model.activity { label } else { "Starting…" }
    }

    private func label(_ symbol: String, _ text: String, _ style: some ShapeStyle) -> some View {
        HStack(spacing: 5) {
            Image(systemName: symbol).font(.system(size: 10, weight: .bold))
            Text(text).font(.system(size: 12, weight: .medium)).lineLimit(1)
        }
        .foregroundStyle(style)
    }

    static func since(_ started: Double?) -> String? {
        guard let started, started > 0 else { return nil }
        let date = Date(timeIntervalSince1970: started)
        let time = date.formatted(date: .omitted, time: .shortened)
        return Calendar.current.isDateInToday(date) ? "since \(time)"
            : "since \(date.formatted(.dateTime.weekday(.abbreviated))) \(time)"
    }
}

struct Skeleton: View {
    var height: CGFloat = 54
    var body: some View {
        HStack(spacing: 12) {
            RoundedRectangle(cornerRadius: 9, style: .continuous).fill(.primary.opacity(0.07)).frame(width: 34, height: 34)
            VStack(alignment: .leading, spacing: 6) {
                Capsule().fill(.primary.opacity(0.08)).frame(width: 118, height: 9)
                Capsule().fill(.primary.opacity(0.05)).frame(width: 74, height: 7)
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 10)
        .frame(height: height)
        .modifier(RowBackground(selected: false))
        .accessibilityHidden(true)
    }
}

// MARK: - Card

struct Card: View {
    @ObservedObject var model: PickerModel
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(spacing: 0) {
            if model.step == .playing, let nowPlaying = model.nowPlaying {
                playing(nowPlaying)
            } else {
                tvs
            }
        }
        .padding(.horizontal, 20)
        .padding(.top, 26).padding(.bottom, 14)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(LinearGradient(colors: [Color.accent.opacity(0.16), Color.accent.opacity(0)],
                                   startPoint: .top, endPoint: .init(x: 0.5, y: 0.42)))
        .ignoresSafeArea()
        .animation(reduceMotion ? nil : .easeOut(duration: 0.16), value: model.step)
        .animation(reduceMotion ? nil : .easeOut(duration: 0.16), value: model.activity)
    }

    private func heading(_ title: String, _ detail: String) -> some View {
        VStack(spacing: 4) {
            Text(title).font(.system(size: 17, weight: .semibold)).accessibilityAddTraits(.isHeader)
            if !detail.isEmpty {
                Text(detail).font(.system(size: 13)).foregroundStyle(.secondary)
                    .multilineTextAlignment(.center).lineLimit(2).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    // MARK: Step 1

    private var tvsDetail: String {
        switch model.stepOne {
        case .loading: "Looking for TVs on this network…"
        case .failed: "Couldn’t look for TVs."
        case .loaded(let found) where found.tvs.isEmpty: "Looked on \(found.displayNetwork ?? "this network")"
        case .loaded(let found): "TVs on \(found.displayNetwork ?? "this network")"
        }
    }

    private var tvs: some View {
        Group {
            Tile(size: 52)
            heading("Bloomberg TV Live on…", tvsDetail).padding(.top, 14)
            Group {
                switch model.stepOne {
                case .loading:
                    VStack(spacing: 6) {
                        Skeleton()
                        Skeleton().opacity(0.6)
                        HStack(spacing: 8) {
                            ProgressView().controlSize(.small)
                            Text("Asking the network…").font(.system(size: 12)).foregroundStyle(.secondary)
                        }
                        .padding(.top, 14)
                    }
                    Spacer(minLength: 0)
                case .failed(let message):
                    nothing("No TVs found", message)
                case .loaded(let found) where found.tvs.isEmpty:
                    nothing("No TVs found", "Is the TV plugged in, and on the same Wi-Fi as this Mac?")
                case .loaded(let found):
                    ScrollViewReader { proxy in
                        ScrollView(.vertical) {
                            VStack(spacing: 6) {
                                ForEach(Array(found.tvs.enumerated()), id: \.element.id) { i, tv in
                                    TVRow(tv: tv, number: i + 1, selected: i == model.tvIndex,
                                          busy: model.starting, armed: model.powerArmed == tv.id,
                                          choose: { model.chooseTV(i) },
                                          power: { model.powerTV(at: i) })
                                        .id(tv.id)
                                }
                            }
                            .padding(1)
                        }
                        .scrollIndicators(.never)
                        .onChange(of: model.tvIndex) { _, index in
                            if found.tvs.indices.contains(index) { proxy.scrollTo(found.tvs[index].id) }
                        }
                        .onAppear {
                            if found.tvs.indices.contains(model.tvIndex) { proxy.scrollTo(found.tvs[model.tvIndex].id) }
                        }
                    }
                }
            }
            .padding(.top, 18)
            footer(hints: stepOneHints)
        }
    }

    private var stepOneHints: [(String, String)] {
        switch model.stepOne {
        case .loading: [("↩", "Play"), ("esc", "Close")]
        case .failed: [("R", "Retry"), ("esc", "Close")]
        case .loaded(let found) where found.tvs.isEmpty: [("R", "Retry"), ("esc", "Close")]
        case .loaded:
            [("↩", "Play"), ("1–\(min(9, max(1, model.tvs.count)))", "Pick")]
                + (model.tv?.online == true ? [("P", model.tv?.isOn == true ? "Turn off" : "Turn on")] : [])
                + [("esc", "Close")]
        }
    }

    private func nothing(_ title: String, _ detail: String) -> some View {
        VStack(spacing: 6) {
            Spacer(minLength: 0)
            Image(systemName: "tv.slash").font(.system(size: 34, weight: .light)).foregroundStyle(.tertiary)
                .accessibilityHidden(true)
            Text(title).font(.system(size: 14, weight: .semibold)).padding(.top, 6)
            Text(detail).font(.system(size: 12)).foregroundStyle(.secondary).multilineTextAlignment(.center)
                .lineLimit(4).fixedSize(horizontal: false, vertical: true).padding(.horizontal, 12)
            Button(action: model.retry) { Text("Retry").frame(minWidth: 90) }
                .buttonStyle(.bordered).controlSize(.large).buttonBorderShape(.capsule).padding(.top, 10)
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity)
    }

    // MARK: Now playing

    private func playing(_ nowPlaying: NowPlaying) -> some View {
        Group {
            ZStack {
                HStack {
                    Button(action: model.back) {
                        HStack(spacing: 4) {
                            Image(systemName: "chevron.left").font(.system(size: 11, weight: .semibold))
                            Text("TVs").font(.system(size: 12, weight: .medium))
                        }
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 10).frame(height: 28)
                        .background(Capsule().fill(.primary.opacity(0.06)))
                        .overlay(Capsule().strokeBorder(.primary.opacity(0.1), lineWidth: 0.5))
                        .contentShape(Capsule())
                    }
                    .buttonStyle(.plain).disabled(model.starting)
                    .help("Change TV (←)").accessibilityLabel("Change TV")
                    Spacer()
                }
                VStack(spacing: 2) {
                    Text(nowPlaying.starting ? "Starting…" : "Now playing").font(.system(size: 17, weight: .semibold))
                        .accessibilityAddTraits(.isHeader)
                    Text(playingDetail).font(.system(size: 12)).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            .frame(height: 40)
            NowPlayingCard(model: model, nowPlaying: nowPlaying).padding(.top, 16)
            Spacer(minLength: 0)
            footer(hints: [("↑↓", "Volume"), ("space", "Play/Pause"), ("←", "Change TV"), ("esc", "Close")])
        }
    }

    private var playingDetail: String {
        guard let tv = model.tv else { return "" }
        if !tv.online { return "\(tv.name) · Offline" }
        return tv.name
    }

    // MARK: Footer

    @ViewBuilder
    private func footer(hints: [(String, String)]) -> some View {
        Group {
            if case .failed(let message) = model.activity {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Image(systemName: "exclamationmark.triangle.fill").font(.system(size: 12)).foregroundStyle(.orange)
                    Text(message).font(.system(size: 12)).lineLimit(3).fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 12).padding(.vertical, 9)
                .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color.orange.opacity(0.13)))
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.orange.opacity(0.3), lineWidth: 1))
                .accessibilityElement(children: .combine)
            } else if let armed = model.powerArmed, let tv = model.tvs.first(where: { $0.id == armed }) {
                note("power", Color.live, "Press again to turn off \(tv.name)")
            } else if let ack = model.ack {
                note("checkmark.circle.fill", Color.online, ack)
            } else {
                Hints(items: hints)
            }
        }
        .padding(.top, 12)
    }

    private func note(_ symbol: String, _ tint: Color, _ text: String) -> some View {
        HStack(spacing: 6) {
            Image(systemName: symbol).foregroundStyle(tint)
            Text(text).foregroundStyle(.secondary)
        }
        .font(.system(size: 12, weight: .medium))
        .frame(height: 28)
        .accessibilityElement(children: .combine)
    }
}
