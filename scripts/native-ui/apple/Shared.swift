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

    static var file: URL? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: "group.dev.commonfabric.lab")?
            .appendingPathComponent("widget.json")
    }
}
