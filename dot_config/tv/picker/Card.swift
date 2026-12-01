// The card itself, in the seasnet-vpn sign-in card's visual language: a popover
// material, a soft accent wash from the top, a gradient tile, 17-pt headings and
// 12-pt continuous rounded rows.
import AppKit
import SwiftUI

// MARK: - Look

enum Metrics {
    static let width: CGFloat = 420
    static func height(_ layout: Layout) -> CGFloat {
        switch layout {
        case .tvs: 488
        case .apps: 652
        case .nowPlaying: 690
        case .page: 690
        }
    }
    static func size(_ layout: Layout) -> NSSize { NSSize(width: width, height: height(layout)) }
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

struct AppIcon: View {
    let app: AppItem
    let image: NSImage?
    var width: CGFloat? = 48
    var height: CGFloat?
    var radius: CGFloat?

    var body: some View {
        let height = self.height ?? ((width ?? 48) * 0.75).rounded()
        let shape = RoundedRectangle(cornerRadius: radius ?? (width ?? 48) * 0.13, style: .continuous)
        Group {
            if let image {
                Image(nsImage: image).resizable().interpolation(.high).aspectRatio(contentMode: .fill)
            } else {
                shape.fill(app.isInput ? AnyShapeStyle(.primary.opacity(0.07)) : AnyShapeStyle(Color.accent.opacity(0.14)))
                    .overlay(Image(systemName: app.symbol).font(.system(size: height * 0.45, weight: .medium))
                        .foregroundStyle(app.isInput ? AnyShapeStyle(.secondary) : AnyShapeStyle(Color.accent)))
            }
        }
        .frame(maxWidth: width ?? .infinity)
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

struct AppRow: View {
    let app: AppItem
    let image: NSImage?
    let selected: Bool
    let isDefault: Bool
    let working: Bool
    var pinned = false
    let choose: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            AppIcon(app: app, image: image, width: app.isPreset ? 56 : 44)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 7) {
                    Text(app.name).font(.system(size: 13.5, weight: app.isPreset || selected ? .semibold : .medium))
                        .lineLimit(1)
                    if app.isPreset { LiveBadge() }
                }
                if app.isPreset {
                    Text("Straight to the live stream").font(.system(size: 11.5)).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            Spacer(minLength: 0)
            if pinned { PinGlyph() }
            if working {
                ProgressView().controlSize(.small)
            } else {
                if isDefault {
                    Text("Usual").font(.system(size: 10.5, weight: .medium)).foregroundStyle(Color.accent)
                        .padding(.horizontal, 6).frame(height: 17)
                        .background(Capsule().fill(Color.accent.opacity(0.12))).fixedSize()
                }
                if selected { KeyCap(key: app.browse ? "→" : "↩") }
                if app.browse, !selected {
                    Image(systemName: "chevron.right").font(.system(size: 11, weight: .semibold)).foregroundStyle(.tertiary)
                        .accessibilityLabel("Has a page")
                }
            }
        }
        .padding(.horizontal, 8)
        .frame(height: app.isPreset ? 58 : 44)
        .modifier(RowBackground(selected: selected, radius: app.isPreset ? 12 : 10))
        .onTapGesture(perform: choose)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
    }
}

/// A big favorite: the app's own artwork, a LIVE badge on presets, the name below.
struct FavoriteTile: View {
    let app: AppItem
    let image: NSImage?
    let selected: Bool
    let working: Bool
    var pinned = false
    let choose: () -> Void

    var body: some View {
        VStack(spacing: 5) {
            AppIcon(app: app, image: image, width: nil, height: 56, radius: 10)
                .overlay(alignment: .topLeading) { if app.isPreset { LiveBadge().padding(6) } }
                .overlay {
                    if working {
                        RoundedRectangle(cornerRadius: 10, style: .continuous).fill(.black.opacity(0.7))
                            .overlay(VStack(spacing: 4) {
                                ProgressView().controlSize(.small)
                                Text(app.isPreset ? "Starting…" : "Opening…").font(.system(size: 10.5, weight: .semibold))
                                    .foregroundStyle(.white)
                            }
                            .environment(\.colorScheme, .dark))
                    }
                }
                .overlay(RoundedRectangle(cornerRadius: 13, style: .continuous)
                    .strokeBorder(Color.accent, lineWidth: 2.5).padding(-4).opacity(selected ? 1 : 0))
                .shadow(color: .black.opacity(selected ? 0.18 : 0.08), radius: selected ? 6 : 3, y: 2)
            HStack(spacing: 3) {
                if pinned { PinGlyph() }
                Text(app.name).font(.system(size: 11, weight: selected ? .semibold : .regular))
                    .foregroundStyle(selected ? .primary : .secondary).lineLimit(1).truncationMode(.tail)
                if app.browse {
                    Image(systemName: "chevron.right").font(.system(size: 8.5, weight: .bold)).foregroundStyle(.tertiary)
                }
            }
        }
        .frame(maxWidth: .infinity)
        .contentShape(Rectangle())
        .onTapGesture(perform: choose)
        .help(app.name)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(app.isPreset ? "\(app.name), live" : app.name)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
    }
}

/// Remote buttons that act on the TV and leave the picker open. Volume repeats
/// while held, like the key.
struct ControlBar: View {
    @ObservedObject var model: PickerModel
    /// Inside the now-playing card, which draws the frame.
    var inset = false

    var body: some View {
        let tv = model.tv
        let usable = tv?.online == true && !model.activity.busy
        let on = tv?.isOn == true
        let armed = tv != nil && model.powerArmed == tv?.id
        HStack(spacing: 2) {
            ForEach(Remote.allCases) { remote in
                RemoteButton(remote: remote, lit: model.flash == remote, armed: remote == .power && armed, hides: model.hides,
                             label: remote == .power ? (armed ? "Confirm" : on ? "Turn off" : "Turn on") : remote.label,
                             tint: remote == .power && on ? Color.live : nil,
                             tip: remote == .power ? (on ? "Turn off the TV: press twice (⌘⌫)" : "Turn on the TV")
                                 : "\(remote.label) (\(remote.shortcut))") { repeating in
                    model.press(remote, repeating: repeating)
                }
                if remote == .power { Divider().frame(height: 26).padding(.horizontal, 2) }
            }
        }
        .padding(inset ? 0 : 3)
        .background(RoundedRectangle(cornerRadius: 13, style: .continuous).fill(.primary.opacity(inset ? 0 : 0.045)))
        .overlay(RoundedRectangle(cornerRadius: 13, style: .continuous).strokeBorder(.primary.opacity(inset ? 0 : 0.07), lineWidth: 1))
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

/// The session: what is on, where and since when, with the remote right under it.
struct NowPlayingCard: View {
    @ObservedObject var model: PickerModel
    let nowPlaying: NowPlaying

    var body: some View {
        let session = nowPlaying.session
        let item = session.item
        let tvName = session.tvName ?? model.tv?.name ?? "the TV"
        let focused = model.focus == .remote
        VStack(spacing: 10) {
            HStack(spacing: 14) {
                AppIcon(app: item, image: session.iconApp.flatMap { model.icons[$0] }, width: 104, radius: 12)
                    .overlay(alignment: .topLeading) { if nowPlaying.showsLive { LiveBadge().padding(6) } }
                    .shadow(color: .black.opacity(0.14), radius: 5, y: 2)
                    .saturation(nowPlaying.unreachable ? 0 : 1)
                    .opacity(nowPlaying.unreachable ? 0.5 : 1)
                VStack(alignment: .leading, spacing: 4) {
                    Text(session.itemTitle ?? item.name).font(.system(size: 16, weight: .semibold)).lineLimit(2)
                        .opacity(nowPlaying.unreachable ? 0.55 : 1)
                    status(tvName)
                    Text([session.itemTitle != nil ? session.appName : nil, "on \(tvName)",
                          NowPlayingCard.since(session.started)].compactMap { $0 }.joined(separator: " · "))
                        .font(.system(size: 11.5)).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer(minLength: 0)
            }
            ControlBar(model: model, inset: true)
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous)
            .fill(focused ? AnyShapeStyle(Color.accent.opacity(0.1)) : AnyShapeStyle(.primary.opacity(0.045))))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous)
            .strokeBorder(focused ? AnyShapeStyle(Color.accent.opacity(0.55)) : AnyShapeStyle(.primary.opacity(0.07)),
                          lineWidth: focused ? 1.25 : 1))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Now playing: \(session.itemTitle ?? item.name) on \(tvName)")
    }

    @ViewBuilder
    private func status(_ tvName: String) -> some View {
        switch nowPlaying.status {
        case "playing"?:
            label("play.fill", "Playing", Color.online)
        case "paused"?:
            label("pause.fill", "Paused", .secondary)
        case "unreachable"?:
            label("wifi.exclamationmark", "Can’t reach \(tvName)", .orange)
        default:
            label("dot.radiowaves.left.and.right", "Now playing", .secondary)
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
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(spacing: 0) {
            if case .done(let title, let detail, let app, let thumb) = model.activity {
                done(title, detail, app, thumb)
            } else if model.step == .tvs {
                tvs
            } else if model.step == .page, let page = model.page {
                PageView(model: model, page: page)
                footer(hints: pageHints(page))
            } else {
                apps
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
            heading("Play on…", tvsDetail).padding(.top, 14)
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
                                          busy: model.activity.busy, armed: model.powerArmed == tv.id,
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
        case .loading: [("↩", "Next"), ("esc", "Close")]
        case .failed: [("R", "Retry"), ("esc", "Close")]
        case .loaded(let found) where found.tvs.isEmpty: [("R", "Retry"), ("esc", "Close")]
        case .loaded:
            [("↩", "Next"), ("1–\(min(9, max(1, model.tvs.count)))", "Pick")]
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

    // MARK: Step 2

    private var apps: some View {
        Group {
            ZStack {
                HStack {
                    Button(action: model.back) {
                        Image(systemName: "chevron.left").font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(.secondary).frame(width: 28, height: 28)
                            .background(Circle().fill(.primary.opacity(0.06)))
                            .overlay(Circle().strokeBorder(.primary.opacity(0.1), lineWidth: 0.5))
                            .contentShape(Circle())
                    }
                    .buttonStyle(.plain).help("Back to TVs").accessibilityLabel("Back to TVs")
                    Spacer()
                }
                VStack(spacing: 2) {
                    Text(model.showsNowPlaying ? "Now playing" : "Put on…").font(.system(size: 17, weight: .semibold))
                        .accessibilityAddTraits(.isHeader)
                    Text(appsDetail).font(.system(size: 12)).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            .frame(height: 40)
            FilterField(text: model.filter, focused: model.focus == .apps,
                        placeholder: "Search apps, YouTube, shows, games…")
                .padding(.top, 12)
            if model.showsNowPlaying, model.filter.isEmpty, let nowPlaying = model.nowPlaying {
                NowPlayingCard(model: model, nowPlaying: nowPlaying).padding(.top, 12)
            }
            Group {
                if !model.filter.isEmpty {
                    SearchResults(model: model)
                } else if model.list?.value != nil || (model.list == .loading && !model.visiblePins.isEmpty) {
                    appList
                } else if case .failed(let message)? = model.list {
                    nothing("Couldn’t get the apps", message)
                } else {
                    VStack(spacing: 4) {
                        Skeleton(height: 58)
                        Skeleton(height: 44)
                        Skeleton(height: 44).opacity(0.6)
                        HStack(spacing: 8) {
                            ProgressView().controlSize(.small)
                            Text("Getting apps from \(model.tv?.name ?? "the TV")…").font(.system(size: 12))
                                .foregroundStyle(.secondary)
                        }
                        .padding(.top, 14)
                    }
                    Spacer(minLength: 0)
                }
            }
            .padding(.top, 12)
            if !model.showsNowPlaying { ControlBar(model: model).padding(.top, 12) }
            footer(hints: stepTwoHints)
        }
    }

    private func pageHints(_ page: Page) -> [(String, String)] {
        if model.chooser != nil { return [("←→", "App"), ("↩", "Play"), ("esc", "Cancel")] }
        return [("↩", page.index == -1 ? "Open" : "Play"), ("⌘↩", "Open \(page.app.name)"), ("⌘D", "Pin"),
                ("esc", page.query.isEmpty ? "Back" : "Clear")]
    }

    private var stepTwoHints: [(String, String)] {
        if model.chooser != nil { return [("←→", "App"), ("↩", "Play"), ("esc", "Cancel")] }
        if model.showsNowPlaying, model.focus == .remote {
            return [("↑↓", "Volume"), ("space", "Play/Pause"), ("tab", "Apps"), ("esc", "Close")]
        }
        if !model.filter.isEmpty { return [("↩", "Play"), ("↑↓", "Move"), ("⌘D", "Pin"), ("esc", "Clear")] }
        let open = model.selectedApp?.browse == true
        return [("↩", open ? "Open" : "Put on"), ("⌘D", "Pin"), ("⌘↑↓", "Volume"), ("esc", "Close")]
    }

    private var appsDetail: String {
        guard let tv = model.tv else { return "" }
        if !tv.online { return "\(tv.name) · Offline" }
        return tv.isOn ? tv.name : "\(tv.name) · Off — will turn on"
    }

    private var working: String? {
        if case .working(let entry, _) = model.activity { entry } else { nil }
    }

    /// Pins (big), then the recent apps (a row of tiles), then the rest as a list.
    private var appList: some View {
        let rows = model.rows
        let pinCount = model.pinCount
        let favorites = model.favoriteCount
        let listStart = pinCount + favorites
        let rest = Array(rows.enumerated().dropFirst(listStart))
        func isInput(_ row: Row) -> Bool { if case .app(let app) = row { app.isInput } else { false } }
        // "More" heads the list; "Inputs" heads the block of inputs that ends it.
        let lastApp = rest.last { !isInput($0.element) }?.offset ?? -1
        let firstInput = rest.first { $0.offset > lastApp }?.offset
        let firstRow = rest.first?.offset
        return VStack(spacing: 0) {
            if pinCount > 0 { pinGrid(rows, count: pinCount).padding(.bottom, 12) }
            if favorites > 0 { favoriteGrid(rows, start: pinCount, count: favorites) }
            if rows.isEmpty {
                Text("This TV lists no apps.").font(.system(size: 12.5)).foregroundStyle(.secondary).padding(.top, 36)
                Spacer(minLength: 0)
            } else if rest.isEmpty {
                Spacer(minLength: 0)
            } else {
                ScrollViewReader { proxy in
                    ScrollView(.vertical) {
                        LazyVStack(spacing: 4) {
                            ForEach(rest, id: \.element.id) { i, row in
                                if favorites > 0, i == firstRow, i != firstInput { section("More") }
                                if i == firstInput { section("Inputs") }
                                if case .app(let app) = row {
                                    AppRow(app: app, image: app.iconApp.flatMap { model.icons[$0] },
                                           selected: model.focus == .apps && i == model.appIndex,
                                           isDefault: app.id == model.defaultApp, working: working == app.id,
                                           pinned: model.isPinned(app.pinID), choose: { model.choose(i) })
                                        .modifier(PinMenu(pinned: model.isPinned(app.pinID), pinnable: !app.isInput) {
                                            model.togglePin(.app(app))
                                        })
                                        .id(row.id)
                                }
                            }
                        }
                        .padding(1)
                    }
                    .scrollIndicators(.never)
                    .padding(.top, favorites > 0 ? 8 : 0)
                    .onChange(of: model.appIndex) { _, index in
                        let rows = model.rows
                        guard index >= model.pinCount + model.favoriteCount, rows.indices.contains(index) else { return }
                        proxy.scrollTo(rows[index].id)
                    }
                }
            }
        }
    }

    private func pinGrid(_ rows: [Row], count: Int) -> some View {
        tileRows(count: count, spacing: 12) { i in
            if case .item(let item, _) = rows[i] {
                PinTile(item: item, image: item.thumb.flatMap { model.thumbs[$0] },
                        icon: item.playerApp.flatMap { model.icons[$0] },
                        selected: model.focus == .apps && i == model.appIndex, working: working == item.id,
                        choose: { model.choose(i) })
                    .modifier(PinMenu(pinned: true, pinnable: true) { model.unpin(item.id) })
            }
        }
    }

    private func favoriteGrid(_ rows: [Row], start: Int, count: Int) -> some View {
        tileRows(count: count, spacing: 10) { k in
            let i = start + k
            if case .app(let app) = rows[i] {
                FavoriteTile(app: app, image: app.iconApp.flatMap { model.icons[$0] },
                             selected: model.focus == .apps && i == model.appIndex,
                             working: working == app.id, pinned: model.isPinned(app.pinID),
                             choose: { model.choose(i) })
                    .modifier(PinMenu(pinned: model.isPinned(app.pinID), pinnable: !app.isInput) {
                        model.togglePin(.app(app))
                    })
            }
        }
    }

    /// Rows of three tiles; `tile(k)` draws the k-th.
    private func tileRows(count: Int, spacing: CGFloat, @ViewBuilder tile: @escaping (Int) -> some View) -> some View {
        let columns = PickerModel.columns
        let lines = stride(from: 0, to: count, by: columns).map { Array($0..<min($0 + columns, count)) }
        return VStack(spacing: spacing) {
            ForEach(lines, id: \.first) { line in
                HStack(spacing: 8) {
                    ForEach(0..<columns, id: \.self) { column in
                        if column < line.count {
                            tile(line[column])
                        } else {
                            Color.clear.frame(maxWidth: .infinity, maxHeight: 1)
                        }
                    }
                }
            }
        }
        .padding(.horizontal, 2)
    }

    private func section(_ title: String) -> some View {
        Text(title.uppercased()).font(.system(size: 10, weight: .semibold)).tracking(0.5).foregroundStyle(.tertiary)
            .frame(maxWidth: .infinity, alignment: .leading).padding(.leading, 8).padding(.top, 6).padding(.bottom, 2)
            .accessibilityAddTraits(.isHeader)
    }

    // MARK: Footer and done

    @ViewBuilder
    private func footer(hints: [(String, String)]) -> some View {
        Group {
            switch model.activity {
            case .working(_, let label):
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(label).font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary).lineLimit(1)
                }
                .frame(height: 28)
            case .failed(let message):
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Image(systemName: "exclamationmark.triangle.fill").font(.system(size: 12)).foregroundStyle(.orange)
                    Text(message).font(.system(size: 12)).lineLimit(3).fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 12).padding(.vertical, 9)
                .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color.orange.opacity(0.13)))
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.orange.opacity(0.3), lineWidth: 1))
                .accessibilityElement(children: .combine)
            default:
                if let armed = model.powerArmed, let tv = model.tvs.first(where: { $0.id == armed }) {
                    HStack(spacing: 6) {
                        Image(systemName: "power").foregroundStyle(Color.live)
                        Text("Press again to turn off \(tv.name)").foregroundStyle(.secondary)
                    }
                    .font(.system(size: 12, weight: .medium))
                    .frame(height: 28)
                    .accessibilityElement(children: .combine)
                } else if let ack = model.ack {
                    HStack(spacing: 6) {
                        Image(systemName: "checkmark.circle.fill").foregroundStyle(Color.online)
                        Text(ack).foregroundStyle(.secondary)
                    }
                    .font(.system(size: 12, weight: .medium))
                    .frame(height: 28)
                    .accessibilityElement(children: .combine)
                } else {
                    Hints(items: hints)
                }
            }
        }
        .padding(.top, 12)
    }

    private func done(_ title: String, _ detail: String, _ app: AppItem?, _ thumb: String?) -> some View {
        VStack(spacing: 0) {
            Spacer(minLength: 0)
            Group {
                if let thumb, let image = model.thumbs[thumb] {
                    Thumb(item: Item(id: "", title: title), image: image, icon: nil, width: 208, height: 117, radius: 14)
                        .shadow(color: .black.opacity(0.18), radius: 10, y: 4)
                } else if let app {
                    AppIcon(app: app, image: app.iconApp.flatMap { model.icons[$0] }, width: 120, radius: 14)
                        .overlay(alignment: .topLeading) { if app.isPreset { LiveBadge().padding(7) } }
                        .shadow(color: .black.opacity(0.16), radius: 10, y: 4)
                } else {
                    Tile(size: 72, symbol: "power")
                }
            }
            .overlay(alignment: .bottomTrailing) {
                Circle().fill(Color.online).frame(width: 28, height: 28)
                    .overlay(Image(systemName: "checkmark").font(.system(size: 13, weight: .bold)).foregroundStyle(.white))
                    .overlay(Circle().strokeBorder(.background, lineWidth: 2.5).padding(-2.5))
                    .offset(x: 10, y: 8)
            }
            heading(title, detail).padding(.top, 22)
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .combine)
    }
}

struct FilterField: View {
    let text: String
    var focused = true
    var placeholder = "Type to filter"
    var body: some View {
        HStack(spacing: 7) {
            Image(systemName: "magnifyingglass").font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
            HStack(spacing: 1) {
                if !text.isEmpty { Text(text).font(.system(size: 13)) }
                RoundedRectangle(cornerRadius: 1).fill(Color.accent).frame(width: 1.5, height: 15).opacity(focused ? 1 : 0)
                if text.isEmpty {
                    Text(placeholder).font(.system(size: 13)).foregroundStyle(.tertiary).padding(.leading, focused ? 2 : 0)
                }
            }
            .lineLimit(1)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 10)
        .frame(height: 32)
        .background(RoundedRectangle(cornerRadius: 9, style: .continuous).fill(.primary.opacity(0.05)))
        .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(.primary.opacity(0.08), lineWidth: 1))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(text.isEmpty ? "Filter: \(placeholder)" : "Filter: \(text)")
    }
}
