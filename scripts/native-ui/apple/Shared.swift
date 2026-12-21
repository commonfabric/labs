import Foundation

// The extension reads only the public widget projection. The signer and the
// interactive subscriptions stay in the containing application's sandbox.
struct Snapshot: Codable {
    struct Row: Codable, Identifiable {
        let id: Int
        let title, detail: String
        var link: URL? { URL(string: "fabric-lab://open/\(id)") }
    }

    let date: Date
    let heading: String
    let rows: [Row]

    func isCurrent(at now: Date) -> Bool {
        date <= now && now.timeIntervalSince(date) < 3600
    }

    static func current(from url: URL?, at now: Date) -> Snapshot {
        if let url, let bytes = try? Data(contentsOf: url),
           let saved = try? JSONDecoder().decode(Self.self, from: bytes),
           saved.isCurrent(at: now) {
            return saved
        }
        return Snapshot(date: now, heading: "Open Fabric to refresh", rows: [])
    }

    static func publish(_ value: Snapshot?, to url: URL) throws {
        if let value {
            try JSONEncoder().encode(value).write(to: url, options: .atomic)
        } else {
            do {
                try FileManager.default.removeItem(at: url)
            } catch CocoaError.fileNoSuchFile {
                // A second withdrawal already has the desired result.
            }
        }
    }

    static var file: URL? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: "group.dev.commonfabric.lab")?
            .appendingPathComponent("widget.json")
    }
}
