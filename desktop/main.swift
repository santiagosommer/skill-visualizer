import AppKit
import WebKit

@MainActor
private final class DesktopApp: NSObject, NSApplicationDelegate, NSWindowDelegate,
    WKNavigationDelegate, WKUIDelegate {
    private enum QuitState {
        case idle, checkingDraft, stoppingServer
    }

    private let name = "Skill Visualizer"
    private var window: NSWindow!
    private var webView: WKWebView!
    private var server: Process?
    private var serverInput: FileHandle?
    private var serverOutput: DispatchIO?
    private var startupTimer: Timer?
    private var startupOutput = Data()
    private var appURL: URL?
    private var pageAvailable = false
    private var failureShown = false
    private var quitState = QuitState.idle

    func applicationDidFinishLaunching(_ notification: Notification) {
        setUpMenu()

        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.preferences.javaScriptCanOpenWindowsAutomatically = false
        webView = WKWebView(frame: .zero, configuration: configuration)
        webView.navigationDelegate = self
        webView.uiDelegate = self
        webView.underPageBackgroundColor = NSColor(srgbRed: 0.14, green: 0.15, blue: 0.16, alpha: 1)

        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1160, height: 780),
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered,
            defer: false
        )
        window.title = name
        window.contentMinSize = NSSize(width: 480, height: 360)
        window.contentView = webView
        window.delegate = self
        window.center()
        window.makeKeyAndOrderFront(nil)
        if #available(macOS 14.0, *) {
            NSApp.activate()
        } else {
            NSApp.activate(ignoringOtherApps: true)
        }

        startServer()
    }

    private func setUpMenu() {
        let mainMenu = NSMenu()
        let appMenu = NSMenu(title: name)
        appMenu.addItem(withTitle: "About \(name)", action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Hide \(name)", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        appMenu.addItem(withTitle: "Hide Others", action: #selector(NSApplication.hideOtherApplications(_:)), keyEquivalent: "h")
            .keyEquivalentModifierMask = [.command, .option]
        appMenu.addItem(withTitle: "Show All", action: #selector(NSApplication.unhideAllApplications(_:)), keyEquivalent: "")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Quit \(name)", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")

        let editMenu = NSMenu(title: "Edit")
        editMenu.addItem(withTitle: "Undo", action: NSSelectorFromString("undo:"), keyEquivalent: "z")
        editMenu.addItem(withTitle: "Redo", action: NSSelectorFromString("redo:"), keyEquivalent: "z")
            .keyEquivalentModifierMask = [.command, .shift]
        editMenu.addItem(.separator())
        editMenu.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        editMenu.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")

        let windowMenu = NSMenu(title: "Window")
        windowMenu.addItem(withTitle: "Close", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        windowMenu.addItem(withTitle: "Minimize", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        for menu in [appMenu, editMenu, windowMenu] {
            let item = NSMenuItem()
            item.submenu = menu
            mainMenu.addItem(item)
        }
        NSApp.windowsMenu = windowMenu
        NSApp.mainMenu = mainMenu
    }

    private func startServer() {
        guard let resources = Bundle.main.resourceURL else {
            showFailure("Could not start \(name)", "The app bundle is missing its resources.")
            return
        }

        let appDirectory = resources.appendingPathComponent("app", isDirectory: true)
        let script = appDirectory.appendingPathComponent("desktop/server.js")
        let node = resources.appendingPathComponent("runtime/node")
        guard FileManager.default.isExecutableFile(atPath: node.path),
              FileManager.default.isReadableFile(atPath: script.path) else {
            showFailure("Could not start \(name)", "The app bundle is missing its local server. Reinstall the app and try again.")
            return
        }

        var environment = ProcessInfo.processInfo.environment
        if environment["SKILL_VISUALIZER_DATA"] == nil,
           let directory = UserDefaults.standard.string(forKey: "DataDirectory"),
           directory.hasPrefix("/") {
            environment["SKILL_VISUALIZER_DATA"] = directory
        }

        let input = Pipe()
        let output = Pipe()
        let process = Process()
        process.executableURL = node
        process.arguments = [script.path]
        process.currentDirectoryURL = appDirectory
        process.environment = environment
        process.standardInput = input
        process.standardOutput = output
        process.terminationHandler = { [weak self] process in
            DispatchQueue.main.async { self?.serverExited(process) }
        }

        do {
            try process.run()
        } catch {
            showFailure("Could not start \(name)", error.localizedDescription)
            return
        }

        server = process
        serverInput = input.fileHandleForWriting
        let handle = output.fileHandleForReading
        let channel = DispatchIO(type: .stream, fileDescriptor: handle.fileDescriptor, queue: .main) { _ in
            try? handle.close()
        }
        channel.setLimit(lowWater: 1)
        channel.setLimit(highWater: 1024)
        serverOutput = channel
        channel.read(offset: 0, length: Int.max, queue: .main) { [weak self] done, bytes, error in
            self?.readServerOutput(bytes, ended: done || error != 0)
        }
        startupTimer = Timer.scheduledTimer(withTimeInterval: 30, repeats: false) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, self.appURL == nil else { return }
                self.showFailure("Could not start \(self.name)", "The local server did not respond within 30 seconds.")
            }
        }
    }

    private func readServerOutput(_ bytes: DispatchData?, ended: Bool) {
        guard appURL == nil, !failureShown, quitState == .idle, server != nil else { return }
        if let bytes { startupOutput.append(contentsOf: bytes) }
        if let newline = startupOutput.firstIndex(of: 0x0A) {
            let line = String(decoding: startupOutput[..<newline], as: UTF8.self)
            guard let localURL = URL(string: line), let port = localURL.port,
                  (1...65535).contains(port), line == "http://127.0.0.1:\(port)/" else {
                showFailure("Could not start \(name)", "The local server returned an invalid address.")
                return
            }
            startupTimer?.invalidate()
            startupTimer = nil
            startupOutput = Data()
            appURL = localURL
            webView.load(URLRequest(url: localURL))
        } else if startupOutput.count > 1024 {
            showFailure("Could not start \(name)", "The local server did not provide an address.")
        } else if ended {
            showFailure("Could not start \(name)", "The local server closed its startup connection.")
        }
    }

    private func closeServerInput() {
        startupTimer?.invalidate()
        startupTimer = nil
        try? serverInput?.close()
        serverInput = nil
    }

    private func serverExited(_ process: Process) {
        guard server === process else { return }
        closeServerInput()
        serverOutput?.close(flags: .stop)
        serverOutput = nil
        server = nil

        if quitState == .stoppingServer {
            NSApp.reply(toApplicationShouldTerminate: true)
        } else if quitState == .idle {
            let status = process.terminationStatus
            let reason = process.terminationReason == .exit ? "exit status \(status)" : "signal \(status)"
            showFailure("The local server stopped", "The server stopped with \(reason). Reopen \(name) to restart it.")
        }
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        NSApp.terminate(nil)
        return false
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard quitState == .idle else { return .terminateLater }
        guard window.attachedSheet == nil else { return .terminateCancel }

        if pageAvailable {
            quitState = .checkingDraft
            webView.evaluateJavaScript("window.dispatchEvent(new Event('beforeunload', { cancelable: true }))") { [weak self] result, _ in
                self?.confirmQuit(canLeave: result as? Bool)
            }
            return .terminateLater
        }

        guard server != nil else { return .terminateNow }
        quitState = .stoppingServer
        closeServerInput()
        return .terminateLater
    }

    private func confirmQuit(canLeave: Bool?) {
        if canLeave == true {
            finishQuit()
            return
        }
        guard window.attachedSheet == nil else {
            cancelQuit()
            return
        }

        let alert = NSAlert()
        alert.alertStyle = .warning
        if canLeave == false {
            alert.messageText = "You have unsaved changes."
            alert.informativeText = "Discard them and quit \(name)?"
            alert.addButton(withTitle: "Discard and Quit")
        } else {
            alert.messageText = "Could not check for unsaved changes."
            alert.informativeText = "Quitting may discard your current draft."
            alert.addButton(withTitle: "Quit")
        }
        alert.buttons[0].keyEquivalent = ""
        alert.addButton(withTitle: "Cancel").keyEquivalent = "\r"
        alert.beginSheetModal(for: window) { [weak self] response in
            if response == .alertFirstButtonReturn {
                self?.finishQuit()
            } else {
                self?.cancelQuit()
            }
        }
    }

    private func cancelQuit() {
        quitState = .idle
        NSApp.reply(toApplicationShouldTerminate: false)
    }

    private func finishQuit() {
        quitState = .stoppingServer
        if server == nil {
            NSApp.reply(toApplicationShouldTerminate: true)
        } else {
            closeServerInput()
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        closeServerInput()
    }

    private func showFailure(_ title: String, _ message: String) {
        guard !failureShown, quitState == .idle else { return }
        failureShown = true
        closeServerInput()
        let alert = NSAlert()
        alert.alertStyle = .critical
        alert.messageText = title
        alert.informativeText = message
        let quit = !pageAvailable
        alert.addButton(withTitle: quit ? "Quit" : "OK")
        alert.beginSheetModal(for: window) { _ in
            if quit { NSApp.terminate(nil) }
        }
    }

    private func isAppPage(_ url: URL?) -> Bool {
        guard let appURL, let url,
              var components = URLComponents(url: url, resolvingAgainstBaseURL: false) else { return false }
        components.fragment = nil
        return components.url == appURL
    }

    private func externalLink(_ action: WKNavigationAction) -> URL? {
        guard action.navigationType == .linkActivated,
              action.sourceFrame.isMainFrame, isAppPage(action.sourceFrame.request.url),
              let url = action.request.url, !isAppPage(url),
              let scheme = url.scheme?.lowercased(), ["http", "https"].contains(scheme),
              url.host?.isEmpty == false else { return nil }
        return url
    }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping @MainActor @Sendable (WKNavigationActionPolicy) -> Void) {
        if action.targetFrame == nil {
            decisionHandler(externalLink(action) == nil ? .cancel : .allow)
        } else if action.targetFrame?.isMainFrame == true, isAppPage(action.request.url) {
            decisionHandler(.allow)
        } else {
            decisionHandler(.cancel)
            if let url = externalLink(action), action.targetFrame?.isMainFrame == true {
                NSWorkspace.shared.open(url)
            }
        }
    }

    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                 for action: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        if let url = externalLink(action) { NSWorkspace.shared.open(url) }
        return nil
    }

    func webView(_ webView: WKWebView, decidePolicyFor navigation: WKNavigationResponse,
                 decisionHandler: @escaping @MainActor @Sendable (WKNavigationResponsePolicy) -> Void) {
        guard navigation.isForMainFrame, isAppPage(navigation.response.url),
              let response = navigation.response as? HTTPURLResponse,
              response.statusCode == 200, response.mimeType == "text/html" else {
            decisionHandler(.cancel)
            if navigation.isForMainFrame {
                showFailure("Could not open \(name)", "The local server did not return the app page.")
            }
            return
        }
        decisionHandler(.allow)
    }

    func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
        pageAvailable = true
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        navigationFailed(error)
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        navigationFailed(error)
    }

    private func navigationFailed(_ error: Error) {
        let failure = error as NSError
        guard failure.domain != NSURLErrorDomain || failure.code != NSURLErrorCancelled else { return }
        showFailure("Could not open \(name)", error.localizedDescription)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        pageAvailable = false
        showFailure("The app page stopped", "Reopen \(name) to restart it.")
    }

    func webView(_ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String,
                 initiatedByFrame frame: WKFrameInfo,
                 completionHandler: @escaping @MainActor @Sendable () -> Void) {
        guard frame.isMainFrame, isAppPage(frame.request.url) else {
            completionHandler()
            return
        }
        let alert = NSAlert()
        alert.messageText = message
        alert.addButton(withTitle: "OK")
        alert.beginSheetModal(for: window) { _ in completionHandler() }
    }

    func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String,
                 initiatedByFrame frame: WKFrameInfo,
                 completionHandler: @escaping @MainActor @Sendable (Bool) -> Void) {
        guard frame.isMainFrame, isAppPage(frame.request.url) else {
            completionHandler(false)
            return
        }
        let alert = NSAlert()
        alert.messageText = message
        alert.addButton(withTitle: "Continue").keyEquivalent = ""
        alert.addButton(withTitle: "Cancel").keyEquivalent = "\r"
        alert.beginSheetModal(for: window) { response in completionHandler(response == .alertFirstButtonReturn) }
    }
}

MainActor.assumeIsolated {
    let application = NSApplication.shared
    let delegate = DesktopApp()
    application.delegate = delegate
    application.setActivationPolicy(.regular)
    withExtendedLifetime(delegate) { application.run() }
}
