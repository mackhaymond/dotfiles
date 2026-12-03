// The card itself, in the seasnet-vpn sign-in card's visual language: a popover
// material, a soft accent wash from the top, a gradient tile, 17-pt headings and
// 12-pt continuous rounded rows.
import AppKit
import SwiftUI

// MARK: - Look

enum Metrics {
    static let width: CGFloat = 420
    /// The card's side margin (the hint bar's grid fits inside it).
    static let inset: CGFloat = 20

    /// The TV list keeps one height (its list scrolls, and the bar's lines don't change as
    /// the highlight moves). Now playing is exactly as tall as what it shows, card and bar,
    /// so the bar sits right under the card with nothing to spare at any TV (a meter or
    /// not, the switches on one line or two, a bar of two lines or four).
    static func height(_ model: PickerModel) -> CGFloat {
        switch model.step {
        case .tvs: 562
        case .pairing: 372
        case .playing: model.nowPlaying == nil ? 426 : measured(model)
        }
    }

    static func size(_ model: PickerModel) -> NSSize { NSSize(width: width, height: height(model)) }

    /// One offscreen hosting view, reused: lays the card out at the window's width with
    /// no filler and reads its height. Main thread only.
    nonisolated(unsafe) private static var sizer: NSHostingView<AnyView>?

    private static func measured(_ model: PickerModel) -> CGFloat {
        let root = AnyView(Card(model: model, measuring: true).frame(width: width))
        let view: NSHostingView<AnyView>
        if let sizer {
            view = sizer
            view.rootView = root
        } else {
            view = NSHostingView(rootView: root)
            sizer = view
        }
        let height = view.fittingSize.height.rounded(.up)
        view.rootView = AnyView(EmptyView())  // Not left watching the model.
        return height
    }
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

/// The hint bar (from KeyTable): every key the screen answers to, as a grid (HintGrid):
/// one group a line, caps and labels in columns that line up down the bar.
struct Hints: View {
    let grid: HintGrid

    var body: some View {
        VStack(alignment: .leading, spacing: HintMeasure.lineSpacing) {
            ForEach(grid.lines.indices, id: \.self) { i in line(grid.lines[i]) }
        }
        .fixedSize()
        // The block centered under the card: equal margins from its columns' real widths.
        .padding(.leading, grid.margin(in: HintMeasure.available))
        .frame(width: HintMeasure.available, alignment: .leading)
        .frame(minHeight: 28)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(grid.lines.flatMap { $0.compactMap { $0 } }.map { "\($0.label): \($0.cap)" }.joined(separator: ", "))
    }

    private func line(_ cells: [Hint?]) -> some View {
        HStack(spacing: HintGrid.spacing) {
            ForEach(cells.indices, id: \.self) { c in
                HStack(spacing: HintGrid.gap) {
                    Group {
                        if let hint = cells[c] { KeyCap(key: hint.cap) } else { Color.clear.frame(height: 18) }
                    }
                    .frame(width: grid.capWidths[c], alignment: .trailing)
                    Text(cells[c]?.label ?? "").font(.system(size: 11)).foregroundStyle(.secondary).fixedSize()
                        .frame(width: grid.labelWidths[c], alignment: .leading)
                }
            }
        }
        .frame(height: HintMeasure.lineHeight)
    }
}

/// The hint bar's sizes, outside the view so the window and --render can size for it.
enum HintMeasure {
    static let lineHeight: CGFloat = 24
    static let lineSpacing: CGFloat = 2

    /// The bar for this screen, laid out to the card's width.
    static func grid(_ model: PickerModel) -> HintGrid {
        HintGrid.layout(KeyTable.sections(model).flatMap(\.cells), columns: KeyTable.columns(model.step),
                        width: available, capWidth: capWidth, labelWidth: labelWidth)
    }

    /// The width the bar has: the card's, inside its margins.
    static var available: CGFloat { Metrics.width - 2 * Metrics.inset }

    static func height(lines: Int) -> CGFloat {
        CGFloat(max(1, lines)) * lineHeight + CGFloat(max(0, lines - 1)) * lineSpacing
    }

    // Measured as KeyCap and the label draw them (rounded up, a point spare). The same few
    // strings come up on every model change, so they're kept; main thread only.
    nonisolated(unsafe) private static var widths: [String: CGFloat] = [:]

    static func capWidth(_ cap: String) -> CGFloat {
        measure("cap:" + cap) {
            let base = NSFont.systemFont(ofSize: 10.5, weight: .medium)
            let font = base.fontDescriptor.withDesign(.rounded).flatMap { NSFont(descriptor: $0, size: 10.5) } ?? base
            return max(18, (cap as NSString).size(withAttributes: [.font: font]).width.rounded(.up) + 10)
        }
    }

    static func labelWidth(_ label: String) -> CGFloat {
        measure("label:" + label) {
            (label as NSString).size(withAttributes: [.font: NSFont.systemFont(ofSize: 11)]).width.rounded(.up) + 1
        }
    }

    private static func measure(_ key: String, _ width: () -> CGFloat) -> CGFloat {
        if let known = widths[key] { return known }
        let value = width()
        widths[key] = value
        return value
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

/// "AirPlay" beside a Roku's or Apple TV's name: its AirPlay is paired, ready for A.
struct AirPlayMark: View {
    var app = "Roku app"
    var body: some View {
        HStack(spacing: 2) {
            Image(systemName: "airplayvideo").font(.system(size: 8.5, weight: .bold))
            Text("AirPlay").font(.system(size: 9.5, weight: .semibold))
        }
        .foregroundStyle(Color.accent)
        .padding(.horizontal, 5).frame(height: 15)
        .background(Capsule().fill(Color.accent.opacity(0.12)))
        .fixedSize()
        .help("AirPlay is paired: A plays over AirPlay instead of the \(app)")
        .accessibilityLabel("AirPlay")
    }
}

/// The small button on a highlighted Roku or Apple TV that takes AirPlay (A): Bloomberg
/// over AirPlay instead of its app (its PIN first, when not yet paired).
struct AirPlayButton: View {
    let paired: Bool
    var app = "Roku app"
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            HStack(spacing: 4) {
                Image(systemName: "airplayvideo").font(.system(size: 10.5, weight: .semibold))
                Text("AirPlay").font(.system(size: 11.5, weight: .semibold))
            }
            .foregroundStyle(Color.accent)
            .padding(.horizontal, 9).frame(height: 26)
            .background(Capsule().fill(Color.accent.opacity(0.12)))
            .overlay(Capsule().strokeBorder(Color.accent.opacity(0.25), lineWidth: 0.5))
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .fixedSize()
        .help(paired ? "Play over AirPlay instead of the \(app) (A)" : "Pair AirPlay, then play over it (A)")
        .accessibilityLabel(paired ? "Play over AirPlay" : "Pair AirPlay and play over it")
    }
}

struct TVRow: View {
    let tv: TV
    let number: Int
    let selected: Bool
    let busy: Bool
    let armed: Bool
    let choose: () -> Void
    let power: () -> Void
    var airPlay: () -> Void = {}
    var favorite: () -> Void = {}
    var hide: () -> Void = {}

    /// The AirPlay button shows on the highlighted row; elsewhere a paired one's mark.
    private var offersAirPlay: Bool { selected && tv.online && !busy && tv.twoWays && !tv.needsPairing }

    /// Offline, not paired, on, off; nothing when the TV can't say (a Fire TV).
    private var state: String? {
        if !tv.online { return "Offline" }
        if tv.needsPairing { return "Not paired" }
        if !tv.powerKnown { return nil }
        return tv.isOn ? "On" : "Off — will turn on"
    }

    /// The model, and which kind it is when the model doesn't already say. An Apple TV's
    /// model is an identifier ("AppleTV18,1"): its kind says it better.
    private var detail: String {
        let model = tv.isAppleTV ? nil : tv.model
        let kind = tv.isFireTV || tv.isAppleTV || !(model ?? "").localizedCaseInsensitiveContains("roku") ? tv.kindName : nil
        return [model, kind, state, tv.lastUsed ? "Last used" : nil].compactMap { $0 }.joined(separator: " · ")
    }

    private var glyph: String {
        if tv.isAirPlay { return "airplayvideo" }
        if tv.isAppleTV { return tv.isOn ? "appletv.fill" : "appletv" }
        return tv.isFireTV ? (tv.isOn ? "tv.and.mediabox.fill" : "tv.and.mediabox") : (tv.isOn ? "tv.fill" : "tv")
    }

    var body: some View {
        HStack(spacing: 12) {
            RoundedRectangle(cornerRadius: 9, style: .continuous)
                .fill(Color.accent.opacity(selected ? 0.2 : 0.11))
                .frame(width: 34, height: 34)
                .overlay(Image(systemName: glyph).font(.system(size: 15, weight: .medium))
                    .foregroundStyle(Color.accent))
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(tv.name).font(.system(size: 13.5, weight: .semibold)).lineLimit(1)
                    Circle().fill(tv.online ? AnyShapeStyle(Color.online) : AnyShapeStyle(.clear))
                        .overlay(Circle().strokeBorder(tv.online ? AnyShapeStyle(.clear) : AnyShapeStyle(.tertiary), lineWidth: 1))
                        .frame(width: 7, height: 7)
                    if tv.favorite {
                        Image(systemName: "star.fill").font(.system(size: 9.5, weight: .semibold)).foregroundStyle(.yellow)
                            .help("A favorite on this network (F)").accessibilityLabel("Favorite")
                    }
                    if tv.airplayPaired, !offersAirPlay { AirPlayMark(app: tv.appName) }
                }
                Text(detail).font(.system(size: 11.5)).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer(minLength: 0)
            if selected, tv.hidden, !busy {
                // Inside the open Hidden group: bring it back (H).
                Button(action: hide) {
                    Label("Unhide", systemImage: "eye").font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(Color.accent)
                        .padding(.horizontal, 9).frame(height: 24)
                        .background(Capsule().fill(Color.accent.opacity(0.14))).contentShape(Capsule())
                }
                .buttonStyle(.plain).fixedSize().help("Show it in the list again (H)")
            } else if selected, tv.online, !busy {
                if tv.needsPairing {
                    Text("Pair ›").font(.system(size: 11.5, weight: .semibold)).foregroundStyle(Color.accent)
                        .padding(.horizontal, 9).frame(height: 24)
                        .background(Capsule().fill(Color.accent.opacity(0.14))).fixedSize()
                } else if !tv.isAirPlay {  // An AirPlay TV has no power to switch.
                    if offersAirPlay { AirPlayButton(paired: tv.airplayPaired, app: tv.appName, action: airPlay) }
                    PowerButton(on: !tv.isOff, armed: armed, action: power)
                }
            }
            if number <= 9 { KeyCap(key: "\(number)") }
        }
        .padding(.horizontal, 10)
        .frame(height: 54)
        .modifier(RowBackground(selected: selected))
        .opacity(tv.online ? 1 : 0.6)
        .onTapGesture(perform: choose)
        .contextMenu {
            Button(tv.favorite ? "Unfavorite" : "Favorite", systemImage: tv.favorite ? "star.slash" : "star", action: favorite)
            Button(tv.hidden ? "Unhide" : "Hide", systemImage: tv.hidden ? "eye" : "eye.slash", action: hide)
        }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
        .accessibilityAction(named: tv.favorite ? "Unfavorite" : "Favorite", favorite)
        .accessibilityAction(named: tv.hidden ? "Unhide" : "Hide", hide)
    }
}

/// "Fire TVs to pair (2)" (or "AirPlay TVs to pair", "TVs to pair"): unpaired Fire TVs
/// and AirPlay TVs (often someone else's) folded away at the end of the list.
struct PairGroupRow: View {
    var title = "Fire TVs to pair"
    var symbol = "tv.and.mediabox"
    let count: Int
    let open: Bool
    let selected: Bool
    let toggle: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: symbol).font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
            Text("\(title) (\(count))").font(.system(size: 12.5, weight: .medium)).foregroundStyle(.secondary)
            Spacer(minLength: 0)
            Image(systemName: "chevron.right").font(.system(size: 11, weight: .semibold)).foregroundStyle(.tertiary)
                .rotationEffect(.degrees(open ? 90 : 0))
        }
        .padding(.horizontal, 12)
        .frame(height: 36)
        .modifier(RowBackground(selected: selected, radius: 10))
        .onTapGesture(perform: toggle)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(title), \(count), \(open ? "open" : "closed")")
        .accessibilityAddTraits(.isButton)
    }
}

// MARK: - Pairing

/// The PIN boxes; a wrong PIN shakes them.
struct PinBoxes: View {
    let pin: String
    let active: Bool
    let wrong: Bool
    let misses: Int

    var body: some View {
        HStack(spacing: 10) {
            ForEach(0..<Pairing.length, id: \.self) { i in
                let digit = i < pin.count ? String(pin[pin.index(pin.startIndex, offsetBy: i)]) : ""
                let current = active && i == pin.count
                RoundedRectangle(cornerRadius: 11, style: .continuous)
                    .fill(.primary.opacity(0.05))
                    .overlay(RoundedRectangle(cornerRadius: 11, style: .continuous)
                        .strokeBorder(wrong ? AnyShapeStyle(Color.live.opacity(0.7))
                                      : current ? AnyShapeStyle(Color.accent) : AnyShapeStyle(.primary.opacity(0.12)),
                                      lineWidth: current || wrong ? 2 : 1))
                    .overlay {
                        if digit.isEmpty, current {
                            RoundedRectangle(cornerRadius: 1).fill(Color.accent).frame(width: 2, height: 24)
                        } else {
                            Text(digit).font(.system(size: 26, weight: .semibold, design: .rounded))
                        }
                    }
                    .frame(width: 52, height: 60)
            }
        }
        .modifier(Shake(amount: CGFloat(misses)))
        .animation(.linear(duration: 0.4), value: misses)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("PIN, \(pin.count) of \(Pairing.length) digits")
    }
}

struct Shake: GeometryEffect {
    var amount: CGFloat
    var animatableData: CGFloat {
        get { amount }
        set { amount = newValue }
    }
    func effectValue(size: CGSize) -> ProjectionTransform {
        ProjectionTransform(CGAffineTransform(translationX: 9 * sin(amount * .pi * 6), y: 0))
    }
}

struct PairingView: View {
    @ObservedObject var model: PickerModel
    let pairing: Pairing

    var body: some View {
        VStack(spacing: 0) {
            ZStack {
                HStack {
                    Button(action: model.cancelPairing) {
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
                    .buttonStyle(.plain).help("Back to TVs (esc)").accessibilityLabel("Back to TVs")
                    Spacer()
                }
                VStack(spacing: 2) {
                    Text(pairing.title).font(.system(size: 17, weight: .semibold)).accessibilityAddTraits(.isHeader)
                    Text(pairing.tv.name).font(.system(size: 12)).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            .frame(height: 40)
            VStack(spacing: 14) {
                Text(pairing.prompt)
                    .font(.system(size: 13)).foregroundStyle(.secondary).multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                PinBoxes(pin: pairing.pin, active: pairing.phase == .ready || pairing.phase == .asking,
                         wrong: pairing.wrong, misses: pairing.misses)
                    .opacity(pairing.phase == .checking ? 0.6 : 1)
                status.frame(minHeight: 32)
                Button(action: { model.requestPIN() }) {
                    Label("Show PIN again", systemImage: "arrow.clockwise").font(.system(size: 12, weight: .medium))
                }
                .buttonStyle(.bordered).controlSize(.regular).buttonBorderShape(.capsule)
                .disabled(pairing.phase == .asking || pairing.phase == .checking)
                .help("Ask the TV for a new PIN (R)")
            }
            .padding(.vertical, 16).padding(.horizontal, 14)
            .frame(maxWidth: .infinity)
            .background(RoundedRectangle(cornerRadius: 18, style: .continuous).fill(.primary.opacity(0.045)))
            .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(.primary.opacity(0.08), lineWidth: 1))
            .padding(.top, 14)
        }
    }

    @ViewBuilder
    private var status: some View {
        switch pairing.phase {
        case .asking where pairing.renewed:
            // A wrong PIN over AirPlay ends that attempt: a new PIN is on its way.
            note(spinner: true, "Wrong code. Asking the TV for a new one…", Color.live)
        case .asking:
            note(spinner: true, "Asking the TV to show a PIN…", .secondary)
        case .checking:
            note(spinner: true, "Checking the PIN…", .secondary)
        case .failed(let message):
            note(symbol: "exclamationmark.triangle.fill", message, .orange)
        case .ready:
            if pairing.wrong {
                note(symbol: "xmark.circle.fill", "That PIN didn’t match. Try again, or show a new one.", Color.live)
            } else if pairing.renewed {
                note(symbol: "xmark.circle.fill", pairing.typeHint, Color.live)
            } else {
                note(symbol: pairing.second ? "airplayvideo" : "keyboard", pairing.typeHint,
                     pairing.second ? AnyShapeStyle(Color.accent) : AnyShapeStyle(.secondary))
            }
        }
    }

    private func note(spinner: Bool = false, symbol: String? = nil, _ text: String, _ style: some ShapeStyle) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            if spinner { ProgressView().controlSize(.mini) }
            if let symbol { Image(systemName: symbol).font(.system(size: 11, weight: .semibold)) }
            Text(text).font(.system(size: 12, weight: .medium)).multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
        }
        .foregroundStyle(style)
    }
}

// MARK: - Remote

/// Remote buttons that act on the TV and leave the picker open. Volume repeats
/// while held, like the key (the model paces it).
struct ControlBar: View {
    @ObservedObject var model: PickerModel

    var body: some View {
        let tv = model.tv
        let usable = tv?.online == true
        // Unknown power (a Fire TV) offers "Turn off"; "Turn on" only when known off.
        let on = tv.map { !$0.isOff } ?? false
        let armed = tv != nil && model.powerArmed == tv?.id
        // An AirPlay TV: power stops the cast at once; volume, mute and home are off.
        let airplay = tv?.isAirPlay == true
        HStack(spacing: 2) {
            ForEach(Remote.allCases) { remote in
                let off = (remote == .power && model.starting) || !model.available(remote)
                RemoteButton(remote: remote, lit: model.flash == remote, armed: remote == .power && armed,
                             hides: model.hides,
                             label: remote == .power ? (airplay ? "Stop" : armed ? "Confirm" : on ? "Turn off" : "Turn on")
                                 : remote.label,
                             symbol: remote == .power && airplay ? "stop.fill" : nil,
                             tint: remote == .power && (on || airplay) ? Color.live : nil,
                             tip: remote == .power ? (airplay ? "Stop playing over AirPlay (P)"
                                                      : on ? "Turn off the TV: press twice (⌘⌫)" : "Turn on the TV")
                                 : !model.available(remote)
                                    ? "\(remote.label): not available \(airplay ? "over AirPlay" : "on \(tv?.name ?? "this TV")")"
                                 : "\(remote.label) (\(remote.shortcut))",
                             press: { model.startHold(remote) }, release: model.endHold)
                .disabled(off)
                .allowsHitTesting(!off)
                .opacity(off ? 0.35 : 1)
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
    /// In place of the remote's own symbol (an AirPlay TV's Stop).
    var symbol: String? = nil
    let tint: Color?
    let tip: String
    /// Pressed down: volume starts a hold, the rest act once.
    let press: () -> Void
    let release: () -> Void
    @State private var held = false

    var body: some View {
        VStack(spacing: 3) {
            Image(systemName: symbol ?? remote.symbol).font(.system(size: 14, weight: .medium))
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
                press()
            }
            .onEnded { _ in stop() })
        .onDisappear { stop() }
        .onChange(of: hides) { _, _ in stop() }
        .help(tip)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction {
            press()
            release()
        }
    }

    private func stop() {
        guard held else { return }
        held = false
        release()
    }
}

/// Now playing on a Roku or Apple TV that takes AirPlay: the other source, quietly ("Use
/// AirPlay" / "Use Roku app" / "Use Bloomberg app", A). Also the feed switch ("Full
/// screen" / "BTV+", V), drawn the same way with its own tip.
struct SourceSwitch: View {
    let label: String
    var tip: String? = nil
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            Text(label).font(.system(size: 10.5, weight: .semibold)).foregroundStyle(Color.accent)
                .padding(.horizontal, 7).frame(height: 18)
                .background(Capsule().fill(Color.accent.opacity(0.1)))
                .overlay(Capsule().strokeBorder(Color.accent.opacity(0.22), lineWidth: 0.5))
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .fixedSize()
        .help(tip ?? (label == "Use AirPlay" ? "Play over AirPlay instead of the app (A)"
              : "Play on the \(label.dropFirst(4)) instead of AirPlay (A)"))
        .accessibilityLabel(label)
    }
}

/// The TV's volume: a bar and the number, moving the moment a key is pressed (the TV's own
/// answer follows a few tens of ms later). Click or drag along it to set a level.
struct VolumeMeter: View {
    let audio: Audio
    /// Presses are still on their way to the TV.
    let moving: Bool
    let set: (Int) -> Void

    var body: some View {
        let fraction = CGFloat(audio.volume) / 100
        HStack(spacing: 10) {
            Image(systemName: symbol).font(.system(size: 12, weight: .semibold))
                .foregroundStyle(audio.muted ? AnyShapeStyle(Color.live) : AnyShapeStyle(.secondary))
                .frame(width: 20)
            GeometryReader { geometry in
                ZStack(alignment: .leading) {
                    Capsule().fill(.primary.opacity(0.09))
                    Capsule().fill(audio.muted ? AnyShapeStyle(.secondary.opacity(0.5))
                                   : AnyShapeStyle(Color.accent.opacity(moving ? 1 : 0.8)))
                        .frame(width: max(6, geometry.size.width * fraction))
                }
                .frame(height: 6)
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
                .gesture(DragGesture(minimumDistance: 0).onChanged { value in
                    set(Int((value.location.x / max(1, geometry.size.width) * 100).rounded()))
                })
            }
            .frame(height: 18)
            .animation(.easeOut(duration: 0.12), value: audio.volume)
            Text(audio.muted ? "Muted" : "\(audio.volume)")
                .font(.system(size: 12, weight: .semibold).monospacedDigit())
                .foregroundStyle(audio.muted ? AnyShapeStyle(Color.live) : AnyShapeStyle(.primary))
                .contentTransition(.numericText(value: Double(audio.volume)))
                .animation(.snappy(duration: 0.15), value: audio.volume)
                .frame(width: 44, alignment: .trailing)
        }
        .padding(.horizontal, 4)
        .help("Volume \(audio.volume)\(audio.muted ? ", muted" : "") — ↑↓, or click along the bar")
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Volume")
        .accessibilityValue(audio.muted ? "Muted, \(audio.volume)" : "\(audio.volume)")
        .accessibilityAdjustableAction { direction in
            switch direction {
            case .increment: set(audio.volume + 1)
            case .decrement: set(audio.volume - 1)
            @unknown default: break
            }
        }
    }

    private var symbol: String {
        if audio.muted { return "speaker.slash.fill" }
        switch audio.volume {
        case 0: return "speaker.fill"
        case ..<34: return "speaker.wave.1.fill"
        case ..<67: return "speaker.wave.2.fill"
        default: return "speaker.wave.3.fill"
        }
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
                        .font(.system(size: 11.5)).foregroundStyle(.secondary).lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                    if via != nil || model.sourceSwitch != nil || model.feedSwitch != nil {
                        // The switches beside the via line, or under it when they don't fit
                        // (each on its own line as a last resort).
                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 7) { viaLine; sourceSwitch; feedSwitch }
                            VStack(alignment: .leading, spacing: 5) {
                                viaLine
                                HStack(spacing: 6) { sourceSwitch; feedSwitch }
                            }
                            VStack(alignment: .leading, spacing: 5) { viaLine; sourceSwitch; feedSwitch }
                        }
                    }
                    if nowPlaying.unverified {
                        Text(unverifiedNote).font(.system(size: 10.5)).foregroundStyle(.tertiary).lineLimit(1)
                    }
                }
                Spacer(minLength: 0)
            }
            Divider().opacity(0.6)
            if let audio = model.shownAudio {
                VolumeMeter(audio: audio, moving: model.volumeTarget != nil || model.muteTarget != nil,
                            set: model.setVolume)
                    .opacity(dim ? 0.45 : 1)
                    .allowsHitTesting(!dim)
            }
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
            case "unverified"?:
                label("checkmark.circle", "Started", .secondary)
            default:
                label("dot.radiowaves.left.and.right", "On now", .secondary)
            }
        }
    }

    private var startingLabel: String {
        if case .working(let label) = model.activity { label } else { "Starting…" }
    }

    @ViewBuilder
    private var viaLine: some View {
        if let via = via {
            HStack(spacing: 4) {
                Image(systemName: via.symbol).font(.system(size: 9.5, weight: .semibold))
                Text(via.text).font(.system(size: 11, weight: via.switched ? .semibold : .medium)).lineLimit(1)
            }
            .fixedSize()
            .foregroundStyle(via.switched ? AnyShapeStyle(Color.orange) : AnyShapeStyle(.secondary))
            .help(via.switched ? "AirPlay stopped (it failed, dropped, or the Mac went to sleep); the \(appName) took over"
                  : via.text)
        }
    }

    @ViewBuilder
    private var sourceSwitch: some View {
        if let label = model.sourceSwitch { SourceSwitch(label: label, action: model.switchSource) }
    }

    /// BTV+ ↔ full screen (V), beside the source switch.
    @ViewBuilder
    private var feedSwitch: some View {
        if let label = model.feedSwitch {
            SourceSwitch(label: label,
                         tip: nowPlaying.session.shownFeed == .full ? "Back to BTV+, still over AirPlay (V)"
                             : "The full-screen channel instead of BTV+, over AirPlay (V)",
                         action: model.switchFeed)
        }
    }

    /// Why "Started" and not "Playing", by kind: a Fire TV without ADB can't say; an
    /// AirPlay TV can't either; a Roku is between a cast and its app (an AirPlay fallback
    /// opening the Roku app).
    private var unverifiedNote: String {
        let session = nowPlaying.session
        let tv = model.tvs.first { $0.id == session.tv }
        if tv?.isAirPlay ?? session.onAirPlayTV { return "Can’t confirm it’s live over AirPlay" }
        // An Apple TV says what it plays only over AirPlay, once that is paired too.
        if tv?.isAppleTV ?? session.onAppleTV {
            return tv?.airplayPaired == true ? "Can’t confirm it’s live on Apple TV" : "Can’t confirm it’s live until AirPlay is paired"
        }
        // A Fire TV session adopted before discovery stands on a Roku-kind stand-in; only
        // a Roku session carries via.
        if tv?.isRoku == true, session.via != nil { return "Switching to the Roku app…" }
        return "Can’t confirm it’s live on Fire TV"
    }

    /// Where "via app" plays on this TV: the Roku app, or an Apple TV's Bloomberg app.
    private var appName: String {
        (model.tvs.first { $0.id == nowPlaying.session.tv }?.isAppleTV ?? nowPlaying.session.onAppleTV) ? "Bloomberg app" : "Roku app"
    }

    /// Which feed, and how it reached the TV: "Full screen via AirPlay", "BTV+ via AirPlay",
    /// "BTV+ via Roku app", or "Switched to Roku app" once the app took over from a cast
    /// (the app is BTV+). Nothing while starting or when not known.
    private var via: (symbol: String, text: String, switched: Bool)? {
        guard !nowPlaying.starting else { return nil }
        if nowPlaying.switchedToApp { return ("arrow.triangle.swap", "Switched to \(appName)", true) }
        let feed = nowPlaying.session.shownFeed.label
        switch nowPlaying.session.via {
        case "airplay"?: return ("airplayvideo", "\(feed) via AirPlay", false)
        case "app"? where model.tv?.isFireTV != true: return ("play.rectangle.fill", "\(feed) via \(appName)", false)
        default: return nil
        }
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
    /// Laid out only to be measured (Metrics.height): content height, no filler.
    var measuring = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(spacing: 0) {
            if model.step == .playing, let nowPlaying = model.nowPlaying {
                playing(nowPlaying)
            } else if model.step == .pairing, let pairing = model.pairing {
                PairingView(model: model, pairing: pairing)
                Spacer(minLength: 0)
                footer()
            } else {
                tvs
            }
        }
        .padding(.horizontal, 20)
        .padding(.top, 26).padding(.bottom, 14)
        .frame(maxWidth: .infinity, maxHeight: measuring ? nil : .infinity)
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
                                let numbered = model.numbered
                                ForEach(Array(model.stepOneRows.enumerated()), id: \.offset) { _, row in
                                    switch row {
                                    case .tv(let i) where found.tvs.indices.contains(i):
                                        let tv = found.tvs[i]
                                        TVRow(tv: tv, number: (numbered.firstIndex(of: i) ?? 99) + 1,
                                              selected: !model.onGroup && i == model.tvIndex,
                                              busy: model.starting, armed: model.powerArmed == tv.id,
                                              choose: { model.chooseTV(i) },
                                              power: { model.powerTV(at: i) },
                                              airPlay: { model.startAirPlay(at: i) },
                                              favorite: { model.toggleFavorite(at: i) },
                                              hide: { model.toggleHidden(at: i) })
                                            .id(tv.id)
                                    case .tv: EmptyView()
                                    case .pairGroup:
                                        PairGroupRow(title: model.pairGroupTitle, symbol: pairGroupSymbol,
                                                     count: model.pairIndices.count, open: model.pairListOpen,
                                                     selected: model.groupSelected, toggle: model.togglePairList)
                                            .padding(.top, 4)
                                            .id("pair-group")
                                    case .hiddenGroup:
                                        PairGroupRow(title: "Hidden", symbol: "eye.slash",
                                                     count: model.hiddenIndices.count, open: model.hiddenListOpen,
                                                     selected: model.hiddenSelected, toggle: model.toggleHiddenList)
                                            .padding(.top, 4)
                                            .id("hidden-group")
                                    }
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
            footer()
        }
    }

    private var pairGroupSymbol: String {
        switch model.pairGroupTitle {
        case "Fire TVs to pair": "tv.and.mediabox"
        case "AirPlay TVs to pair": "airplayvideo"
        case "Apple TVs to pair": "appletv"
        default: "tv"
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
            // The bar right under the card. The window is as tall as all this (Metrics), so
            // the filler below is nothing but rounding.
            footer()
            if !measuring { Spacer(minLength: 0) }
        }
    }

    private var playingDetail: String {
        guard let tv = model.tv else { return "" }
        if !tv.online { return "\(tv.name) · Offline" }
        return tv.name
    }

    // MARK: Footer

    @ViewBuilder
    private func footer() -> some View {
        let grid = HintMeasure.grid(model)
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
                Hints(grid: grid)
            }
        }
        // A note in the bar's place keeps its room, so nothing moves while it shows.
        .frame(minHeight: HintMeasure.height(lines: grid.lines.count))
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
