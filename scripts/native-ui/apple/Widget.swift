import SwiftUI
import WidgetKit

extension Snapshot: TimelineEntry {}

struct Provider: TimelineProvider {
    func placeholder(in context: Context) -> Snapshot {
        Snapshot(date: .now, heading: "Fabric", rows: [])
    }
    func getSnapshot(in context: Context, completion: @escaping (Snapshot) -> Void) {
        completion(current())
    }
    func current() -> Snapshot {
        if let url = Snapshot.file, let bytes = try? Data(contentsOf: url),
           let snapshot = try? JSONDecoder().decode(Snapshot.self, from: bytes),
           snapshot.date.addingTimeInterval(3600) > .now { return snapshot }
        return Snapshot(date: .now, heading: "Open Fabric to refresh", rows: [])
    }
    func getTimeline(in context: Context, completion: @escaping (Timeline<Snapshot>) -> Void) {
        let snapshot = current()
        let expires = Snapshot(date: snapshot.date.addingTimeInterval(3600), heading: "Open Fabric to refresh", rows: [])
        completion(Timeline(entries: [snapshot, expires], policy: .atEnd))
    }
}

struct WidgetView: View {
    @Environment(\.widgetFamily) var family
    let snapshot: Snapshot
    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            Text(snapshot.heading).font(.caption.bold()).foregroundStyle(.mint)
            ForEach(snapshot.rows.prefix(family == .systemSmall ? 1 : family == .systemMedium ? 2 : 5)) { row in
                if let url = row.link {
                    Link(destination: url) {
                        VStack(alignment: .leading) {
                            Text(row.title).font(.headline).lineLimit(family == .systemSmall ? 3 : 1)
                            Text(row.detail).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                }
            }
        }.frame(maxWidth: .infinity, alignment: .leading)
         .foregroundStyle(.white)
         .containerBackground(Color(red: 0.06, green: 0.22, blue: 0.2), for: .widget)
    }
}

@main struct FabricWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "Fabric", provider: Provider()) { WidgetView(snapshot: $0) }
            .configurationDisplayName("Fabric")
            .description("Recent discussions from your local board.")
            .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
    }
}
