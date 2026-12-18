import SwiftUI
import WidgetKit

@main struct FabricLab: App {
    @Environment(\.scenePhase) var phase
    @State private var app = "topics"
    @State private var focus: UInt64 = 0
    @State private var session: FabricSession?

    var body: some Scene {
        WindowGroup {
            VStack {
                Picker("Presentation", selection: $app) {
                    Text("Topics").tag("topics")
                    Text("Studio light").tag("studio")
                }.pickerStyle(.segmented).padding(.horizontal)
                if phase == .active, let session {
                    Reader(app: app, session: session, focus: app == "topics" ? focus : 0)
                        .id("\(app)/\(focus)")
                }
            }
            .onOpenURL { url in
                guard url.scheme == "fabric-lab", url.host == "open",
                      let value = UInt64(url.lastPathComponent), value > 0 else { return }
                app = "topics"
                focus = value
            }
            .task(id: phase) {
                guard phase == .active else { session = nil; return }
                session = try? FabricSession(URL.documentsDirectory.path)
                guard let url = Snapshot.file else { return }
                do {
                    guard let session else { throw CocoaError(.fileReadUnknown) }
                    let channel = try Channel("card", target: "widget", session: session)
                    defer { ui_stop(channel.handle) }
                    let (frames, out) = AsyncStream<Screen>.makeStream(bufferingPolicy: .bufferingNewest(1))
                    DispatchQueue.global().async {
                        while let screen = channel.next() { out.yield(screen) }
                        out.finish()
                    }
                    for await screen in frames {
                        guard screen.status == "current" else { break }
                        let rows = screen.root.children.prefix(5).map {
                            Snapshot.Row(id: $0.value, title: $0.text, detail: $0.key)
                        }
                        let snapshot = Snapshot(date: Date(), heading: screen.root.text, rows: rows)
                        do {
                            try JSONEncoder().encode(snapshot).write(to: url, options: .atomic)
                            WidgetCenter.shared.reloadTimelines(ofKind: "Fabric")
                        } catch {
                            NSLog("Fabric widget snapshot unavailable")
                            break
                        }
                    }
                } catch { NSLog("Fabric widget subscription unavailable") }
                if !Task.isCancelled {
                    try? FileManager.default.removeItem(at: url)
                    WidgetCenter.shared.reloadTimelines(ofKind: "Fabric")
                }
            }
        }
    }
}
