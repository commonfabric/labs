import CryptoKit
import SwiftUI
import WebKit

/// A web presentation shares the native session, with one reader per mount.
struct FabricWebView: View {
    let session: FabricSession
    let address: String

    var visible = true

    private struct Mount: Hashable {
        let session: ObjectIdentifier
        let address: String
    }

    var body: some View {
        Presentation(session: session, address: address, visible: visible)
            .id(Mount(session: ObjectIdentifier(session), address: address))
    }
}

private struct Presentation: View {
    let session: FabricSession
    let address: String
    let visible: Bool
    @StateObject private var coordinator = WebCoordinator()

    var body: some View {
        EmbeddedPage(session: session, address: address, coordinator: coordinator)
            .onAppear { coordinator.setVisible(visible) }
            .onChange(of: visible) { _, value in coordinator.setVisible(value) }
            .alert(item: $coordinator.prompt) { prompt in
                Alert(title: Text("Confirm action"), message: Text(verbatim: prompt.text),
                      primaryButton: .default(Text("Confirm")) { coordinator.decide(prompt, true) },
                      secondaryButton: .cancel { coordinator.decide(prompt, false) })
            }
    }
}

#if os(macOS)
private typealias PlatformPage = NSViewRepresentable
#else
private typealias PlatformPage = UIViewRepresentable
#endif

private struct EmbeddedPage: PlatformPage {
    let session: FabricSession
    let address: String

    let coordinator: WebCoordinator
    func makeCoordinator() -> WebCoordinator { coordinator }

#if os(macOS)
    func makeNSView(context: Context) -> WKWebView {
        context.coordinator.mount(session: session, address: address)
    }
    func updateNSView(_ view: WKWebView, context: Context) {}
    static func dismantleNSView(_ view: WKWebView, coordinator: WebCoordinator) {
        coordinator.stop()
    }
#else
    func makeUIView(context: Context) -> WKWebView {
        context.coordinator.mount(session: session, address: address)
    }
    func updateUIView(_ view: WKWebView, context: Context) {}
    static func dismantleUIView(_ view: WKWebView, coordinator: WebCoordinator) {
        coordinator.stop()
    }
#endif
}

// The blocking reader keeps this allocation alive until ui_stop wakes it.
private final class WebReader: @unchecked Sendable {
    let handle: OpaquePointer

    init?(session: FabricSession, address: String) {
        guard !address.utf8.contains(0), let handle = ui_web_open(session.handle, address) else {
            return nil
        }
        self.handle = handle
    }

    func next() -> String? {
        guard let message = ui_next(handle) else { return nil }
        defer { ui_release(message) }
        return String(validatingCString: message)
    }

    deinit { ui_surface_close(handle) }
}

@MainActor
final class WebCoordinator: NSObject, ObservableObject, WKScriptMessageHandler, WKNavigationDelegate {
    struct Prompt: Decodable, Identifiable {
        let seq: UInt64
        let id: UInt64
        let text: String
    }

    private struct Envelope: Decodable {
        let kind: String
    }

    @Published var prompt: Prompt?
    private var decision: Prompt?
    private weak var page: WKWebView?
    private var reader: WebReader?
    private var started = false
    private var visible = true
    private var initialNavigation = true

    // Verify the immutable bytes before authorizing scripts for this load.
    static func document(_ data: Data) -> String? {
        let digest = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
        guard digest == FabricRenderAsset.sha256,
              var html = String(data: data, encoding: .utf8),
              let delimiter = html.range(of: "; style-src") else { return nil }
        let nonce = Data((0..<18).map { _ in UInt8.random(in: 0...255) }).base64EncodedString()
        html.insert(contentsOf: " 'nonce-\(nonce)'", at: delimiter.lowerBound)
        return html
    }

    func mount(session: FabricSession, address: String) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.preferences.javaScriptCanOpenWindowsAutomatically = false
        started = false
        initialNavigation = true
        let view = WKWebView(frame: .zero, configuration: config)
        page = view
        guard let binary = Bundle.main.executableURL,
              let data = try? Data(contentsOf: binary.resolvingSymlinksInPath()
                .deletingLastPathComponent().appendingPathComponent("render.html")),
              let html = Self.document(data),
              let source = WebReader(session: session, address: address) else {
            stop()
            return view
        }
        reader = source
        view.navigationDelegate = self
        config.userContentController.add(self, name: "fabric")
        view.loadHTMLString(html, baseURL: nil)
        return view
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard message.frameInfo.isMainFrame, message.webView === page,
              let reader, let json = message.body as? String else { return }
        let data = Data(json.utf8)
        if decision != nil,
           let message = try? JSONDecoder().decode(Envelope.self, from: data),
           message.kind == "visibility" { dismiss() }
        let accepted = data.withUnsafeBytes { bytes in
            ui_event(reader.handle, bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count)
        }
        guard accepted else { stop(); return }
        if !started {
            started = true
            if !visible { sendVisibility() }
            receive(reader)
        }
    }

    func setVisible(_ value: Bool) {
        guard value != visible else { return }
        visible = value
        if !value { dismiss() }
        if started { sendVisibility() }
    }

    private func sendVisibility() {
        guard let reader else { return }
        page?.callAsyncJavaScript("window.fabricReceive(JSON.stringify({kind:'visibility',visible}))",
                                  arguments: ["visible": visible], in: nil, in: .page) { [weak self] result in
            if case .failure = result, self?.reader === reader { self?.stop() }
        }
    }

    private func receive(_ source: WebReader) {
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let message = source.next()
            DispatchQueue.main.async { [weak self] in
                guard let self, self.reader === source else { return }
                guard let message, let page = self.page else { self.stop(); return }
                let data = Data(message.utf8)
                guard let envelope = try? JSONDecoder().decode(Envelope.self, from: data) else {
                    self.stop()
                    return
                }
                if envelope.kind == "confirm" {
                    guard self.decision == nil,
                          let review = try? JSONDecoder().decode(Prompt.self, from: data),
                          !review.text.isEmpty else { self.stop(); return }
                    // A visibility change can overtake a queued confirmation.
                    if !self.visible {
                        guard ui_web_decide(source.handle, review.seq, review.id, false) else {
                            self.stop()
                            return
                        }
                        self.receive(source)
                        return
                    }
                    self.decision = review
                    self.prompt = review
                    self.receive(source)
                    return
                }
                if ["changes", "close", "cancelled", "reset"].contains(envelope.kind) { self.dismiss() }
                page.callAsyncJavaScript("window.fabricReceive(message)", arguments: ["message": message],
                                         in: nil, in: .page) { [weak self] result in
                    guard let self, self.reader === source else { return }
                    if case .failure = result { self.stop(); return }
                    self.receive(source)
                }
            }
        }
    }

    private func dismiss() {
        decision = nil
        if prompt != nil { prompt = nil }
    }

    func decide(_ review: Prompt, _ confirmed: Bool) {
        guard let reader, decision?.seq == review.seq, decision?.id == review.id else { return }
        dismiss()
        if !ui_web_decide(reader.handle, review.seq, review.id, confirmed) { stop() }
    }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        let url = action.request.url?.absoluteString
        guard let frame = action.targetFrame else { decisionHandler(.cancel); return }
        if !frame.isMainFrame {
            decisionHandler(url == "about:srcdoc" || url == "about:blank" ? .allow : .cancel)
        } else if initialNavigation && url == "about:blank" {
            initialNavigation = false
            decisionHandler(.allow)
        } else {
            decisionHandler(.cancel)
        }
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) { stop() }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        stop()
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!,
                 withError error: Error) {
        stop()
    }

    func stop() {
        dismiss()
        if let reader { ui_stop(reader.handle) }
        reader = nil
        guard let page else { return }
        self.page = nil
        page.configuration.userContentController.removeScriptMessageHandler(forName: "fabric")
        page.navigationDelegate = nil
        page.stopLoading()
        page.loadHTMLString("<p>Web presentation unavailable.</p>", baseURL: nil)
    }
}
