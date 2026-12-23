// A test transport stands in for the Rust ABI. The coordinator and WebKit
// process are the same ones used by the macOS application.
import AppKit
import Combine
import WebKit

final class FabricSession {
    let handle = OpaquePointer(bitPattern: 1)!
}

private let condition = NSCondition()
private var responses: [String] = []
private var stopped = false

func ui_web_open(_ session: OpaquePointer, _ address: String) -> OpaquePointer? { session }

func ui_next(_ host: OpaquePointer) -> UnsafeMutablePointer<CChar>? {
    condition.lock()
    defer { condition.unlock() }
    while responses.isEmpty && !stopped { condition.wait() }
    return stopped ? nil : strdup(responses.removeFirst())
}

func ui_release(_ frame: UnsafeMutablePointer<CChar>) { free(frame) }

func ui_stop(_ host: OpaquePointer) {
    condition.lock()
    stopped = true
    condition.signal()
    condition.unlock()
}

func ui_surface_close(_ host: OpaquePointer) {
    DispatchQueue.main.async {
        precondition(stopped && Check.passed)
        print("Passed WKWebView mount, delivery and teardown")
        exit(0)
    }
}

@MainActor
func ui_web_decide(_ host: OpaquePointer, _ seq: UInt64, _ id: UInt64, _ confirmed: Bool) -> Bool {
    precondition(seq == 1 && !confirmed)
    if id == 1 {
        precondition(Check.coordinator.prompt == nil)
        Check.resuming = true
        Check.coordinator.setVisible(true)
    } else {
        precondition(id == 2)
        Check.finish()
    }
    return true
}

@MainActor
func ui_event(_ host: OpaquePointer, _ bytes: UnsafePointer<UInt8>?, _ length: Int) -> Bool {
    let data = Data(bytes: bytes!, count: length)
    let event = try! JSONSerialization.jsonObject(with: data) as! [String: Any]
    switch event["kind"] as? String {
    case "ready":
        Check.reply(["kind": "configure", "features": ["review"]])
        let body = try! String(contentsOfFile: CommandLine.arguments[1], encoding: .utf8)
        Check.reply(["kind": "changes", "seq": 1, "data": body.trimmingCharacters(in: .whitespacesAndNewlines)])
    case "visibility":
        if Check.pausing && event["visible"] as? Bool == false {
            Check.pausing = false
            Check.resuming = true
            Check.coordinator.setVisible(true)
        } else if Check.resuming && event["visible"] as? Bool == true {
            Check.resuming = false
            Check.view.evaluateJavaScript("document.querySelector('cf-button').click()")
        }
    case "applied":
        precondition(event["seq"] as? Int == 1)
        Check.view.evaluateJavaScript("document.querySelector('main').textContent") { text, _ in
            if Check.board {
                precondition(text as? String == "Close")
                Check.finish()
            } else {
                precondition(text as? String == "Choose")
                Check.pausing = true
                Check.coordinator.setVisible(false)
            }
        }
    case "review":
        let id = event["id"] as! Int
        if id == 1 { Check.coordinator.setVisible(false) }
        Check.reply(["kind": "confirm", "id": id, "seq": 1, "text": "Native terms"])
    default: fatalError("Unexpected page message")
    }
    return true
}

@main @MainActor
struct Check {
    static let board = CommandLine.arguments.contains("--board")
    static let coordinator = WebCoordinator()
    static var view: WKWebView!
    static var passed = false
    static var pausing = false
    static var resuming = false

    static func reply(_ value: [String: Any]) {
        let data = try! JSONSerialization.data(withJSONObject: value)
        condition.lock()
        responses.append(String(decoding: data, as: UTF8.self))
        condition.signal()
        condition.unlock()
    }

    static func finish() {
        passed = true
        coordinator.stop()
    }

    static func main() throws {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 220),
                              styleMask: [.titled], backing: .buffered, defer: false)
        let asset = Bundle.main.executableURL!.deletingLastPathComponent().appendingPathComponent("render.html")
        let html = try Data(contentsOf: asset)
        precondition(WebCoordinator.document(html + Data([32])) == nil)
        precondition(WebCoordinator.document(html) != WebCoordinator.document(html))
        view = coordinator.mount(session: FabricSession(), address: "fixture")
        window.contentView = view
        window.orderFrontRegardless()
        let observer = coordinator.$prompt.compactMap { $0 }.sink { prompt in
            DispatchQueue.main.async {
                precondition(prompt.id == 2 && prompt.text == "Native terms")
                coordinator.decide(prompt, false)
            }
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 20) {
            FileHandle.standardError.write(Data("WKWebView timed out\n".utf8))
            exit(1)
        }
        withExtendedLifetime((window, observer)) { app.run() }
    }
}
