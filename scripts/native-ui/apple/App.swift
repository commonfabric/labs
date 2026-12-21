import SwiftUI
import WidgetKit

@main struct FabricLab: App {
    @Environment(\.scenePhase) var phase
    @State private var app: String = {
        let args = ProcessInfo.processInfo.arguments
        if let flag = args.firstIndex(of: "--view"), args.indices.contains(flag + 1),
           ["native", "studio", "web"].contains(args[flag + 1]) {
            return args[flag + 1]
        }
        return "topics"
    }()
    @State private var focus: UInt64 = 0
    @StateObject private var reader = AppReader(.documentsDirectory, withdraw: FabricLab.withdrawWidget)

    private static func withdrawWidget() throws {
        guard let url = Snapshot.file else { return }
        try Snapshot.publish(nil, to: url)
        WidgetCenter.shared.reloadTimelines(ofKind: "Fabric")
    }

    private func clearWidget() {
        do { try Self.withdrawWidget() }
        catch { NSLog("Could not remove the widget snapshot") }
    }

    var body: some Scene {
        WindowGroup {
            VStack {
                HStack {
                    Picker("Presentation", selection: $app) {
                        Text("Topics").tag("topics")
                        Text("Data").tag("native")
                        Text("Web").tag("web")
                        Text("Light").tag("studio")
                    }.pickerStyle(.segmented)
                    StorageMenu(reader: reader).labelStyle(.iconOnly)
                }.padding(.horizontal)
                if let problem = reader.message { Text(problem) }
                if reader.signedOut { Text("Session closed") }
                if phase == .active, let session = reader.session {
                    Group {
                        if app == "web" {
                            MixedReader(session: session, directory: .documentsDirectory)
                        } else if app == "native" {
                            NativeTopics(session: session, directory: .documentsDirectory)
                        } else {
                            Reader(app: app, session: session, focus: app == "topics" ? focus : 0)
                                .id("\(app)/\(focus)")
                        }
                    }.id(ObjectIdentifier(session))
                }
            }
            .frame(maxHeight: .infinity, alignment: .top)
            .onOpenURL { url in
                guard url.scheme == "fabric-lab" else { return }
                if url.host == "view", ["topics", "native", "studio", "web"].contains(url.lastPathComponent) {
                    app = url.lastPathComponent
                    return
                }
                guard url.host == "open",
                      let value = UInt64(url.lastPathComponent), value > 0 else { return }
                app = "topics"
                focus = value
            }
            .task(id: phase) {
                if phase == .active && UIApplication.shared.isProtectedDataAvailable {
                    reader.activate()
                } else { reader.suspend() }
            }
            .onReceive(NotificationCenter.default.publisher(
                for: UIApplication.protectedDataWillBecomeUnavailableNotification
            )) { _ in reader.suspend() }
            .onReceive(NotificationCenter.default.publisher(
                for: UIApplication.protectedDataDidBecomeAvailableNotification
            )) { _ in
                if phase == .active && reader.session == nil { reader.activate() }
            }
            .onChange(of: reader.message) { _, message in if message != nil { clearWidget() } }
            .task(id: reader.session.map(ObjectIdentifier.init)) {
                guard let session = reader.session, let url = Snapshot.file else { return }
                do {
                    let channel = try Channel("card", target: "widget", session: session)
                    defer { ui_stop(channel.handle) }
                    let (frames, out) = AsyncStream<Screen>.makeStream(bufferingPolicy: .bufferingNewest(1))
                    DispatchQueue.global().async {
                        while let screen = channel.next() { out.yield(screen) }
                        out.finish()
                    }
                    for await screen in frames {
                        guard !Task.isCancelled, reader.session === session else { return }
                        guard screen.status == "current" else { break }
                        let rows = screen.root.children.prefix(5).map {
                            Snapshot.Row(id: $0.value, title: $0.text, detail: $0.key)
                        }
                        let snapshot = Snapshot(date: Date(), heading: screen.root.text, rows: rows)
                        do {
                            try Snapshot.publish(snapshot, to: url)
                            WidgetCenter.shared.reloadTimelines(ofKind: "Fabric")
                        } catch {
                            NSLog("Fabric widget snapshot unavailable")
                            break
                        }
                    }
                } catch { NSLog("Fabric widget subscription unavailable") }
                if !Task.isCancelled && reader.session === session { clearWidget() }
            }
        }
    }
}
