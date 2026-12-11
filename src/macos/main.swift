import AppKit
import WebKit

@MainActor
final class DesktopApp: NSObject, NSApplicationDelegate, WKNavigationDelegate,
  WKScriptMessageHandler
{
  private static let draftNames = ["query.sql", "find.mongo.json", "query.redis.txt"]
  private static let maximumDraftBytes = 64 * 1024

  private let launchedAt = ProcessInfo.processInfo.systemUptime
  private var window: NSWindow?
  private var webView: WKWebView?
  private var entry: URL?
  private var saving = false

  func applicationDidFinishLaunching(_ notification: Notification) {
    installMenus()
    guard let resources = Bundle.main.resourceURL else {
      showLaunchError()
      return
    }
    let workbench = resources.appendingPathComponent("Workbench", isDirectory: true)
    let entry = workbench.appendingPathComponent("index.html")
    guard FileManager.default.isReadableFile(atPath: entry.path) else {
      showLaunchError()
      return
    }
    self.entry = entry

    let configuration = WKWebViewConfiguration()
    configuration.websiteDataStore = .nonPersistent()
    configuration.userContentController.add(self, name: "saveDraft")
    configuration.userContentController.add(self, name: "uiAppearance")

    let frame = NSRect(x: 0, y: 0, width: 1120, height: 740)
    let view = WKWebView(frame: frame, configuration: configuration)
    view.navigationDelegate = self
    view.allowsBackForwardNavigationGestures = false
    view.allowsLinkPreview = false

    let window = NSWindow(
      contentRect: frame,
      styleMask: [.titled, .closable, .miniaturizable, .resizable],
      backing: .buffered,
      defer: false
    )
    window.title =
      Bundle.main.object(forInfoDictionaryKey: "CFBundleName") as? String ?? "DataStudio"
    window.contentMinSize = NSSize(width: 600, height: 460)
    window.appearance = NSAppearance(named: .darkAqua)
    window.contentView = view
    window.center()
    self.window = window
    webView = view
    view.loadFileURL(entry, allowingReadAccessTo: entry)
    window.makeKeyAndOrderFront(nil)
    NSApplication.shared.activate()
  }

  func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
    true
  }

  func applicationWillTerminate(_ notification: Notification) {
    webView?.configuration.userContentController.removeScriptMessageHandler(forName: "saveDraft")
    webView?.configuration.userContentController.removeScriptMessageHandler(forName: "uiAppearance")
  }

  func webView(
    _ webView: WKWebView,
    decidePolicyFor navigationAction: WKNavigationAction
  ) async -> WKNavigationActionPolicy {
    let allowed =
      navigationAction.targetFrame?.isMainFrame == true
      && isWorkbenchEntry(navigationAction.request.url)
    return allowed ? .allow : .cancel
  }

  func webView(
    _ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!,
    withError error: Error
  ) {
    // A navigation cancelled by the local-only policy is an expected outcome.
    let webError = error as NSError
    guard webError.domain != NSURLErrorDomain || webError.code != NSURLErrorCancelled else {
      return
    }
    showLaunchError()
  }

  func webView(
    _ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error
  ) {
    showLaunchError()
  }

  func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
    let alert = NSAlert()
    alert.messageText = "The workbench stopped"
    alert.informativeText = "Reopen DataStudio to start a new demo workspace."
    if let window { alert.beginSheetModal(for: window) }
  }

  func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
    #if UI_DIAGNOSTICS
      guard let source = Bundle.main.url(forResource: "DiagnosticChecks", withExtension: "js")
      else {
        showLaunchError()
        return
      }
      runDiagnostics(webView, source: source)
    #endif
  }

  func userContentController(
    _ userContentController: WKUserContentController, didReceive message: WKScriptMessage
  ) {
    guard message.frameInfo.isMainFrame, isWorkbenchEntry(message.frameInfo.request.url) else {
      return
    }
    if message.name == "uiAppearance" {
      switch message.body as? String {
      case "dark": window?.appearance = NSAppearance(named: .darkAqua)
      case "light": window?.appearance = NSAppearance(named: .aqua)
      case "system": window?.appearance = nil
      default: break
      }
      return
    }

    guard
      message.name == "saveDraft", !saving,
      let body = message.body as? [String: String],
      let name = body["name"], Self.draftNames.contains(name),
      let text = body["text"], text.utf8.count <= Self.maximumDraftBytes,
      let window
    else { return }

    let panel = NSSavePanel()
    panel.title = "Save query draft"
    panel.nameFieldStringValue = name
    panel.canCreateDirectories = true
    saving = true
    panel.beginSheetModal(for: window) { [weak self] result in
      guard let self else { return }
      self.saving = false
      guard result == .OK, let destination = panel.url else { return }
      let data = Data(text.utf8)
      Task.detached {
        do {
          try data.write(to: destination, options: .atomic)
        } catch {
          await self.showDraftSaveError()
        }
      }
    }
  }

  private func isWorkbenchEntry(_ url: URL?) -> Bool {
    guard let url, url.isFileURL, url.host == nil || url.host == "" || url.host == "localhost",
      let entry
    else { return false }
    return url.standardizedFileURL.path == entry.standardizedFileURL.path
  }

  private func showDraftSaveError() {
    guard let window else { return }
    let alert = NSAlert()
    alert.messageText = "The query draft could not be saved"
    alert.informativeText = "Choose a writable location and try again."
    alert.beginSheetModal(for: window)
  }

  private func showLaunchError() {
    #if UI_DIAGNOSTICS
      if ProcessInfo.processInfo.environment["DATASTUDIO_UI_CHECK_CLI"] == "1" {
        showDiagnostics(["ok": false, "error": "DataStudio could not load the bundled workbench."])
        return
      }
    #endif
    let alert = NSAlert()
    alert.messageText = "DataStudio could not load the workbench"
    alert.informativeText = "Build DataStudio again to restore its bundled workbench files."
    alert.runModal()
    NSApplication.shared.terminate(nil)
  }

  private func installMenus() {
    let menu = NSMenu()
    let app = NSMenu(title: "DataStudio")
    let edit = NSMenu(title: "Edit")
    let appItem = NSMenuItem()
    let editItem = NSMenuItem()
    appItem.submenu = app
    editItem.submenu = edit
    menu.addItem(appItem)
    menu.addItem(editItem)

    app.addItem(
      withTitle: "About DataStudio",
      action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
    app.addItem(.separator())
    app.addItem(
      withTitle: "Hide DataStudio", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
    app.addItem(
      withTitle: "Quit DataStudio", action: #selector(NSApplication.terminate(_:)),
      keyEquivalent: "q")

    edit.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
    let redo = edit.addItem(withTitle: "Redo", action: Selector(("redo:")), keyEquivalent: "z")
    redo.keyEquivalentModifierMask = [.command, .shift]
    edit.addItem(.separator())
    edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
    edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
    edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
    edit.addItem(
      withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
    NSApplication.shared.mainMenu = menu
  }

  #if UI_DIAGNOSTICS
    private func runDiagnostics(_ webView: WKWebView, source: URL) {
      let loadMilliseconds = (ProcessInfo.processInfo.systemUptime - launchedAt) * 1_000
      do {
        let script = try String(contentsOf: source, encoding: .utf8)
        webView.callAsyncJavaScript(
          script + "\nreturn await runDesktopChecks();",
          arguments: [:], in: nil, in: .page
        ) { [self] result in
          switch result {
          case .success(let value):
            var report = value as? [String: Any] ?? ["ok": false, "error": "Missing test results"]
            report["loadMilliseconds"] = loadMilliseconds.rounded()
            showDiagnostics(report)
          case .failure(let error):
            showDiagnostics(["ok": false, "error": error.localizedDescription])
          }
        }
      } catch {
        showDiagnostics(["ok": false, "error": "Could not load the desktop check script."])
      }
    }

    private func showDiagnostics(_ report: [String: Any]) {
      let passed = report["ok"] as? Bool == true
      if ProcessInfo.processInfo.environment["DATASTUDIO_UI_CHECK_CLI"] == "1" {
        if let data = try? JSONSerialization.data(withJSONObject: report, options: [.sortedKeys]),
          let json = String(data: data, encoding: .utf8)
        {
          print(json)
        }
        exit(passed ? 0 : 1)
      }

      let checks = report["checks"] as? [String] ?? []
      let performance = report["performance"] as? [String: NSNumber] ?? [:]
      let timings = [
        "Workbench load: \(report["loadMilliseconds"] ?? "—") ms",
        "Connection dialog: \(performance["dialogMilliseconds"]?.stringValue ?? "—") ms",
        "Grid creation: \(performance["queryGridMilliseconds"]?.stringValue ?? "—") ms",
        "Scroll frame p95: \(performance["scrollP95Milliseconds"]?.stringValue ?? "—") ms",
        "Fixture rows: \(performance["totalRows"]?.stringValue ?? "—")",
        "Peak rendered rows: \(performance["maxRenderedRows"]?.stringValue ?? "—")",
      ]
      let alert = NSAlert()
      alert.messageText = passed ? "\(checks.count) desktop checks passed" : "Desktop check failed"
      alert.informativeText =
        passed
        ? timings.joined(separator: "\n")
        : "\(report["error"] ?? "Unknown error")\nCompleted checks: \(checks.count)"
      if let window { alert.beginSheetModal(for: window) }
    }
  #endif
}

let application = NSApplication.shared
let delegate = DesktopApp()
application.setActivationPolicy(.regular)
application.delegate = delegate
application.run()
