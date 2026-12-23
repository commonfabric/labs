// Withdrawal and erasure are independent. Attempt both before reporting
// what the person needs to retry.
func sessionCleanup(withdraw: () throws -> Void, erase: () throws -> Void) -> String? {
    var failures: [String] = []
    do { try withdraw() } catch { failures.append("widget snapshot") }
    do { try erase() } catch { failures.append("local copy") }
    guard !failures.isEmpty else { return nil }
    return "Couldn’t remove the " + failures.joined(separator: " and ") + ". Retry closing the session."
}
