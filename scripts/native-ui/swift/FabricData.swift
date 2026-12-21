// Each asynchronous iterator owns one subscription to an exported value.
import SwiftUI

enum FabricError: Error {
    case unavailable, withdrawn, invalidInterface, refused
}

private final class NativeFeed: @unchecked Sendable {
    let handle: OpaquePointer

    init(_ session: FabricSession, request: Data) throws {
        guard let handle = request.withUnsafeBytes({ buffer in
            ui_request_open(session.handle, buffer.bindMemory(to: UInt8.self).baseAddress, buffer.count)
        }) else { throw FabricError.unavailable }
        self.handle = handle
    }

    deinit { ui_feed_close(handle) }

    func receive() async throws -> Data? {
        try Task.checkCancellation()
        let value: Data? = await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                DispatchQueue.global().async { [self] in
                    guard let bytes = ui_receive(handle) else {
                        continuation.resume(returning: nil)
                        return
                    }
                    defer { ui_release(bytes) }
                    continuation.resume(returning: Data(bytes: bytes, count: strlen(bytes)))
                }
            }
        } onCancel: { [self] in ui_cancel(handle) }
        try Task.checkCancellation()
        return value
    }
}

/// A value accompanied by the complete observation, including the labels of
/// the view, row existence, fields and references, and the ordered edits.
struct FabricSnapshot<Value: Sendable>: Sendable {
    let value: Value
    let position: UInt64
    let first: Bool
    let status: String
    let observation: Data
}

private struct Header: Decodable {
    let status: String
    let position: UInt64?
    let first: Bool?
}

struct FabricQuery<Value: Sendable>: Sendable {
    let session: FabricSession
    let request: Data
    let decode: @Sendable (Data) throws -> Value

    /// Reads at the pace of the consumer. Cancellation wakes a blocked reader.
    func snapshots(
        disconnected: @Sendable @escaping () async throws -> Void = { throw FabricError.unavailable }
    ) throws -> AsyncThrowingStream<FabricSnapshot<Value>, Error> {
        let feed = try NativeFeed(session, request: request)
        return AsyncThrowingStream(unfolding: {
            while let data = try await feed.receive() {
                let header = try JSONDecoder().decode(Header.self, from: data)
                if header.status == "reconnecting" {
                    try await disconnected()
                    continue
                }
                guard header.status == "current" || header.status == "stored",
                      let position = header.position, let first = header.first
                else { throw FabricError.withdrawn }
                return try FabricSnapshot(value: decode(data), position: position, first: first,
                                          status: header.status, observation: data)
            }
            return nil
        })
    }

    func changes<Edit: Decodable & Sendable>(_ type: Edit.Type) throws
        -> AsyncThrowingStream<FabricSnapshot<[Edit]>, Error> {
        try FabricQuery<[Edit]>(session: session, request: request) { data in
            try JSONDecoder().decode(EditList<Edit>.self, from: data).edits
        }.snapshots()
    }
}

private struct EditList<Edit: Decodable>: Decodable {
    let edits: [Edit]
}

extension FabricSession {
    func observe<Value: Sendable>(
        _ address: String, parameters: [String: Any] = [:], count: Int = 50,
        after: String? = nil, decode: @escaping @Sendable (Data) throws -> Value
    ) throws -> FabricQuery<Value> {
        var input: [String: Any] = ["op": "follow", "address": address, "args": parameters, "count": count]
        input["after"] = after
        return try FabricQuery(session: self, request: JSONSerialization.data(withJSONObject: input),
                               decode: decode)
    }

    /// Returns the labeled response, including a stable event ID for a call.
    func request(_ operation: String, _ address: String, arguments: [String: Any] = [:]) async throws -> Data {
        let data = try JSONSerialization.data(withJSONObject: [
            "op": operation, "address": address, "args": arguments
        ])
        let feed = try NativeFeed(self, request: data)
        guard let response = try await feed.receive() else { throw FabricError.unavailable }
        if try JSONDecoder().decode(Header.self, from: response).status == "withdrawn" {
            throw FabricError.withdrawn
        }
        return response
    }
}

/// The task is owned by the SwiftUI view. A replaced query cannot publish
/// a late value into the new view.
@MainActor final class FabricObservation<Value: Sendable>: ObservableObject {
    @Published private(set) var snapshot: FabricSnapshot<Value>?
    @Published private(set) var error: Error?
    private var generation: UInt64 = 0

    func follow(_ query: () async throws -> FabricQuery<Value>) async {
        generation &+= 1
        let id = generation
        defer {
            if id == generation && Task.isCancelled {
                snapshot = nil
                error = nil
            }
        }
        snapshot = nil
        error = nil
        do {
            let source = try await query()
            let snapshots = try source.snapshots { @MainActor [weak self] in
                guard let self, self.generation == id, !Task.isCancelled else { return }
                self.snapshot = nil
                self.error = FabricError.unavailable
            }
            for try await next in snapshots {
                guard generation == id, !Task.isCancelled else { return }
                error = nil
                snapshot = next
            }
            if !Task.isCancelled { throw FabricError.unavailable }
        } catch {
            guard generation == id, !Task.isCancelled else { return }
            snapshot = nil
            self.error = error
        }
    }
}

/// Local status only. A removed entry does not establish a server outcome.
struct QueuedCall: Decodable, Identifiable, Sendable {
    let event: String
    let address: String
    let status: String
    let dependency: String?
    var id: String { event }
    var dismissible: Bool { status != "waiting" && status != "uncertain" }
}

extension FabricSession {
    func queuedCalls() throws -> AsyncThrowingStream<[QueuedCall], Error> {
        struct Snapshot: Decodable {
            let status: String
            let calls: [QueuedCall]?
        }
        let request = try JSONSerialization.data(withJSONObject: ["op": "follow-queued"])
        let feed = try NativeFeed(self, request: request)
        return AsyncThrowingStream(unfolding: {
            guard let bytes = try await feed.receive() else { return nil }
            let snapshot = try JSONDecoder().decode(Snapshot.self, from: bytes)
            guard snapshot.status == "current", let calls = snapshot.calls
            else { throw FabricError.withdrawn }
            return calls
        })
    }

    func dismissQueued(_ item: QueuedCall) async throws {
        guard item.dismissible else { throw FabricError.refused }
        let request = try JSONSerialization.data(withJSONObject: ["op": "dismiss", "event": item.event])
        let feed = try NativeFeed(self, request: request)
        guard let bytes = try await feed.receive(),
              try JSONDecoder().decode(Header.self, from: bytes).status == "dismissed"
        else { throw FabricError.unavailable }
    }
}
