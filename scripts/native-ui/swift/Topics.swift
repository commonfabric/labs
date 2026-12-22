// The application binds its views to the exports of an unchanged Topics instance.
import SwiftUI

struct TopicSummary: Decodable, Identifiable, Sendable {
    let id: Int
    let address: String
    let title: String
    let replies: Int

    var replyCount: String { replies == 1 ? "1 reply" : "\(replies) replies" }

    enum CodingKeys: String, CodingKey {
        case id = "5", address = "1", title = "6", replies = "3"
    }
}

private struct Window<Row: Decodable>: Decodable {
    struct Entry: Decodable { let fields: Row }
    let rows: [Entry]
}

struct ThreadDetail: Decodable, Sendable {
    struct Article: Decodable, Sendable {
        let body: String
        let continuation: [String]
        let title: String
        enum CodingKeys: String, CodingKey {
            case body = "2", continuation = "3", title = "6"
        }
    }
    struct Reply: Decodable, Sendable {
        let author: String
        let text: String
        let continuation: [String]
        enum CodingKeys: String, CodingKey {
            case author = "0", text = "3", continuation = "1"
        }
    }
    struct Item<T: Decodable & Sendable>: Decodable, Identifiable, Sendable {
        let id: String
        let value: T
        enum CodingKeys: String, CodingKey { case id = "0", value = "1" }
    }
    let threads: [Item<Article>]
    let replies: [Item<Reply>]
    enum CodingKeys: String, CodingKey { case threads = "4", replies = "2" }
}

struct TopicsExports: Sendable {
    let session: FabricSession
    private let routes: [String: String]
    private let detailParameter: String

    init(session: FabricSession, directory: URL) throws {
        self.session = session
        routes = try JSONDecoder().decode([String: String].self,
            from: Data(contentsOf: directory.appendingPathComponent("topics-routes.json")))
        struct Catalog: Decodable {
            let parameters: [String: [String: [String]]]
        }
        let catalog = try JSONDecoder().decode(Catalog.self,
            from: Data(contentsOf: directory.appendingPathComponent("catalog.json")))
        guard let names = catalog.parameters["topics"]?["detail"],
              names.count == 1, let parameter = names.first, !parameter.isEmpty
        else { throw FabricError.invalidInterface }
        detailParameter = parameter
    }

    func address(_ export: String) throws -> String {
        guard let route = routes[export] else { throw FabricError.invalidInterface }
        return route
    }

    func activity(after: String? = nil) throws -> FabricQuery<[TopicSummary]> {
        try session.observe(address("activity"), after: after) { data in
            try JSONDecoder().decode(Window<TopicSummary>.self, from: data).rows.map(\.fields)
        }
    }

    func detail(_ number: Int, start: Int = 0) async throws -> FabricQuery<ThreadDetail> {
        // The installer records this compiled name so stored threads need no live discovery.
        let parameters = [detailParameter: ["0": number, "1": start]]
        return try session.observe(address("detail"), parameters: parameters, count: 1) { data in
            let page = try JSONDecoder().decode(Window<[String: ThreadDetail]>.self, from: data)
            guard page.rows.count == 1, let fields = page.rows.first?.fields,
                  fields.count == 1, let detail = fields.values.first else { throw FabricError.withdrawn }
            return detail
        }
    }

    struct Outcome: Decodable {
        let status: String
        let event: String?
    }

    func outcome(_ event: String) async throws -> Outcome {
        let data = try await session.request("outcome", address("comment"), arguments: ["event": event])
        return try JSONDecoder().decode(Outcome.self, from: data)
    }

    func comment(_ text: String, on topic: TopicSummary) async throws -> Outcome {
        let row: [String: Any] = ["0": "Native reader", "1": [String](), "2": false,
                                  "3": text, "4": topic.address]
        let reply = try await session.request("call", address("comment"), arguments: ["rows": [row]])
        return try JSONDecoder().decode(Outcome.self, from: reply)
    }
}

struct NativeTopics: View {
    let session: FabricSession
    let directory: URL
    @StateObject private var activity = FabricObservation<[TopicSummary]>()
    @State private var cursors: [String] = []
    private struct Page: Decodable { let hasMore: Bool; let after: String? }

    var body: some View {
        NavigationStack {
            Group {
                if let snapshot = activity.snapshot {
                    List {
                        if snapshot.status == "stored" { Text("Stored topics · read only") }
                        if !cursors.isEmpty { Button("Previous topics") { cursors.removeLast() } }
                        ForEach(snapshot.value) { item in
                            NavigationLink {
                                NativeThread(session: session, directory: directory, item: item)
                            } label: {
                                VStack(alignment: .leading, spacing: 6) {
                                    Text(item.title).font(.headline)
                                    Text(item.replyCount).font(.caption).foregroundStyle(.secondary)
                                }
                            }
                        }
                        if let page = try? JSONDecoder().decode(Page.self, from: snapshot.observation),
                           page.hasMore, let cursor = page.after {
                            Button("More topics") { cursors.append(cursor) }
                        }
                    }
                } else if activity.error != nil { Text("Topics unavailable") }
                else { ProgressView() }
            }
            .navigationTitle("Topics")
        }
        .task(id: cursors.last) {
            await activity.follow { try TopicsExports(session: session, directory: directory).activity(after: cursors.last) }
        }
    }
}

private struct NativeThread: View {
    let session: FabricSession
    let directory: URL
    let item: TopicSummary
    @StateObject private var thread = FabricObservation<ThreadDetail>()
    @State private var draft = ""
    @State private var sending = false
    @State private var start = 0
    @State private var message: String?
    @State private var pending: String?
    @State private var blocked = false

    private var article: ThreadDetail.Item<ThreadDetail.Article>? {
        guard let items = thread.snapshot?.value.threads, items.count == 1,
              items.first?.id == item.address else { return nil }
        return items.first
    }

    private func submit() {
        let text = draft
        sending = true
        Task {
            defer { sending = false }
            do {
                let topics = try TopicsExports(session: session, directory: directory)
                let result: TopicsExports.Outcome
                if let event = pending { result = try await topics.outcome(event) }
                else { result = try await topics.comment(text, on: item) }
                if result.status == "offline" {
                    message = pending == nil ? "Offline. Nothing was sent." : "Check the reply when reconnected."
                    return
                }
                let event = result.event ?? pending
                pending = nil
                switch result.status {
                case "committed":
                    draft = ""
                    message = nil
                case "withheld":
                    draft = ""
                    message = "Reply saved. Result withheld."
                case "refused": message = "Reply declined"
                case "fault": message = "Reply failed"
                case "plan-changed": message = "Topics was updated. Reply not sent."
                case "undisclosed":
                    message = "Reply outcome withheld"
                    blocked = true
                default:
                    pending = event
                    blocked = event == nil
                    message = "Reply awaiting confirmation"
                }
            } catch {
                message = "Couldn’t confirm the reply"
                blocked = pending == nil
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading) {
            if let snapshot = thread.snapshot, let article {
                List {
                    Text(article.value.body + article.value.continuation.joined())
                    if start > 0 { Button("Previous replies") { start -= 128 } }
                    ForEach(snapshot.value.replies) { reply in
                        VStack(alignment: .leading) {
                            Text(reply.value.author).font(.caption.bold())
                            Text(reply.value.text + reply.value.continuation.joined())
                        }
                    }
                    if snapshot.value.replies.count == 128 { Button("More replies") { start += 128 } }
                }
                if let message { Text(message).foregroundStyle(.secondary) }
                if snapshot.status == "current" {
                    HStack {
                        TextField("Add a reply", text: $draft).disabled(pending != nil || sending || blocked)
                        Button(pending == nil ? "Reply" : "Check status") { submit() }
                            .disabled(draft.isEmpty || sending || blocked)
                    }.padding()
                } else {
                    Text("Stored discussion · read only").padding()
                }
            } else if thread.error != nil || thread.snapshot != nil { Text("Topic unavailable") }
            else { ProgressView() }
        }
        .navigationTitle(article?.value.title ?? "Topic")
        .task(id: start) {
            await thread.follow { try await TopicsExports(session: session, directory: directory).detail(item.id, start: start) }
        }
    }
}
