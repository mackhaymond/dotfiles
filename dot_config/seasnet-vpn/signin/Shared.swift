// What both windows share: the login and IdP URL gates, the look, and the pipe to seasnet-vpn.
import Cocoa
import SwiftUI

let windowTitle = "UCLA VPN Sign-In"

enum Contract {
    /// UCLA spreads VPN logins over numbered gateways (v2, v5, v6 … seen).
    static let gatewayPattern = #"^v[1-9][0-9]?\.ssl\.vpn\.ucla\.edu$"#
    static let loginPath = "/+CSCOE+/saml/sp/login"

    static func isGateway(_ host: String) -> Bool {
        host.range(of: gatewayPattern, options: .regularExpression) != nil
    }

    /// The attempt's gateway: the host of its login URL, if that URL is one.
    static func gateway(of raw: String) -> String? {
        accepts(raw) ? URLComponents(string: raw)?.host?.lowercased() : nil
    }

    /// Same gate as seasnet-vpn's login_url_ok.
    static func accepts(_ raw: String) -> Bool {
        guard !raw.isEmpty, raw.count < 8192,
              raw.unicodeScalars.allSatisfy({ $0.value > 32 && $0.value < 127 }),
              let url = URLComponents(string: raw), url.scheme?.lowercased() == "https",
              isGateway(url.host?.lowercased() ?? ""), url.percentEncodedPath == loginPath,
              url.user == nil, url.password == nil, url.port == nil || url.port == 443 else { return false }
        return true
    }

    /// UCLA's IdP, where the gateway sends a login with its SAML request.
    static let idpHost = "shb.ais.ucla.edu"
    static let idpPath = "/shibboleth-idp/profile/SAML2/Redirect/SSO"
    // The ASA appends is_passive and entity_id after the signature (seen live 2026-12-01).
    static let idpQuery: Set<String> = ["SAMLRequest", "RelayState", "SigAlg", "Signature", "is_passive", "entity_id"]

    /// A navigation to the IdP's SSO endpoint, well formed or not.
    static func isIdP(_ url: URL) -> Bool {
        url.scheme?.lowercased() == "https" && url.host?.lowercased() == idpHost && url.path == idpPath
    }

    /// Same gate as seasnet-vpn's idp_url_ok: the gateway's SAML request to the IdP and
    /// nothing else. The card signs over it and vlt opens it, so it is held to one shape.
    static func acceptsIdP(_ raw: String) -> Bool {
        guard !raw.isEmpty, raw.utf8.count <= 4096,
              raw.unicodeScalars.allSatisfy({ $0.value > 32 && $0.value < 127 }), !raw.contains("#"),
              let url = URLComponents(string: raw), url.scheme == "https", url.host == idpHost,
              url.port == nil, url.user == nil, url.password == nil, url.percentEncodedPath == idpPath,
              let items = url.percentEncodedQueryItems else { return false }
        let names = items.map(\.name)
        // SAMLRequest, not empty; RelayState, SigAlg and Signature at most once each, and
        // may be empty. vlt holds it to the same.
        guard Set(names).count == names.count, Set(names).isSubset(of: idpQuery),
              items.allSatisfy({ $0.value != nil }),
              items.first(where: { $0.name == "SAMLRequest" })?.value?.isEmpty == false else { return false }
        return true
    }

    /// Why `acceptsIdP` said no, for the trace: a reason word and, for the query, its
    /// parameter NAMES only (anything but letters and _ becomes x). Never a value.
    static func idpRefusal(_ raw: String) -> String {
        if raw.isEmpty || raw.utf8.count > 4096 { return "length" }
        if !raw.unicodeScalars.allSatisfy({ $0.value > 32 && $0.value < 127 }) || raw.contains("#") { return "chars" }
        guard let url = URLComponents(string: raw) else { return "parse" }
        if url.scheme != "https" || url.host != idpHost || url.port != nil || url.user != nil || url.password != nil { return "host" }
        if url.percentEncodedPath != idpPath { return "path" }
        guard let items = url.percentEncodedQueryItems else { return "noquery" }
        let names = items.prefix(10).map { item -> String in
            let ok = (1...24).contains(item.name.count) && item.name.allSatisfy({ $0 == "_" || ($0.isASCII && $0.isLetter) })
            return (ok ? item.name : "x") + (item.value == nil ? "-" : item.value!.isEmpty ? "0" : "")
        }
        return "params:" + names.joined(separator: ",")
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
    static let ucla = pair(0x2774AE, 0x6DB3E8)
    static let uclaFill = pair(0x2774AE, 0x2F7FBD)
    static let cardFill = pair(0xFFFFFF, 0x24272B)
    static let matFill = pair(0xFBFCFD, 0x2C3035)
}

struct Tile: View {
    var size: CGFloat
    var body: some View {
        RoundedRectangle(cornerRadius: size * 0.27, style: .continuous)
            .fill(LinearGradient(colors: [Color(red: 0.24, green: 0.56, blue: 0.80),
                                          Color(red: 0.10, green: 0.33, blue: 0.54)],
                                 startPoint: .top, endPoint: .bottom))
            .overlay(RoundedRectangle(cornerRadius: size * 0.27, style: .continuous)
                .strokeBorder(.white.opacity(0.22), lineWidth: 0.75))
            .overlay(Image(systemName: "lock.shield.fill")
                .font(.system(size: size * 0.52, weight: .medium)).foregroundStyle(.white))
            .frame(width: size, height: size)
            .shadow(color: .black.opacity(0.18), radius: size * 0.1, y: size * 0.04)
            .accessibilityHidden(true)
    }
}

final class EscapeWindow: NSWindow {
    var onEscape: () -> Void = {}
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }
    override func cancelOperation(_ sender: Any?) { onEscape() }
    override func keyDown(with event: NSEvent) {
        if event.keyCode == 53 { onEscape() } else { super.keyDown(with: event) }
    }
}

/// The display being worked on, found by the pointer.
func workingArea() -> NSRect? {
    let pointer = NSEvent.mouseLocation
    return (NSScreen.screens.first { NSMouseInRect(pointer, $0.frame, false) } ?? NSScreen.main)?.visibleFrame
}

/// In front, on the Space in use, with the keys.
func bringUp(_ window: NSWindow) {
    window.animationBehavior = .alertPanel  // AppKit's own scale-in; follows Reduce Motion.
    window.orderFrontRegardless()
    NSApp.activate(ignoringOtherApps: true)
    window.makeKeyAndOrderFront(nil)
}

protocol HostingSizing: AnyObject { var sizingOptions: NSHostingSizingOptions { get set } }
extension NSHostingView: HostingSizing {}

func parse(_ line: String) -> [String: Any]? {
    (try? JSONSerialization.jsonObject(with: Data(line.utf8))) as? [String: Any]
}

func writeLine(_ message: [String: String]) {
    guard let data = try? JSONSerialization.data(withJSONObject: message, options: [.sortedKeys]) else { return }
    FileHandle.standardOutput.write(data + Data("\n".utf8))
}

/// NSApplication holds its delegate weakly.
private var appDelegate: NSApplicationDelegate?

func runAccessoryApp(_ delegate: NSApplicationDelegate) -> Never {
    signal(SIGPIPE, SIG_IGN)
    appDelegate = delegate
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    app.delegate = delegate
    app.run()
    exit(70)
}
