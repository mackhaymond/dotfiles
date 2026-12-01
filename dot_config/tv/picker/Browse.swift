// Items in the card: pins, search results and app pages, in the same visual language
// as the app rows and tiles (Card.swift).
import AppKit
import SwiftUI

// MARK: - Pieces

/// An item's artwork: its thumbnail, else its app's icon, else a symbol.
struct Thumb: View {
    let item: Item
    let image: NSImage?
    let icon: NSImage?
    var width: CGFloat?
    var height: CGFloat
    var radius: CGFloat = 7

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        Group {
            if let picture = image ?? icon {
                Image(nsImage: picture).resizable().interpolation(.high).aspectRatio(contentMode: .fill)
            } else {
                shape.fill(Color.accent.opacity(0.13))
                    .overlay(Image(systemName: item.symbol).font(.system(size: height * 0.36, weight: .medium))
                        .foregroundStyle(Color.accent))
            }
        }
        .frame(maxWidth: width ?? .infinity)
        .frame(width: width, height: height)
        .clipShape(shape)
        .overlay(shape.strokeBorder(.primary.opacity(0.09), lineWidth: 0.5))
        .accessibilityHidden(true)
    }
}

/// LIVE in red; anything else (4K, FINAL, Q4) as a quiet chip.
struct Badge: View {
    let text: String
    var body: some View {
        if text.uppercased() == "LIVE" {
            LiveBadge()
        } else {
            Text(text.uppercased()).font(.system(size: 9, weight: .bold)).tracking(0.3).foregroundStyle(.secondary)
                .padding(.horizontal, 5).frame(height: 15)
                .background(Capsule().fill(.primary.opacity(0.08))).fixedSize()
        }
    }
}

struct PinGlyph: View {
    var body: some View {
        Image(systemName: "pin.fill").font(.system(size: 9, weight: .semibold)).rotationEffect(.degrees(40))
            .foregroundStyle(Color.accent).accessibilityLabel("Pinned")
    }
}

struct SectionLabel: View {
    let title: String
    var loading = false
    var body: some View {
        HStack(spacing: 6) {
            Text(title.uppercased()).font(.system(size: 10, weight: .semibold)).tracking(0.5).foregroundStyle(.tertiary)
            if loading { ProgressView().controlSize(.mini) }
            Spacer(minLength: 0)
        }
        .padding(.leading, 8).padding(.top, 8).padding(.bottom, 2)
        .accessibilityAddTraits(.isHeader)
    }
}

/// The right-click menu on anything pinnable.
struct PinMenu: ViewModifier {
    let pinned: Bool
    let pinnable: Bool
    let toggle: () -> Void
    func body(content: Content) -> some View {
        content.contextMenu {
            if pinned {
                Button("Unpin", action: toggle)
            } else if pinnable {
                Button("Pin to Top", action: toggle)
            }
        }
    }
}

// MARK: - Rows and tiles

/// A search result or a page row: artwork, title, subtitle, badge.
struct ItemRow: View {
    let item: Item
    let image: NSImage?
    let icon: NSImage?
    let selected: Bool
    let working: Bool
    let pinned: Bool
    var big = false
    let choose: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            if item.isTitle {
                Thumb(item: item, image: image, icon: icon, width: big ? 40 : 30, height: big ? 60 : 45, radius: 5)
            } else {
                Thumb(item: item, image: image, icon: item.isTVSearch ? nil : icon,
                      width: big ? 96 : 64, height: big ? 54 : 36, radius: big ? 8 : 6)
            }
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(item.title).font(.system(size: 13, weight: selected ? .semibold : .medium)).lineLimit(big ? 2 : 1)
                    if let badge = item.badge { Badge(text: badge) }
                }
                if let line = subtitle {
                    Text(line).font(.system(size: 11.5)).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            Spacer(minLength: 0)
            if pinned { PinGlyph() }
            if working { ProgressView().controlSize(.small) } else if selected { KeyCap(key: "↩") }
        }
        .padding(.horizontal, 8)
        .frame(height: big ? (item.isTitle ? 74 : 68) : (item.isTitle ? 56 : 48))
        .modifier(RowBackground(selected: selected, radius: 10))
        .onTapGesture(perform: choose)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
    }

    private var subtitle: String? {
        if let subtitle = item.subtitle, !subtitle.isEmpty { return subtitle }
        if item.providers.count > 1 { return item.providers.compactMap(\.name).joined(separator: " · ") }
        return item.providers.first?.name
    }
}

/// A pinned item, front and centre: big artwork, LIVE when live, the title below.
struct PinTile: View {
    let item: Item
    let image: NSImage?
    let icon: NSImage?
    let selected: Bool
    let working: Bool
    let choose: () -> Void

    var body: some View {
        VStack(spacing: 5) {
            Thumb(item: item, image: image, icon: icon, width: nil, height: 70, radius: 11)
                .overlay(alignment: .topLeading) { if item.isLive { LiveBadge().padding(6) } }
                .overlay { if working { WorkingVeil(radius: 11, label: "Starting…") } }
                .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .strokeBorder(Color.accent, lineWidth: 2.5).padding(-4).opacity(selected ? 1 : 0))
                .shadow(color: .black.opacity(selected ? 0.2 : 0.1), radius: selected ? 7 : 3, y: 2)
            Text(item.title).font(.system(size: 11, weight: selected ? .semibold : .medium))
                .foregroundStyle(selected ? .primary : .secondary).lineLimit(1).truncationMode(.tail)
        }
        .frame(maxWidth: .infinity)
        .contentShape(Rectangle())
        .onTapGesture(perform: choose)
        .help(item.title)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(item.isLive ? "\(item.title), live, pinned" : "\(item.title), pinned")
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
    }
}

struct WorkingVeil: View {
    let radius: CGFloat
    let label: String
    var body: some View {
        RoundedRectangle(cornerRadius: radius, style: .continuous).fill(.black.opacity(0.7))
            .overlay(VStack(spacing: 4) {
                ProgressView().controlSize(.small)
                Text(label).font(.system(size: 10.5, weight: .semibold)).foregroundStyle(.white)
            }
            .environment(\.colorScheme, .dark))
    }
}

/// A page's tiles (16:9) and posters (2:3), with their titles under them.
struct ItemCard: View {
    let item: Item
    let image: NSImage?
    let icon: NSImage?
    let poster: Bool
    let selected: Bool
    let working: Bool
    let pinned: Bool
    let choose: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            GeometryReader { proxy in
                Thumb(item: item, image: image, icon: icon, width: proxy.size.width,
                      height: proxy.size.height, radius: poster ? 7 : 9)
            }
            .aspectRatio(poster ? 2.0 / 3.0 : 16.0 / 9.0, contentMode: .fit)
            .overlay(alignment: .topLeading) { if let badge = item.badge { Badge(text: badge).padding(5) } }
            .overlay(alignment: .topTrailing) { if pinned { PinGlyph().padding(6) } }
            .overlay { if working { WorkingVeil(radius: poster ? 7 : 9, label: "Starting…") } }
            .overlay(RoundedRectangle(cornerRadius: poster ? 10 : 12, style: .continuous)
                .strokeBorder(Color.accent, lineWidth: 2.5).padding(-3.5).opacity(selected ? 1 : 0))
            .shadow(color: .black.opacity(selected ? 0.2 : 0.08), radius: selected ? 6 : 3, y: 2)
            Text(item.title).font(.system(size: poster ? 10.5 : 11.5, weight: selected ? .semibold : .medium))
                .foregroundStyle(selected ? .primary : .secondary).lineLimit(poster ? 2 : 1)
                .fixedSize(horizontal: false, vertical: true)
            if !poster, let subtitle = item.subtitle {
                Text(subtitle).font(.system(size: 10.5)).foregroundStyle(.tertiary).lineLimit(1)
            }
        }
        .contentShape(Rectangle())
        .onTapGesture(perform: choose)
        .help(item.title)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
    }
}

/// Under a title on several apps: which one to play it in.
struct ChooserBar: View {
    @ObservedObject var model: PickerModel
    let chooser: Chooser

    var body: some View {
        HStack(spacing: 6) {
            Text("Play in").font(.system(size: 11.5, weight: .medium)).foregroundStyle(.secondary)
            ForEach(Array(chooser.item.providers.enumerated()), id: \.element.app) { i, provider in
                let on = i == chooser.index
                Button { model.chooseProvider(i) } label: {
                    HStack(spacing: 5) {
                        if let icon = model.icons[provider.app] {
                            Image(nsImage: icon).resizable().aspectRatio(contentMode: .fill)
                                .frame(width: 22, height: 16).clipShape(RoundedRectangle(cornerRadius: 3, style: .continuous))
                        }
                        Text(provider.name ?? provider.app).font(.system(size: 11.5, weight: on ? .semibold : .medium))
                    }
                    .padding(.horizontal, 8).frame(height: 26)
                    .foregroundStyle(on ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
                    .background(Capsule().fill(on ? AnyShapeStyle(Color.accentFill) : AnyShapeStyle(.primary.opacity(0.07))))
                }
                .buttonStyle(.plain)
            }
            Spacer(minLength: 0)
            KeyCap(key: "esc")
        }
        .padding(.leading, 12).padding(.trailing, 8).padding(.vertical, 4)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Choose an app to play \(chooser.item.title)")
    }
}

// MARK: - Step 2 while searching

/// Matching apps, then each source's results as they land (a spinner on those still
/// out), then the TV's own search.
struct SearchResults: View {
    @ObservedObject var model: PickerModel

    var body: some View {
        let rows = model.rows
        let apps = model.entries.count
        let sections = model.searchSections
        let working: String? = if case .working(let entry, _) = model.activity { entry } else { nil }
        ScrollViewReader { proxy in
            ScrollView(.vertical) {
                LazyVStack(spacing: 4) {
                    if apps > 0 { SectionLabel(title: "Apps") }
                    ForEach(0..<apps, id: \.self) { i in
                        if case .app(let app) = rows[i] {
                            AppRow(app: app, image: app.iconApp.flatMap { model.icons[$0] },
                                   selected: i == model.appIndex, isDefault: false, working: working == app.id,
                                   pinned: model.isPinned(app.pinID), choose: { model.choose(i) })
                                .modifier(PinMenu(pinned: model.isPinned(app.pinID), pinnable: !app.isInput) {
                                    model.togglePin(.app(app))
                                })
                                .id("row-\(i)")
                        }
                    }
                    ForEach(Array(offsets(sections, start: apps).enumerated()), id: \.element.section.id) { _, entry in
                        SectionLabel(title: entry.section.title)
                        ForEach(Array(entry.section.items.enumerated()), id: \.offset) { j, item in
                            let i = entry.start + j
                            row(item, source: entry.section.sourceApp, index: i, working: working)
                        }
                    }
                    ForEach(model.searchPending, id: \.self) { source in
                        SectionLabel(title: PickerModel.sourceTitles[source] ?? source, loading: true)
                    }
                    if let last = rows.indices.last {
                        if case .item(let item, _) = rows[last] {
                            row(item, source: nil, index: last, working: working).padding(.top, 6)
                        }
                    }
                }
                .padding(1)
            }
            .scrollIndicators(.never)
            .onChange(of: model.appIndex) { _, index in proxy.scrollTo("row-\(index)") }
        }
    }

    @ViewBuilder
    private func row(_ item: Item, source: String?, index: Int, working: String?) -> some View {
        ItemRow(item: item, image: item.thumb.flatMap { model.thumbs[$0] },
                icon: (item.playerApp ?? source).flatMap { model.icons[$0] },
                selected: index == model.appIndex && model.focus == .apps, working: working == item.id,
                pinned: model.isPinned(item.id), choose: { model.choose(index) })
            .modifier(PinMenu(pinned: model.isPinned(item.id), pinnable: model.pinnable(.item(item, sourceApp: source)) != nil) {
                model.togglePin(.item(item, sourceApp: source))
            })
            .id("row-\(index)")
        if let chooser = model.chooser, chooser.item.id == item.id, index == model.appIndex {
            ChooserBar(model: model, chooser: chooser)
        }
    }

    private func offsets(_ sections: [BrowseSection], start: Int) -> [(section: BrowseSection, start: Int)] {
        var at = start
        return sections.map { section in
            defer { at += section.items.count }
            return (section, at)
        }
    }
}

// MARK: - App page

struct PageView: View {
    @ObservedObject var model: PickerModel
    let page: Page

    var body: some View {
        let working: String? = if case .working(let entry, _) = model.activity { entry } else { nil }
        VStack(spacing: 0) {
            header(working: working)
            FilterField(text: page.query, focused: true, placeholder: page.placeholder).padding(.top, 14)
            content(working: working).padding(.top, 12)
        }
    }

    private func header(working: String?) -> some View {
        let openSelected = page.index == -1
        return HStack(spacing: 10) {
            Button(action: model.closePage) {
                Image(systemName: "chevron.left").font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(.secondary).frame(width: 28, height: 28)
                    .background(Circle().fill(.primary.opacity(0.06)))
                    .overlay(Circle().strokeBorder(.primary.opacity(0.1), lineWidth: 0.5))
                    .contentShape(Circle())
            }
            .buttonStyle(.plain).help("Back").accessibilityLabel("Back")
            AppIcon(app: page.app, image: page.app.iconApp.flatMap { model.icons[$0] }, width: 44, radius: 7)
            VStack(alignment: .leading, spacing: 1) {
                Text(page.app.name).font(.system(size: 16, weight: .semibold)).lineLimit(1)
                    .accessibilityAddTraits(.isHeader)
                Text(model.tv.map { "on \($0.name)" } ?? "").font(.system(size: 11.5)).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer(minLength: 0)
            Button { model.choosePage(-1) } label: {
                HStack(spacing: 6) {
                    if working == page.app.id { ProgressView().controlSize(.small).colorScheme(.dark) }
                    else { Image(systemName: "play.fill").font(.system(size: 10, weight: .bold)) }
                    Text("Open \(page.app.name)").font(.system(size: 12.5, weight: .semibold)).lineLimit(1)
                }
                .foregroundStyle(.white)
                .padding(.horizontal, 13).frame(height: 30)
                .background(Capsule().fill(Color.accentFill))
                .overlay(Capsule().strokeBorder(Color.accent, lineWidth: 2.5).padding(-3.5).opacity(openSelected ? 1 : 0))
                .shadow(color: Color.accentFill.opacity(0.35), radius: openSelected ? 6 : 2, y: 1)
            }
            .buttonStyle(.plain)
            .help("Open \(page.app.name) (⌘↩)")
        }
        .frame(height: 44)
    }

    @ViewBuilder
    private func content(working: String?) -> some View {
        switch page.shown {
        case .loading:
            VStack(spacing: 6) {
                Skeleton(height: 68)
                Skeleton(height: 68).opacity(0.7)
                Skeleton(height: 68).opacity(0.4)
                Spacer(minLength: 0)
            }
        case .failed(let message):
            VStack(spacing: 10) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Image(systemName: "exclamationmark.triangle.fill").font(.system(size: 12)).foregroundStyle(.orange)
                    VStack(alignment: .leading, spacing: 3) {
                        Text("Couldn’t load \(page.app.name)’s page").font(.system(size: 12.5, weight: .semibold))
                        Text(message).font(.system(size: 12)).foregroundStyle(.secondary).lineLimit(3)
                        Text("Open \(page.app.name) still works (⌘↩).").font(.system(size: 12)).foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 12).padding(.vertical, 10)
                .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color.orange.opacity(0.12)))
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.orange.opacity(0.28), lineWidth: 1))
                Spacer(minLength: 0)
            }
        case .loaded:
            if page.sections.isEmpty {
                VStack {
                    Text(page.query.isEmpty ? "Nothing to show here yet." : "Nothing in \(page.app.name) for “\(page.query)”")
                        .font(.system(size: 12.5)).foregroundStyle(.secondary).padding(.top, 30)
                    Spacer(minLength: 0)
                }
                .frame(maxWidth: .infinity)
            } else {
                sections(working: working)
            }
        }
    }

    private func sections(working: String?) -> some View {
        let cells = page.cells
        let sections = page.sections
        let starts = sections.indices.map { s in cells.firstIndex { $0.section == s } ?? 0 }
        return ScrollViewReader { proxy in
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(Array(sections.enumerated()), id: \.element.id) { s, section in
                        SectionLabel(title: section.title)
                        switch section.layout {
                        case "tiles", "posters":
                            grid(section, start: starts[s], columns: Page.columns(section.layout), working: working)
                                .padding(.bottom, 6)
                        default:
                            ForEach(Array(section.items.enumerated()), id: \.offset) { j, item in
                                let i = starts[s] + j
                                ItemRow(item: item, image: item.thumb.flatMap { model.thumbs[$0] },
                                        icon: model.icons[page.app.id], selected: i == page.index,
                                        working: working == item.id, pinned: model.isPinned(item.id), big: true,
                                        choose: { model.choosePage(i) })
                                    .modifier(pinMenu(item))
                                    .id("cell-\(i)")
                                chooserBar(item, index: i)
                            }
                        }
                    }
                }
                .padding(4)
            }
            .scrollIndicators(.never)
            .onChange(of: page.index) { _, index in
                if index >= 0 { proxy.scrollTo("cell-\(index)") }
            }
        }
    }

    private func grid(_ section: BrowseSection, start: Int, columns: Int, working: String?) -> some View {
        let poster = section.layout == "posters"
        let rows = stride(from: 0, to: section.items.count, by: columns).map { Array($0..<min($0 + columns, section.items.count)) }
        return VStack(alignment: .leading, spacing: 10) {
            ForEach(rows, id: \.first) { row in
                HStack(alignment: .top, spacing: poster ? 8 : 10) {
                    ForEach(0..<columns, id: \.self) { column in
                        if column < row.count {
                            let j = row[column], i = start + j, item = section.items[j]
                            ItemCard(item: item, image: item.thumb.flatMap { model.thumbs[$0] },
                                     icon: model.icons[page.app.id], poster: poster, selected: i == page.index,
                                     working: working == item.id, pinned: model.isPinned(item.id),
                                     choose: { model.choosePage(i) })
                                .modifier(pinMenu(item))
                                .frame(maxWidth: .infinity)
                                .id("cell-\(i)")
                        } else {
                            Color.clear.frame(maxWidth: .infinity, maxHeight: 1)
                        }
                    }
                }
                if let chooser = model.chooser, let j = row.first(where: { section.items[$0].id == chooser.item.id }),
                   start + j == page.index {
                    ChooserBar(model: model, chooser: chooser)
                }
            }
        }
    }

    private func pinMenu(_ item: Item) -> PinMenu {
        let row = Row.item(item, sourceApp: page.app.id)
        return PinMenu(pinned: model.isPinned(item.id), pinnable: model.pinnable(row) != nil) { model.togglePin(row) }
    }

    @ViewBuilder
    private func chooserBar(_ item: Item, index: Int) -> some View {
        if let chooser = model.chooser, chooser.item.id == item.id, index == page.index {
            ChooserBar(model: model, chooser: chooser)
        }
    }
}
