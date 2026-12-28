import AppKit
import SwiftUI

let base = FileManager.default.homeDirectoryForCurrentUser
    .appendingPathComponent("aui-probe-results/ipc/swiftui")
let bundleID = "agency.kumi.aui-probe.fixture.swiftui"

final class Model: ObservableObject {
    @Published var count = 0
    @Published var check = false
    @Published var field = ""
    @Published var area = ""
    @Published var popup = "Alpha"
    @Published var sheet = false
    @Published var popover = false
}
let model = Model()

var located: [String: NSView] = [:]

final class PaintView: NSView {
    var color: NSColor?
    var tick: UInt8?
    override var isFlipped: Bool { true }
    override func draw(_ dirtyRect: NSRect) {
        if let color = color {
            color.setFill()
            bounds.fill()
        }
        if let tick = tick {
            for bit in 0..<8 {
                let on = (tick >> UInt8(bit)) & 1 == 1
                NSColor(srgbRed: on ? 1 : 0, green: on ? 1 : 0, blue: on ? 1 : 0, alpha: 1).setFill()
                NSRect(x: Double(bit) * 14, y: 0, width: 12, height: 12).fill()
            }
        }
    }
}

struct Located: NSViewRepresentable {
    let name: String
    var color: NSColor? = nil
    func makeNSView(context: Context) -> PaintView {
        let v = PaintView()
        v.color = color
        if color != nil {
            v.setAccessibilityElement(true)
            v.setAccessibilityRole(.button)
            v.setAccessibilityLabel(name)
            v.setAccessibilityIdentifier(name)
        }
        located[name] = v
        return v
    }
    func updateNSView(_ v: PaintView, context: Context) {
        located[name] = v
    }
}

struct ChildContent: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Located(name: "probe-mark-child", color: NSColor(srgbRed: 0, green: 1, blue: 0, alpha: 1))
                .frame(width: 120, height: 60)
            Button("probe-native-child") {}
        }
        .padding(20)
    }
}

struct Content: View {
    @ObservedObject var m: Model
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .top, spacing: 8) {
                Located(name: "probe-mark-a", color: NSColor(srgbRed: 1, green: 0, blue: 1, alpha: 1))
                    .frame(width: 60, height: 40)
                Located(name: "tick").frame(width: 112, height: 12)
                Spacer()
            }
            HStack(alignment: .top, spacing: 40) {
                VStack(alignment: .leading, spacing: 12) {
                    HStack {
                        Button("probe-button") { m.count += 1 }
                            .background(Located(name: "button"))
                        Text("count \(m.count)").accessibilityIdentifier("probe-count")
                    }
                    Toggle("probe-check", isOn: $m.check)
                    TextField("", text: $m.field)
                        .accessibilityIdentifier("probe-field")
                        .background(Located(name: "field"))
                        .frame(width: 320)
                    TextEditor(text: $m.area)
                        .accessibilityIdentifier("probe-area")
                        .frame(width: 320, height: 120)
                    Picker("", selection: $m.popup) {
                        Text("Alpha").tag("Alpha")
                        Text("Beta").tag("Beta")
                        Text("Gamma").tag("Gamma")
                    }
                    .labelsHidden()
                    .accessibilityIdentifier("probe-popup")
                    .frame(width: 200)
                }
                ScrollView {
                    VStack(alignment: .leading, spacing: 10) {
                        Text("row 0")
                            .accessibilityIdentifier("probe-first-row")
                            .background(Located(name: "row0"))
                        ForEach(1..<40, id: \.self) { i in
                            Text("row \(i)")
                        }
                        Text("last row").accessibilityIdentifier("probe-last-row")
                    }
                    .frame(width: 220, alignment: .leading)
                }
                .accessibilityIdentifier("probe-scroll")
                .background(Located(name: "scroll"))
                .frame(width: 250, height: 240)
            }
            Spacer()
            HStack {
                Spacer()
                Located(name: "probe-mark-b", color: NSColor(srgbRed: 0, green: 1, blue: 1, alpha: 1))
                    .frame(width: 60, height: 40)
                    .popover(isPresented: $m.popover, arrowEdge: .trailing) { ChildContent() }
            }
        }
        .padding(16)
        .frame(width: 1000, height: 620)
        .sheet(isPresented: $m.sheet) { ChildContent().frame(width: 380, height: 200) }
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let window = NSWindow(
    contentRect: NSRect(x: 80, y: 100, width: 1000, height: 620),
    styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
window.title = "aui-probe SwiftUI"
window.isReleasedWhenClosed = false
window.contentView = NSHostingView(rootView: Content(m: model))
window.orderFront(nil)
var cover: NSWindow?

@MainActor func flip(_ f: NSRect) -> [Double] {
    let h = NSScreen.screens.first?.frame.height ?? 0
    return [Double(f.minX), Double(h - f.maxY), Double(f.width), Double(f.height)]
}
@MainActor func place(_ name: String) -> Any {
    guard let v = located[name], let w = v.window, w.isVisible else { return NSNull() }
    return flip(w.convertToScreen(v.convert(v.bounds, to: nil)))
}
@MainActor func firstView(_ root: NSView?, _ match: (NSView) -> Bool) -> NSView? {
    guard let root = root else { return nil }
    if match(root) { return root }
    for v in root.subviews {
        if let hit = firstView(v, match) { return hit }
    }
    return nil
}

var ack = 0
var fires = 0
var row0Start: Double?

@MainActor func handle(_ op: String, _ arg: String) {
    switch (op, arg) {
    case ("activate", _):
        app.activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
    case ("open", "sheet"): model.sheet = true
    case ("open", "popover"): model.popover = true
    case ("close", _):
        model.sheet = false
        model.popover = false
    case ("state", "minimize"): window.miniaturize(nil)
    case ("state", "hide"): app.hide(nil)
    case ("state", "cover"):
        let c = NSWindow(
            contentRect: window.frame.insetBy(dx: -30, dy: -30), styleMask: .borderless,
            backing: .buffered, defer: false)
        c.isReleasedWhenClosed = false
        c.backgroundColor = .gray
        c.orderFrontRegardless()
        cover = c
    case ("state", "restore"):
        cover?.orderOut(nil)
        cover = nil
        if app.isHidden { app.unhideWithoutActivation() }
        if window.isMiniaturized { window.deminiaturize(nil) }
    case ("reset", "field"): model.field = ""
    case ("reset", "area"): model.area = ""
    case ("quit", _): app.terminate(nil)
    default: break
    }
}

@MainActor func state() -> [String: Any] {
    var scroll = 0.0
    if let row = place("row0") as? [Double], let area = place("scroll") as? [Double] {
        let offset = row[1] - area[1]
        if row0Start == nil { row0Start = offset }
        scroll = (row0Start ?? offset) - offset
    }
    let field = firstView(window.contentView) { ($0 as? NSTextField)?.isEditable == true } as? NSTextField
    let area = firstView(window.contentView) { $0 is NSTextView && !($0 as! NSTextView).isFieldEditor }
        as? NSTextView
    let open = model.sheet || model.popover
    return [
        "ack": ack,
        "pid": Int(ProcessInfo.processInfo.processIdentifier),
        "bundle": bundleID,
        "tick": (fires / 2) & 0xff,
        "kinds": ["sheet", "popover", "cover", "minimize", "hide"],
        "main": [
            "id": window.windowNumber, "frame": flip(window.frame),
            "scale": Double(window.backingScaleFactor),
        ] as [String: Any],
        "marks": [
            "a": place("probe-mark-a"), "b": place("probe-mark-b"),
            "child": open ? place("probe-mark-child") : (NSNull() as Any),
        ] as [String: Any],
        "controls": ["button": place("button"), "field": place("field"), "scroll": place("scroll")]
            as [String: Any],
        "model": [
            "button_count": model.count, "check": model.check,
            "field": model.field, "field_raw": field?.stringValue ?? model.field,
            "area": model.area, "area_raw": area?.string ?? model.area,
            "popup": model.popup, "scroll": scroll,
        ] as [String: Any],
    ]
}

@MainActor func poll() {
    fires += 1
    var wrote = false
    if let d = try? Data(contentsOf: base.appendingPathComponent("cmd.json")),
        let c = (try? JSONSerialization.jsonObject(with: d)) as? [String: Any],
        let id = c["id"] as? Int, id > ack
    {
        ack = id
        handle(c["op"] as? String ?? "", c["arg"] as? String ?? "")
        wrote = true
    }
    if fires % 2 == 0 || wrote {
        if let t = located["tick"] as? PaintView {
            t.tick = UInt8((fires / 2) & 0xff)
            t.needsDisplay = true
        }
        if let d = try? JSONSerialization.data(withJSONObject: state()) {
            try? d.write(to: base.appendingPathComponent("state.json"), options: .atomic)
        }
    }
}

try? FileManager.default.createDirectory(at: base, withIntermediateDirectories: true)
let awake = ProcessInfo.processInfo.beginActivity(
    options: .userInitiatedAllowingIdleSystemSleep, reason: "aui-probe test window")
let timer = Timer(timeInterval: 0.05, repeats: true) { _ in
    MainActor.assumeIsolated { poll() }
}
RunLoop.main.add(timer, forMode: .common)
app.run()
