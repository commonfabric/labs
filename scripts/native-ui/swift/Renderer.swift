import SwiftUI
#if os(macOS)
import AppKit
#endif

struct Node: Decodable, Sendable {
    let action, kind, style, text, key: String
    let reviewBadge: String?
    func scene(_ id:String) -> Node? {
        if kind=="gpu-surface" && key==id { return self }
        for child in children {
            if let match=child.scene(id) { return match }
        }
        return nil
    }
    let size, value: Int
    let children: [Node]

    func find(_ label: String) -> Node? {
        if !action.isEmpty && text == label { return self }
        for child in children {
            if let match = child.find(label) { return match }
        }
        return nil
    }
}
struct Screen: Decodable, Sendable {
    let status: String
    let actionError: String?
    let cursor: Int
    let root: Node
}
struct Event: Encodable, Sendable {
    let action: String
    let value: Int
    let text: String
    init(_ node: Node? = nil, _ text: String = "") {
        action = node?.action ?? ""
        value = node?.value ?? 0
        self.text = text
    }
}
enum Delivery: Sendable {
    case frame(Screen)
    case command(String)
    case closed
}

final class FabricSession: @unchecked Sendable {
    let handle: OpaquePointer
    init(_ directory: String) throws {
        guard let h = ui_session_open(directory) else { throw CocoaError(.fileReadUnknown) }
        handle = h
    }
    deinit { ui_session_close(handle) }
}

// The reader retains the allocation until ui_next returns after cancellation.
final class Channel: @unchecked Sendable {
    let handle: OpaquePointer
    init(_ app: String, target: String = "swiftUI", session: FabricSession, focus:UInt64 = 0) throws {
        guard let h = ui_surface_open(session.handle, app, target, focus) else { throw CocoaError(.fileReadUnknown) }
        handle = h
    }
    deinit { ui_surface_close(handle) }
    func next() -> Screen? {
        guard let raw = ui_next(handle) else { return nil }
        defer { ui_release(raw) }
        return try? JSONDecoder().decode(Screen.self, from: Data(bytes: raw, count: strlen(raw)))
    }
}

final class Feed: Sendable {
    let channel: Channel
    let messages: AsyncStream<Delivery>
    init(app:String, session: FabricSession, focus:UInt64=0, commands: Bool = false) throws {
        channel = try Channel(app, session: session, focus: focus)
        let (stream, continuation) = AsyncStream<Delivery>.makeStream(bufferingPolicy: .bufferingNewest(8))
        messages = stream
        DispatchQueue.global().async { [channel] in
            defer { continuation.yield(.closed); continuation.finish() }
            while let screen = channel.next() { continuation.yield(.frame(screen)) }
        }
        if commands {
            DispatchQueue.global().async {
                while let line = readLine() { continuation.yield(.command(line)) }
            }
        }
    }
    func send(_ event: Event) throws {
        let data = try JSONEncoder().encode(event)
        let accepted = data.withUnsafeBytes { buffer in
            ui_event(channel.handle, buffer.bindMemory(to: UInt8.self).baseAddress, buffer.count)
        }
        if !accepted { throw CocoaError(.fileWriteUnknown) }
    }
    func stop() { ui_stop(channel.handle) }
}

let accent = Color(red: 0.06, green: 0.35, blue: 0.31)

struct Input: View {
    let node: Node
    let snapshot: Bool
    let send: (Event) -> Void
    @State private var draft = ""
    var valid: Bool { !draft.isEmpty && draft.unicodeScalars.count <= 500 }
    var body: some View {
        HStack {
            if snapshot {
                // ImageRenderer does not capture AppKit controls.
                Text(node.text).foregroundStyle(.secondary)
                Spacer()
            } else {
                TextField(node.text, text: $draft).textFieldStyle(.plain)
                    .onSubmit { if valid { send(Event(node, draft)); draft = "" } }
            }
            Button { send(Event(node, draft)); draft = "" } label: {
                Image(systemName: "arrow.up.circle.fill").font(.title).foregroundStyle(accent)
            }.disabled(!valid).accessibilityLabel("Submit")
        }.padding(12).background(accent.opacity(0.07), in: RoundedRectangle(cornerRadius: 14))
    }
}

struct Choices: View {
    let node: Node
    let send: (Event) -> Void
    @State private var open = false
    @State private var filter = ""

    var body: some View {
        Button {
            filter = ""
            open = true
        } label: {
            Label(node.text, systemImage: "list.bullet")
        }
        .foregroundStyle(accent)
        .popover(isPresented: $open, arrowEdge: .bottom) {
            VStack(alignment: .leading) {
                TextField("Filter by name or number", text: $filter)
                    .textFieldStyle(.roundedBorder)
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 12) {
                        ForEach(node.children.filter {
                            filter.isEmpty || $0.text.localizedCaseInsensitiveContains(filter)
                                || String($0.value).contains(filter)
                        }, id: \.value) { entry in
                            Button {
                                open = false
                                send(Event(entry))
                            } label: {
                                HStack(alignment: .top) {
                                    Text("#" + String(entry.value)).monospacedDigit().foregroundStyle(accent)
                                    Text(entry.text).lineLimit(3).multilineTextAlignment(.leading)
                                }.frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
                            }.buttonStyle(.plain).disabled(entry.action.isEmpty)
                        }
                    }
                }
            }.padding(12).frame(width: 360, height: 410)
        }
    }
}

struct Render: View {
    let node: Node
    let snapshot: Bool
    let send: (Event) -> Void

    var children: some View {
        ForEach(node.children.indices, id: \.self) { i in
            Render(node: node.children[i], snapshot: snapshot, send: send)
        }
    }
    var spacing: CGFloat { CGFloat(min(80, max(0, node.size))) }
    @ViewBuilder var label: some View {
        let content = Text(node.text).fixedSize(horizontal: false, vertical: true)
        switch node.style {
        case "title": content.font(.system(size: 29, weight: .bold, design: .rounded)).accessibilityAddTraits(.isHeader)
        case "accent": content.font(.headline).foregroundStyle(accent)
        case "muted": content.foregroundStyle(.secondary)
        case "headline": content.font(.headline)
        default: content.font(.system(size: 16)).lineSpacing(3)
        }
    }
    var body: some View {
        switch node.kind {
        case "gpu-surface": ScenePanel(node:node,snapshot:snapshot,send:send)
        case "swift-scroll":
            if snapshot { children } else { ScrollView { children } }
        case "swift-vstack":
            let stack = VStack(alignment: .leading, spacing: spacing) { children }
                .frame(maxWidth: .infinity, alignment: .leading)
            if node.style == "card" {
                stack.padding(13).background(accent.opacity(0.055), in: RoundedRectangle(cornerRadius: 15))
            } else { stack }
        case "swift-hstack": HStack(spacing: spacing) { children }
        case "swift-text": label
        case "swift-divider": Divider()
        case "swift-spacer": Spacer()
        case "trusted-swift-button":
            if let badge = node.reviewBadge, !badge.isEmpty {
                VStack(alignment: .leading, spacing: 9) {
                    Label(badge, systemImage: "checkmark.shield").font(.caption.bold())
                    Text(node.style).fixedSize(horizontal: false, vertical: true)
                    if !node.action.isEmpty {
                        Button(node.text) { send(Event(node)) }.buttonStyle(.borderedProminent)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading).padding(14)
                .background(Color.teal.opacity(0.11), in: RoundedRectangle(cornerRadius: 14))
                .fixedSize(horizontal: false, vertical: true)
            }
        case "swift-picker":
            if snapshot { Text(node.text).foregroundStyle(accent) }
            else { Choices(node: node, send: send) }
        case "swift-button":
            Button(node.text) { send(Event(node)) }.foregroundStyle(accent).disabled(node.action.isEmpty)
        case "swift-field": Input(node: node, snapshot: snapshot, send: send).id(node.action).disabled(node.action.isEmpty)
        default: Text("Unsupported control").foregroundStyle(.red)
        }
    }
}

struct Surface: View {
    let root: Node
    let snapshot: Bool
    let send: (Event) -> Void
    var body: some View {
        Render(node: root, snapshot: snapshot, send: send)
            .buttonStyle(.plain).padding(24)
    }
}

struct Reader: View {
    let app: String
    var session: FabricSession?
    var focus: UInt64 = 0
    @StateObject private var mode=SceneMode()
    @State private var screen: Screen?
    @State private var problem = false
    @State private var feed: Feed?
    func send(_ event: Event) {
        do { try feed?.send(event) } catch { problem = true; screen = nil }
    }
    var body: some View {
        VStack {
            if problem { Text("Subscription ended. Reopen this window.") }
            else if let screen {
                if screen.status == "stored" { Text("Stored snapshot") }
                if let error = screen.actionError { Text(error).foregroundStyle(.red) }
                if let key=mode.expanded, let scene=screen.root.scene(key) {
                    ScenePanel(node:scene,snapshot:false,send:send,expanded:true)
                } else {
                    Surface(root: screen.root, snapshot: false, send: send)
                }
            } else { ProgressView() }
        }.environmentObject(mode).task {
            do {
                let source = try Feed(app:app,session:session ?? FabricSession(".."),focus:focus)
                feed = source
                defer { source.stop() }
                for await update in source.messages {
                    if case .frame(let next) = update { screen = next }
                }
            } catch { }
            screen = nil
            problem = true
        }.frame(minHeight: 300)
    }
}

#if os(macOS)
// A CLI executable has no application bundle to create the initial window.
@MainActor private func desktop() {
    let app = NSApplication.shared
    app.setActivationPolicy(.regular)
    let window = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: 460, height: 700),
        styleMask: [.titled, .closable, .miniaturizable, .resizable],
        backing: .buffered, defer: false
    )
    window.isReleasedWhenClosed = false
    window.title = "Common Fabric · SwiftUI"
    let host = NSHostingView(rootView: Reader(app:CommandLine.arguments[1]))
    host.sizingOptions = []
    window.contentView = host
    window.contentMinSize = NSSize(width: 380, height: 320)
    window.center()
    let observer = NotificationCenter.default.addObserver(
        forName: NSWindow.willCloseNotification, object: window, queue: .main
    ) { _ in NSApplication.shared.terminate(nil) }
    window.makeKeyAndOrderFront(nil)
    app.activate(ignoringOtherApps: true)
    app.run()
    NotificationCenter.default.removeObserver(observer)
}

@main struct Renderer {
    @MainActor static func main() async throws {
        let args = CommandLine.arguments
        guard args.count >= 2 else { throw CocoaError(.fileReadInvalidFileName) }
        if args.count == 2 { desktop(); return }
        guard args.count >= (args[2] == "--press" ? 5 : 4) else {
            throw CocoaError(.fileReadInvalidFileName)
        }
        NSApplication.shared.setActivationPolicy(.prohibited)
        let watch = args[2] == "--watch"
        let source = try Feed(app:args[1],session:FabricSession(".."),commands: watch)
        defer { source.stop() }
        var current: Screen?
        var number = 0
        for await update in source.messages {
            switch update {
            case .frame(let next):
                number += 1
                current = next
                if number == 1 && args[2] == "--press" {
                    try act(source, next, args[4], args.count > 5 ? args[5] : "")
                    continue
                }
                let path = watch ? args[3] + "-\(number).png" : args[3]
                try capture(next, path)
                if !watch { return }
            case .command(let line):
                if line == "quit" { return }
                let pieces = line.components(separatedBy: "\t")
                guard let screen = current else { throw CocoaError(.fileReadUnknown) }
                try act(source, screen, pieces[0], pieces.count > 1 ? pieces[1] : "")
            case .closed: throw CocoaError(.fileReadUnknown)
            }
        }
    }
    static func act(_ source: Feed, _ screen: Screen, _ title: String, _ text: String) throws {
        guard let node = screen.root.find(title) else { throw CocoaError(.validationMissingMandatoryProperty) }
        try source.send(Event(node, text))
    }
    @MainActor static func capture(_ screen: Screen, _ path: String) throws {
        try ScenePanel.check(screen.root)
        let view = Surface(root: screen.root, snapshot: true, send: { _ in })
            .frame(width: 390).background(Color.white).environment(\.colorScheme, .light)
        let image = ImageRenderer(content: view)
        image.scale = 2
        guard let cg = image.cgImage,
              let png = NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:])
        else { throw CocoaError(.fileWriteUnknown) }
        try png.write(to: URL(fileURLWithPath: path))
        func text(_ node: Node) -> [String] { (node.kind == "trusted-swift-button" ? [node.style, node.text] : [node.text]) + node.children.flatMap(text) }
        try FileHandle.standardOutput.write(contentsOf: JSONEncoder().encode(text(screen.root)) + Data([10]))
    }
}
#endif
