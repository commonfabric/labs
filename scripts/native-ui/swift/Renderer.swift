import SwiftUI
import AppKit

struct Node: Decodable, Sendable {
    let action, kind, style, text: String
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

final class Feed: Sendable {
    let process = Process()
    let input = Pipe()
    let messages: AsyncStream<Delivery>
    init(commands: Bool = false) throws {
        process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        process.arguments = ["python3", "render.py", CommandLine.arguments[1], "swiftUI"]
        let output = Pipe()
        process.standardOutput = output
        process.standardInput = input
        let (stream, continuation) = AsyncStream<Delivery>.makeStream()
        messages = stream
        try process.run()
        DispatchQueue.global().async {
            defer { continuation.yield(.closed); continuation.finish() }
            var buffer = Data()
            while true {
                let bytes = output.fileHandleForReading.availableData
                if bytes.isEmpty { return }
                buffer.append(bytes)
                while let line = buffer.firstIndex(of: 10) {
                    guard let next = try? JSONDecoder().decode(Screen.self, from: buffer[..<line]) else { return }
                    continuation.yield(.frame(next))
                    buffer.removeSubrange(...line)
                }
            }
        }
        if commands {
            DispatchQueue.global().async {
                while let line = readLine() { continuation.yield(.command(line)) }
            }
        }
    }
    func send(_ event: Event) throws {
        var data = try JSONEncoder().encode(event)
        data.append(10)
        try input.fileHandleForWriting.write(contentsOf: data)
    }
    func stop() { try? input.fileHandleForWriting.close() }
}

let accent = Color(red: 0.06, green: 0.35, blue: 0.31)

struct Input: View {
    let node: Node
    let snapshot: Bool
    let send: (Event) -> Void
    @State private var draft = ""
    var body: some View {
        HStack {
            if snapshot {
                // ImageRenderer does not capture AppKit controls.
                Text(node.text).foregroundStyle(.secondary)
                Spacer()
            } else {
                TextField(node.text, text: $draft).textFieldStyle(.plain)
                    .onSubmit { if !draft.isEmpty { send(Event(node, draft)); draft = "" } }
            }
            Button { send(Event(node, draft)); draft = "" } label: {
                Image(systemName: "arrow.up.circle.fill").font(.title).foregroundStyle(accent)
            }.disabled(draft.isEmpty).accessibilityLabel("Submit")
        }.padding(12).background(accent.opacity(0.07), in: RoundedRectangle(cornerRadius: 14))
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
            VStack(alignment: .leading, spacing: 9) {
                Label("Fabric · verified", systemImage: "checkmark.shield.fill").font(.caption.bold())
                Text(node.style).fixedSize(horizontal: false, vertical: true)
                if !node.action.isEmpty {
                    Button(node.text) { send(Event(node)) }.buttonStyle(.borderedProminent)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading).padding(14)
            .background(Color.teal.opacity(0.11), in: RoundedRectangle(cornerRadius: 14))
            .fixedSize(horizontal: false, vertical: true)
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
                Surface(root: screen.root, snapshot: false, send: send).id(screen.cursor)
            } else { ProgressView() }
        }.task {
            do {
                let source = try Feed()
                feed = source
                defer { source.stop() }
                for await update in source.messages {
                    if case .frame(let next) = update { screen = next }
                }
            } catch { }
            screen = nil
            problem = true
        }.frame(minWidth: 380, minHeight: 300)
    }
}

struct Desktop: App {
    var body: some Scene { WindowGroup { Reader() }.defaultSize(width: 400, height: 740) }
}

@main struct Renderer {
    @MainActor static func main() async throws {
        let args = CommandLine.arguments
        guard args.count >= 2 else { throw CocoaError(.fileReadInvalidFileName) }
        if args.count == 2 { Desktop.main(); return }
        NSApplication.shared.setActivationPolicy(.prohibited)
        let watch = args[2] == "--watch"
        let source = try Feed(commands: watch)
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
