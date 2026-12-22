import SwiftUI
#if os(macOS)
import AppKit
#endif

struct Node: Decodable, Sendable {
    let action, kind, style, text, key: String
    let reviewBadge, reviewSurface, reviewAction: String?
    let web: String?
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
    let implementedUI: String?
    init(_ node: Node? = nil, _ text: String = "", implementedUI: String? = nil) {
        self.implementedUI = implementedUI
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
    init(_ directory: String, replica key: Data) throws {
        guard key.count == 32, let h = key.withUnsafeBytes({ bytes in
            ui_session_with_replica(directory, bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count)
        }) else { throw CocoaError(.fileReadUnknown) }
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
    let session: FabricSession
    let channel: Channel
    let messages: AsyncStream<Delivery>
    init(app:String, session: FabricSession, focus:UInt64=0, commands: Bool = false) throws {
        self.session = session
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

private struct WebSession: EnvironmentKey {
    static let defaultValue: FabricSession? = nil
}

private extension EnvironmentValues {
    var webSession: FabricSession? {
        get { self[WebSession.self] }
        set { self[WebSession.self] = newValue }
    }
}

private struct WebLeaf: View {
    let node: Node
    let snapshot: Bool
    @Environment(\.webSession) private var session
    @State private var expanded = false

    var body: some View {
        if !snapshot, let session, let address = node.web, !address.isEmpty {
            DisclosureGroup(node.text, isExpanded: $expanded) {
                if expanded {
                    FabricWebView(session: session, address: address)
                        .frame(height: CGFloat(min(900, max(120, node.size))))
                }
            }
        } else {
            Text(node.text + " · Web view unavailable").foregroundStyle(.secondary)
        }
    }
}

struct Render: View {
    let node: Node
    let snapshot: Bool
    let send: (Event) -> Void

    var captureReview: ((String) -> Void)?

    var children: some View {
        ForEach(node.children.indices, id: \.self) { i in
            Render(node: node.children[i], snapshot: snapshot, send: send, captureReview: captureReview)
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
        case "web-view": WebLeaf(node: node, snapshot: snapshot).id(node.web)
        case "swift-divider": Divider()
        case "swift-spacer": Spacer()
        case "trusted-swift-button":
            if let badge = node.reviewBadge, !badge.isEmpty,
               let surface = node.reviewSurface, !surface.isEmpty,
               let action = node.reviewAction, !action.isEmpty {
                VStack(alignment: .leading, spacing: 9) {
                    Label(badge, systemImage: "checkmark.shield").font(.caption.bold())
                    Text(node.style).fixedSize(horizontal: false, vertical: true)
                    if !node.action.isEmpty {
                        Button(node.text) { send(Event(node, implementedUI: surface)) }.buttonStyle(.borderedProminent)
                            .background {
                                if let captureReview {
                                    Canvas(rendersAsynchronously: false) { _, size in
                                        if size.width > 0 && size.height > 0 { captureReview(node.action) }
                                    }
                                }
                            }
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
            if snapshot { Text(node.text).foregroundStyle(accent) }
            else { Button(node.text) { send(Event(node)) }.foregroundStyle(accent).disabled(node.action.isEmpty) }
        case "swift-field": Input(node: node, snapshot: snapshot, send: send).id(node.action).disabled(node.action.isEmpty)
        default: Text("Unsupported control").foregroundStyle(.red)
        }
    }
}

struct Surface: View {
    let root: Node
    let snapshot: Bool
    let send: (Event) -> Void
    var captureReview: ((String) -> Void)?
    var body: some View {
        Render(node: root, snapshot: snapshot, send: send, captureReview: captureReview)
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
        guard screen?.status == "current" else { return }
        do { try feed?.send(event) } catch { problem = true; screen = nil }
    }
    var body: some View {
        VStack {
            if problem { Text("Subscription ended. Reopen this window.") }
            else if let screen {
                if screen.status == "stored" { Text("Stored snapshot") }
                if let notice = screen.actionError { Text(notice).foregroundStyle(.secondary) }
                if let key=mode.expanded, let scene=screen.root.scene(key) {
                    ScenePanel(node:scene,snapshot:screen.status == "stored",send:send,expanded:true)
                } else {
                    Surface(root: screen.root, snapshot: screen.status == "stored", send: send)
                        .environment(\.webSession, feed?.session)
                        .disabled(screen.status != "current")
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

struct MixedReader: View {
    let session: FabricSession
    let directory: URL
    @StateObject private var activity = FabricObservation<[TopicSummary]>()
    @State private var source = "topics"
    @State private var address: String?
    @State private var split = false
    @State private var visible = true

    var body: some View {
        VStack {
            HStack {
                Picker("Web provider", selection: $source) {
                    Text("Topics").tag("topics")
                    Text("Studio light").tag("studio")
                    Text("Bulletin").tag("bulletin")
                }.labelsHidden().pickerStyle(.menu)
                Spacer()
                Button(split ? (visible ? "Hide second" : "Show second") : "Compare") {
                    if split { visible.toggle() }
                    else { split = true }
                }
                if split {
                    Button("Close second", systemImage: "xmark") {
                        split = false
                        visible = true
                    }.labelStyle(.iconOnly)
                }
            }.padding(.horizontal)
            if source == "topics" {
                if let data = activity.snapshot, let latest = data.value.first {
                    Text("Latest · \(latest.title) · \(latest.replyCount)")
                        .font(.headline).lineLimit(2).frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal)
                    if data.status == "stored" { Text("Stored activity") }
                } else if activity.error != nil { Text("Activity unavailable") }
            }
            if let address {
                GeometryReader { proxy in
                    let layout = proxy.size.width > 750 ? AnyLayout(HStackLayout()) : AnyLayout(VStackLayout())
                    layout {
                        FabricWebView(session: session, address: address)
                        if split {
                            FabricWebView(session: session, address: address, visible: visible)
                                .opacity(visible ? 1 : 0).allowsHitTesting(visible)
                                .accessibilityHidden(!visible)
                                .overlay { if !visible { Text("Second view paused") } }
                        }
                    }
                }
            } else { Text("Web provider unavailable") }
        }
        .task(id: source) {
            struct Catalog: Decodable { let sources: [String: String] }
            let path = directory.appendingPathComponent("catalog.json")
            address = try? JSONDecoder().decode(Catalog.self, from: Data(contentsOf: path)).sources[source]
            if source == "topics" {
                await activity.follow { try TopicsExports(session: session, directory: directory).activity() }
            }
        }
    }
}

#if os(macOS)
private struct DesktopReader: View {
    @StateObject private var reader = AppReader(URL(fileURLWithPath: ".."))
    @State private var web = true

    var body: some View {
        let events = NSWorkspace.shared.notificationCenter
        VStack {
            HStack {
                Picker("Presentation", selection: $web) {
                    Text("Web and data").tag(true)
                    Text("Data").tag(false)
                }.pickerStyle(.segmented).labelsHidden()
                StorageMenu(reader: reader)
            }.padding(.horizontal)
            if let problem = reader.message { Text(problem) }
            if let session = reader.session {
                Group {
                    if web { MixedReader(session: session, directory: reader.directory) }
                    else { NativeTopics(session: session, directory: reader.directory) }
                }.id(ObjectIdentifier(session))
            } else if reader.signedOut { Text("Signed out") }
        }
        .onAppear { reader.activate() }
        .onReceive(events.publisher(for: NSWorkspace.sessionDidResignActiveNotification)) { _ in reader.suspend() }
        .onReceive(events.publisher(for: NSWorkspace.screensDidSleepNotification)) { _ in reader.suspend() }
        .onReceive(events.publisher(for: NSWorkspace.sessionDidBecomeActiveNotification)) { _ in reader.activate() }
        .onReceive(events.publisher(for: NSWorkspace.screensDidWakeNotification)) { _ in reader.activate() }
    }
}

// A CLI executable has no application bundle to create the initial window.
@MainActor private func desktop() {
    let app = NSApplication.shared
    app.setActivationPolicy(.regular)
    let window = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: CommandLine.arguments[1] == "native" ? 1040 : 460, height: 700),
        styleMask: [.titled, .closable, .miniaturizable, .resizable],
        backing: .buffered, defer: false
    )
    window.isReleasedWhenClosed = false
    window.title = "Common Fabric · SwiftUI"
    let content: AnyView
    if CommandLine.arguments[1] == "native" {
        content = AnyView(DesktopReader())
    } else {
        content = AnyView(Reader(app: CommandLine.arguments[1]))
    }
    let host = NSHostingView(rootView: content)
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
    // The loopback fixture rejects an empty title. Keep the failed request
    // visible until the application explicitly acknowledges it.
    private static func verifyQueue() async throws {
        struct Reply: Decodable {
            let status: String
            let event: String?
        }
        let root = URL(fileURLWithPath: "..", isDirectory: true)
        let folder = root.appendingPathComponent(UUID().uuidString, isDirectory: true)
        let files = FileManager.default
        try files.createDirectory(at: folder, withIntermediateDirectories: false,
                                  attributes: [.posixPermissions: 0o700])
        try files.copyItem(at: root.appendingPathComponent("session.json"),
                           to: folder.appendingPathComponent("session.json"))
        let key = Data((0..<32).map { _ in UInt8.random(in: 0...255) })
        let session = try FabricSession(folder.path, replica: key)
        var erased = false
        defer {
            // Retry cleanup on any failed check in the disposable fixture.
            if !erased { _ = ui_session_forget_replica(session.handle) }
        }
        let address = try ReadingRoute.load(root)
        var updates = try session.queuedCalls().makeAsyncIterator()
        guard try await updates.next()?.isEmpty == true else { throw FabricError.invalidInterface }
        let prepared = try await session.request("prepare", address)
        let decoder = JSONDecoder()
        guard try decoder.decode(Reply.self, from: prepared).status == "prepared"
        else { throw FabricError.unavailable }
        let reply = try await session.request("queue", address, arguments: ["title": ""])
        let queued = try decoder.decode(Reply.self, from: reply)
        guard queued.status == "waiting", let id = queued.event else { throw FabricError.refused }
        while let calls = try await updates.next() {
            guard calls.count == 1, let item = calls.first, item.address == address,
                  item.event == id, !item.status.isEmpty else { throw FabricError.invalidInterface }
            if !item.dismissible { continue }
            print("Swift empty-title outcome", item.status)
            guard item.status == "refused" else { throw FabricError.invalidInterface }
            try await session.dismissQueued(item)
            guard try await updates.next()?.isEmpty == true else { throw FabricError.invalidInterface }
            erased = ui_session_forget_replica(session.handle)
            guard erased else { throw FabricError.unavailable }
            print("Swift observed and dismissed a refused request and erased the local replica")
            return
        }
        throw FabricError.withdrawn
    }

    @MainActor static func main() async throws {
        let args = CommandLine.arguments
        guard args.count >= 2 else { throw CocoaError(.fileReadInvalidFileName) }
        if args.count == 2 { desktop(); return }
        if args[2] == "--verify-data" {
            let topics = try TopicsExports(session: FabricSession(".."), directory: URL(fileURLWithPath: ".."))
            var list = try topics.activity().snapshots().makeAsyncIterator()
            guard let first = try await list.next(), let item = first.value.first else {
                throw FabricError.unavailable
            }
            var page = try await topics.detail(item.id, start: max(0, item.replies - 127)).snapshots().makeAsyncIterator()
            guard let initial = try await page.next(), initial.value.threads.first?.id == item.address else {
                throw FabricError.invalidInterface
            }
            let text = "Swift subscription check"
            guard try await topics.comment(text, on: item).status == "committed" else { throw FabricError.refused }
            guard let change = try await page.next(), let update = try await list.next(),
                  change.position == update.position,
                  change.value.replies.last?.value.text == text,
                  update.value.first?.replies == item.replies + 1
            else { throw FabricError.refused }
            print("Swift observed both changes after a signed reply")
            try await verifyQueue()
            return
        }
        guard args.count >= (args[2] == "--press" ? 5 : 4) else {
            throw CocoaError(.fileReadInvalidFileName)
        }
        NSApplication.shared.setActivationPolicy(.prohibited)
        let watch = args[2] == "--watch"
        let source = try Feed(app:args[1],session:FabricSession(".."),commands: watch)
        defer { source.stop() }
        var current: Screen?
        var displayedReview: String?
        var number = 0
        for await update in source.messages {
            switch update {
            case .frame(let next):
                number += 1
                if number == 1 && args[2] == "--press" {
                    try act(source, next, args[4], args.count > 5 ? args[5] : "", displayed: nil)
                    continue
                }
                let path = watch ? args[3] + "-\(number).png" : args[3]
                displayedReview = try capture(next, path)
                current = next
                if !watch { return }
            case .command(let line):
                if line == "quit" { return }
                let pieces = line.components(separatedBy: "\t")
                guard let screen = current else { throw CocoaError(.fileReadUnknown) }
                try act(source, screen, pieces[0], pieces.count > 1 ? pieces[1] : "", displayed: displayedReview)
                displayedReview = nil
            case .closed: throw CocoaError(.fileReadUnknown)
            }
        }
    }
    static func act(_ source: Feed, _ screen: Screen, _ title: String, _ text: String, displayed: String?) throws {
        guard let node = screen.root.find(title),
              node.kind != "trusted-swift-button" || displayed == node.action
        else { throw CocoaError(.validationMissingMandatoryProperty) }
        try source.send(Event(node, text, implementedUI: node.reviewSurface))
    }
    @MainActor static func capture(_ screen: Screen, _ path: String) throws -> String? {
        try ScenePanel.check(screen.root)
        // Only the synchronous draw of the button can supply this frame's token.
        var displayed: String?
        let view = Surface(root: screen.root, snapshot: true, send: { _ in },
                           captureReview: { displayed = $0 })
            .frame(width: 390).background(Color.white).environment(\.colorScheme, .light)
        let image = ImageRenderer(content: view)
        image.scale = 2
        guard let cg = image.cgImage,
              let png = NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:])
        else { throw CocoaError(.fileWriteUnknown) }
        try png.write(to: URL(fileURLWithPath: path))
        func text(_ node: Node) -> [String] { (node.kind == "trusted-swift-button" ? [node.style, node.text] : [node.text]) + node.children.flatMap(text) }
        try FileHandle.standardOutput.write(contentsOf: JSONEncoder().encode(text(screen.root)) + Data([10]))
        return displayed
    }
}
#endif
