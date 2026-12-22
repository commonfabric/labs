import CryptoKit
import Security
import SwiftUI

// A random installation identifier scopes the demo's Keychain entry. Rust
// separately scopes the replica by the authenticated reader and deployment.
private struct ReplicaKey {
    let preference: String

    init(_ directory: URL) throws {
        struct Settings: Decodable {
            let CF_DEPLOYMENT: String
            let CF_KEY_FILE: String
        }
        let settings = try JSONDecoder().decode(Settings.self,
            from: Data(contentsOf: directory.appendingPathComponent("session.json")))
#if os(macOS)
        let installation = directory.resolvingSymlinksInPath().standardizedFileURL.path
#else
        let installation = Bundle.main.bundleIdentifier ?? "dev.commonfabric.lab"
#endif
        let scope = try JSONEncoder().encode([installation, settings.CF_DEPLOYMENT, settings.CF_KEY_FILE])
        preference = "dev.commonfabric.lab.replica." + Data(SHA256.hash(data: scope)).base64EncodedString()
    }

    var enabled: Bool { UserDefaults.standard.string(forKey: preference) != nil }

    private func item(_ account: UUID) -> [String: Any] {
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "dev.commonfabric.lab.replica",
            kSecAttrAccount as String: account.uuidString,
            kSecAttrSynchronizable as String: false,
        ]
#if os(macOS)
        query[kSecUseDataProtectionKeychain as String] = true
#endif
        return query
    }

    func open(_ path: String) throws -> FabricSession {
        try withKey { try FabricSession(path, replica: $0) }
    }

    private func withKey<T>(_ work: (Data) throws -> T) throws -> T {
        let defaults = UserDefaults.standard
        var created: UUID?
        var bytes: Data
        if let saved = defaults.string(forKey: preference) {
            guard let account = UUID(uuidString: saved) else { throw FabricError.invalidInterface }
            var query = item(account)
            query[kSecReturnData as String] = true
            var result: CFTypeRef?
            let status = SecItemCopyMatching(query as CFDictionary, &result)
            if status == errSecItemNotFound {
                // Without its key we cannot authenticate or erase this reader's
                // ciphertext. Never replace the missing key under the same ID.
                defaults.removeObject(forKey: preference)
                NSLog("Replica key unavailable. Local storage disabled.")
            }
            guard status == errSecSuccess,
                  let secret = result as? Data, secret.count == 32 else { throw FabricError.unavailable }
            bytes = secret
        } else {
            let account = UUID()
            bytes = SymmetricKey(size: .bits256).withUnsafeBytes { Data($0) }
            var query = item(account)
            query[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
            query[kSecValueData as String] = bytes
            guard SecItemAdd(query as CFDictionary, nil) == errSecSuccess else { throw FabricError.unavailable }
            // A relaunch during first open must find the same encryption key.
            defaults.set(account.uuidString, forKey: preference)
            created = account
        }
        defer { bytes.resetBytes(in: bytes.indices) }
        do {
            return try work(bytes)
        } catch {
            // A new key cannot open a copy whose original key was lost.
            // Leave storage disabled and the live reader available.
            if let created {
                defaults.removeObject(forKey: preference)
                let status = SecItemDelete(item(created) as CFDictionary)
                if status != errSecSuccess && status != errSecItemNotFound {
                    NSLog("Couldn’t remove an unused replica key.")
                }
            }
            throw error
        }
    }

    func forget(_ session: FabricSession?, at path: String) throws {
        guard let saved = UserDefaults.standard.string(forKey: preference),
              let account = UUID(uuidString: saved) else { throw FabricError.unavailable }
        if let session {
            guard ui_session_forget_replica(session.handle) else { throw FabricError.unavailable }
        } else {
            let removed = try withKey { key in
                key.withUnsafeBytes { bytes in
                    ui_erase_local(path, bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count)
                }
            }
            guard removed else { throw FabricError.unavailable }
        }
        let result = SecItemDelete(item(account) as CFDictionary)
        guard result == errSecSuccess || result == errSecItemNotFound else { throw FabricError.unavailable }
        UserDefaults.standard.removeObject(forKey: preference)
    }
}

@MainActor final class AppReader: ObservableObject {
    let directory: URL
    @Published private(set) var session: FabricSession?
    @Published private(set) var enabled = false
    @Published private(set) var message: String?
    @Published private(set) var signedOut = false
    @Published private(set) var closing = false
    private var key: ReplicaKey?

    private let withdraw: () throws -> Void

    init(_ directory: URL, withdraw: @escaping () throws -> Void = {}) {
        self.directory = directory
        self.withdraw = withdraw
    }

    func activate(offline: Bool = false) {
        guard !closing else { return }
        key = nil
        do {
            let key = try ReplicaKey(directory)
            self.key = key
            let local = offline || key.enabled
            let next = try local ? key.open(directory.path) : FabricSession(directory.path)
            enabled = local
            session = next
            message = nil
        } catch {
            suspend()
            enabled = key?.enabled == true
            if !enabled { session = try? FabricSession(directory.path) }
            message = session == nil ? "Reader unavailable. Check the demo and local storage." :
                "Local storage unavailable. Using a live session."
        }
    }

    func suspend() { session = nil }

    func signOut() {
        closing = true
        let problem = sessionCleanup(withdraw: withdraw) {
            if let key, key.enabled {
                try key.forget(enabled ? session : nil, at: directory.path)
            }
        }
        suspend()
        enabled = key?.enabled == true
        signedOut = problem == nil
        message = problem
    }
}

struct StorageMenu: View {
    @ObservedObject var reader: AppReader
    @State private var showingCalls = false

    var body: some View {
        Menu {
            if reader.closing {
                Button("Retry closing the session", role: .destructive) { reader.signOut() }
            } else {
                if reader.message != nil {
                    Button("Retry") { reader.activate() }
                }
                if reader.enabled, reader.session != nil {
                    Button("Offline requests") { showingCalls = true }
                } else if !reader.enabled {
                    Button("Keep a local copy") { reader.activate(offline: true) }
                }
                Button("Close session and forget local copy", role: .destructive) { reader.signOut() }
            }
        } label: {
            Label(reader.enabled ? "Local copy enabled" : "Reader options",
                  systemImage: reader.enabled ? "internaldrive.fill" : "ellipsis.circle")
        }
        .disabled(reader.signedOut)
        .sheet(isPresented: $showingCalls) {
            if let session = reader.session, reader.enabled {
                OfflineRequests(session: session, directory: reader.directory)
                    .id(ObjectIdentifier(session))
            } else {
                Text("Session closed").padding().onAppear { showingCalls = false }
            }
        }
    }
}

struct ReadingRoute: Decodable {
    let readingAdd: String

    static func load(_ directory: URL) throws -> String {
        let file = directory.appendingPathComponent("catalog.json")
        return try JSONDecoder().decode(Self.self, from: Data(contentsOf: file)).readingAdd
    }
}

private struct OfflineRequests: View {
    let session: FabricSession
    let directory: URL
    @Environment(\.dismiss) private var close
    @State private var loading = true
    @State private var calls: [QueuedCall]?
    @State private var title = ""
    @State private var message = ""
    @State private var operation: Task<Void, Never>?

    private func perform(_ action: @escaping @MainActor () async throws -> String) {
        guard operation == nil else { return }
        message = "Working…"
        operation = Task {
            defer { operation = nil }
            do {
                let result = try await action()
                if !Task.isCancelled { message = result }
            } catch {
                if !Task.isCancelled { message = "Request unavailable. Check the list before retrying." }
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading) {
            HStack {
                Text("Offline requests").font(.title2.bold())
                Spacer()
                Button("Done") { close() }
            }.padding()
            List {
                Section("Reading list") {
                    Text("Prepare while connected. Queued titles send automatically when online.")
                    Button("Prepare offline additions") {
                        perform {
                            let result = try await session.request("prepare", ReadingRoute.load(directory))
                            guard try JSONDecoder().decode(Status.self, from: result).status == "prepared"
                            else { return "Connect to prepare offline additions." }
                            return "Ready for offline additions."
                        }
                    }
                    TextField("Book title", text: $title)
                    Button("Queue title") {
                        let text = title
                        perform {
                            let result = try await session.request("queue", ReadingRoute.load(directory),
                                                                   arguments: ["title": text])
                            guard try JSONDecoder().decode(Status.self, from: result).status == "waiting"
                            else { return "Could not queue title. Check storage and prepare again." }
                            try Task.checkCancellation()
                            title = ""
                            return "Title queued."
                        }
                    }.disabled(title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    if !message.isEmpty { Text(message).font(.callout) }
                }.disabled(operation != nil || calls == nil)
                Section("Pending and unsuccessful") {
                    if let calls {
                        if calls.isEmpty { Text("No outstanding requests") }
                        ForEach(calls) { item in
                            VStack(alignment: .leading, spacing: 6) {
                                Text("\(item.address.split(separator: "/").last ?? "Request") · \(item.event.prefix(8))")
                                    .font(.headline)
                                Text(item.status == "possibly-lost"
                                    ? "Some queued requests may have been lost."
                                    : item.status.replacingOccurrences(of: "-", with: " ").capitalized)
                                if let parent = item.dependency { Text("Depends on \(parent.prefix(8))") }
                                if item.dismissible {
                                    Button("Dismiss") {
                                        perform { try await session.dismissQueued(item); return "Request dismissed." }
                                    }.disabled(operation != nil)
                                }
                            }
                        }
                    } else if loading {
                        ProgressView("Loading offline requests…")
                    } else { Text("Offline requests unavailable") }
                }
            }
        }
        #if os(macOS)
        .frame(minWidth: 420, minHeight: 440)
        #endif
        .task {
            loading = true
            defer {
                loading = false
                operation?.cancel()
                title = ""
                message = ""
                calls = nil
            }
            do {
                for try await items in try session.queuedCalls() {
                    guard !Task.isCancelled else { return }
                    loading = false
                    calls = items
                }
            } catch {
                // Withdrawal clears the draft along with the previous reader's list.
            }
        }
        .onDisappear { operation?.cancel() }
    }

    private struct Status: Decodable { let status: String }
}
