/** Measures both directions of a local WKWebView bridge on Apple platforms. */

import WebKit
#if os(macOS)
import AppKit
typealias Container = NSView
#else
import UIKit
typealias Container = UIView
#endif

private let header = "views,load,target_hz,bytes,origin,samples,actual_hz,peak,median_ms,p95_ms,max_ms,over_frame"

@MainActor
final class Bench: NSObject, WKScriptMessageHandlerWithReply, WKNavigationDelegate {
    private let container: Container
    private let page: String
    private let counts: [Int]
    private let samples: Int
    private var views: [WKWebView] = []
    private var loaded = 0
    private var stage = 0
    private var busy: Timer?
    private var rows = [header]
    private var suffix = ""

    init(_ container: Container, html: String, smoke: Bool) {
        self.container = container
        self.page = html
        self.counts = smoke ? [1] : [1, 4, 16]
        self.samples = smoke ? 4 : 60
        super.init()
        print(header)
        nextGroup()
    }

    private func nextGroup() {
        let count = counts[stage]
        let side = Int(Double(count).squareRoot())
        let w = container.bounds.width / CGFloat(side)
        let h = container.bounds.height / CGFloat(side)
        for i in views.count..<count {
            let config = WKWebViewConfiguration()
            config.websiteDataStore = .nonPersistent()
            if i == 0 {
                config.userContentController.addScriptMessageHandler(
                    self, contentWorld: .page, name: "bench")
            }
            let view = WKWebView(frame: .zero, configuration: config)
            views.append(view)
            container.addSubview(view)
            view.navigationDelegate = self
        }
        for (i, view) in views.enumerated() {
            view.frame = CGRect(x: CGFloat(i % side) * w, y: CGFloat(i / side) * h,
                                width: w, height: h)
            if i >= loaded { view.loadHTMLString(page, baseURL: nil) }
        }
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        loaded += 1
        guard loaded == views.count else { return }
        views[0].callAsyncJavaScript(
            "run(text => webkit.messageHandlers.bench.postMessage(text), views, samples)",
            arguments: ["views": loaded, "samples": samples], in: nil, in: .page
        ) { result in
            if case .failure(let error) = result { fatalError(error.localizedDescription) }
        }
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!,
                 withError error: Error) {
        fatalError(error.localizedDescription)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        fatalError("A benchmark web process terminated")
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!,
                 withError error: Error) {
        fatalError(error.localizedDescription)
    }

    // A quarter of each 60 Hz frame goes to synthetic application work.
    private func load(_ active: Bool) {
        busy?.invalidate()
        busy = nil
        if active {
            busy = Timer.scheduledTimer(withTimeInterval: 1.0 / 60, repeats: true) { _ in
                let until = CACurrentMediaTime() + 0.004
                while CACurrentMediaTime() < until {}
            }
        }
    }

    func userContentController(_ controller: WKUserContentController,
                               didReceive message: WKScriptMessage,
                               replyHandler: @escaping @MainActor (Any?, String?) -> Void) {
        guard let text = message.body as? String, let command = text.dropFirst(8).first,
              message.frameInfo.isMainFrame, message.webView === views[0] else {
            fatalError("Unexpected bridge message")
        }
        let id = String(text.prefix(8))
        switch command {
        case "P":
            replyHandler(text, nil)
        case "N":
            guard let n = Int(text.dropFirst(9)), (9...1048576).contains(n) else {
                fatalError("Invalid payload size")
            }
            if suffix.utf8.count != n - 9 {
                suffix = String(repeating: "A", count: n - 9)
            }
            let payload = id + "E" + suffix
            let start = CACurrentMediaTime()
            views[0].callAsyncJavaScript("return payload", arguments: ["payload": payload],
                                         in: nil, in: .page) { result in
                let elapsed = (CACurrentMediaTime() - start) * 1000
                guard case .success(let echo) = result, echo as? String == payload else {
                    fatalError("Native echo mismatch")
                }
                replyHandler(id + "\(start * 1000),\(elapsed)", nil)
            }
        case "L":
            load(text.dropFirst(9) == "busy")
            replyHandler(id, nil)
        case "R":
            let row = String(text.dropFirst(9))
            rows.append(row)
            print(row)
            fflush(stdout)
            replyHandler(id, nil)
        case "D":
            load(false)
            replyHandler(id, nil)
            stage += 1
            if stage < counts.count {
                nextGroup()
            } else {
                #if os(macOS)
                NSApp.terminate(nil)
                #else
                let path = URL.documentsDirectory.appending(path: "results.csv")
                try! (rows.joined(separator: "\n") + "\n").write(
                    to: path, atomically: true, encoding: .utf8)
                UIApplication.shared.isIdleTimerDisabled = false
                views[0].loadHTMLString("Finished. See Documents/results.csv", baseURL: nil)
                #endif
            }
        default:
            fatalError(text)
        }
    }
}

#if os(macOS)
@main
struct Mac {
    @MainActor static func main() throws {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 640, height: 384),
                              styleMask: [.titled], backing: .buffered, defer: false)
        window.title = "Fabric bridge"
        window.isReleasedWhenClosed = false
        window.orderFrontRegardless()
        let url = Bundle.main.executableURL!.deletingLastPathComponent()
            .appendingPathComponent("bench.html")
        let html = try String(contentsOf: url, encoding: .utf8)
        let bench = Bench(window.contentView!, html: html, smoke: CommandLine.arguments.contains("--smoke"))
        withExtendedLifetime((bench, window)) { app.run() }
    }
}
#else
@main
class Mobile: UIResponder, UIApplicationDelegate {
    func application(_ application: UIApplication,
                     configurationForConnecting session: UISceneSession,
                     options: UIScene.ConnectionOptions) -> UISceneConfiguration {
        let configuration = UISceneConfiguration(name: nil, sessionRole: session.role)
        configuration.delegateClass = BenchScene.self
        return configuration
    }
}

class BenchScene: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?
    private var bench: Bench?

    func scene(_ scene: UIScene, willConnectTo session: UISceneSession,
               options connectionOptions: UIScene.ConnectionOptions) {
        guard let scene = scene as? UIWindowScene else { return }
        let csv = URL.documentsDirectory.appending(path: "results.csv")
        if FileManager.default.fileExists(atPath: csv.path) {
            try! FileManager.default.removeItem(at: csv)
        }
        UIApplication.shared.isIdleTimerDisabled = true
        let window = UIWindow(windowScene: scene)
        let controller = UIViewController()
        window.rootViewController = controller
        self.window = window
        window.makeKeyAndVisible()
        let url = Bundle.main.url(forResource: "bench", withExtension: "html")!
        let html = try! String(contentsOf: url, encoding: .utf8)
        bench = Bench(controller.view, html: html, smoke: CommandLine.arguments.contains("--smoke"))
    }
}
#endif
