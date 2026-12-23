import Foundation

@main struct SnapshotTest {
    static func main() throws {
        enum Failure: Error { case remove }
        for widget in [false, true] {
            for replica in [false, true] {
                var attempted = 0
                let message = sessionCleanup(withdraw: {
                    attempted += 1
                    if widget { throw Failure.remove }
                }, erase: {
                    attempted += 1
                    if replica { throw Failure.remove }
                })
                precondition(attempted == 2)
                precondition((message == nil) == (!widget && !replica))
                precondition((message?.contains("widget snapshot") == true) == widget)
                precondition((message?.contains("local copy") == true) == replica)
            }
        }

        let date = Date(timeIntervalSince1970: 8_000_000)
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: directory) }
        let file = directory.appendingPathComponent("widget.json")
        func read(_ seconds: TimeInterval = 0) -> Snapshot {
            Snapshot.current(from: file, at: date.addingTimeInterval(seconds))
        }

        precondition(read().rows.isEmpty)
        for id in [1, 2] {
            let row = Snapshot.Row(id: id, title: "Public", detail: "Discussion")
            try Snapshot.publish(Snapshot(date: date, heading: "Recent", rows: [row]), to: file)
            let saved = read()
            precondition(saved.date == date && saved.heading == "Recent")
            precondition(saved.rows.count == 1 && saved.rows.first?.id == id)
            precondition(read(3599).rows.count == 1)
            precondition(read(3600).rows.isEmpty)
            precondition(read(-1).rows.isEmpty)
        }
        try Snapshot.publish(nil, to: file)
        precondition(!FileManager.default.fileExists(atPath: file.path))
        precondition(read().rows.isEmpty)
        try Snapshot.publish(nil, to: file)
        try Data("truncated".utf8).write(to: file)
        precondition(read().rows.isEmpty)
    }
}
