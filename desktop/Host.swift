import AppKit
import CryptoKit
import UniformTypeIdentifiers
import WebKit

// The development bundle loads only its own resources. Standalone smoke hosts
// use the checkout so they can substitute disposable test assets.
let bundled = Bundle.main.bundleURL.pathExtension == "app"
let assetRoot =
  bundled
  ? Bundle.main.bundleURL.appendingPathComponent("Contents/Resources")
  : URL(fileURLWithPath: FileManager.default.currentDirectoryPath, isDirectory: true)

func asset(_ path: String) -> URL { assetRoot.appendingPathComponent(path) }

// Only repository assets enter the document. No file URL access or web server.
func document() throws -> String {
  func read(_ path: String) throws -> String {
    try String(contentsOf: asset(path), encoding: .utf8)
  }
  var icons = [String: String]()
  var covers = [String: String]()
  for name in [
    "arrow", "check", "chevron", "drive", "layers", "moon", "more", "plus", "search", "sun",
    "warning",
  ] {
    icons[name] = try read("docs/ui/icons/\(name).svg")
  }
  for name in ["cedar", "dune", "luna", "estuary"] {
    if let bytes = try? Data(contentsOf: asset("docs/ui/covers/\(name).png")) {
      covers[name] = "data:image/png;base64," + bytes.base64EncodedString()
    }
  }
  let assets = try JSONSerialization.data(
    withJSONObject: ["icons": icons, "covers": covers], options: .withoutEscapingSlashes)
  let nonce = UUID().uuidString
  return """
    <!doctype html><html lang="en"><meta charset="utf-8">
    <meta name="viewport" content="width=device-width,initial-scale=1">
    <meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src blob:; style-src 'unsafe-inline'; script-src 'nonce-\(nonce)'; base-uri 'none'; form-action 'none'">
    <style>\(try read("desktop/gallery.css"))</style><body>
    <script nonce="\(nonce)" type="module">
    const assets=\(String(decoding:assets,as:UTF8.self))
    const tokens=\(try read("docs/ui/tokens.json"))
    const words=\(try read("locales/en/gallery.json"))
    \(try read("desktop/library.mjs"))
    \(try read("desktop/artwork.mjs"))
    \(try read("desktop/organize.mjs"))
    \(try read("desktop/sources.mjs"))
    \(try read("desktop/packs.mjs"))
    \(try read("desktop/compare.mjs"))
    \(try read("desktop/readiness.mjs"))
    \(try read("desktop/run-check.mjs"))
    \(try read("desktop/provider-check.mjs"))
    \(try read("desktop/ollama-chat.mjs"))
    \(try read("desktop/manage.mjs"))
    \(try read("desktop/tails.mjs"))
    \(try read("desktop/recovery.mjs"))
    \(try read("desktop/emergency.mjs"))
    \(try read("desktop/kits.mjs"))
    \(try read("desktop/runtimes.mjs"))
    \(try read("desktop/install.mjs"))
    \(try read("desktop/engine-repair.mjs"))
    \(try read("desktop/engine-remove.mjs"))
    \(try read("desktop/engine-cache.mjs"))
    \(try read("desktop/history.mjs"))
    \(try read("desktop/undo.mjs"))
    \(try read("desktop/preferences.mjs"))
    \(try read("desktop/jobs.mjs"))
    \(try read("desktop/gallery.mjs"))
    </script></body></html>
    """
}

final class GalleryView: WKWebView {
  override func performKeyEquivalent(with event: NSEvent) -> Bool {
    if event.modifierFlags.intersection(.deviceIndependentFlagsMask) == .command {
      switch event.charactersIgnoringModifiers {
      case "a": selectAll(nil)
      case "c": NSApp.sendAction(#selector(NSText.copy(_:)), to: nil, from: self)
      case "v": NSApp.sendAction(#selector(NSText.paste(_:)), to: nil, from: self)
      case "x": NSApp.sendAction(#selector(NSText.cut(_:)), to: nil, from: self)
      case "w": window?.performClose(nil)
      case "q": NSApp.terminate(nil)
      case "=", "+": pageZoom = min(2, pageZoom + 0.25)
      case "-": pageZoom = max(0.75, pageZoom - 0.25)
      case "0": pageZoom = 1
      default: return super.performKeyEquivalent(with: event)
      }
      return true
    }
    return super.performKeyEquivalent(with: event)
  }
}

// Keep detached recovery selections separate from the ordinary folder picker.
// Only the native host supplies paths to the worker.
private struct EmergencySelection {
  var evidence: String?
  var model: String?
  var folder: String?
  var donors: [String] = []

  mutating func choose(_ role: String, using pick: () -> String?) -> String? {
    guard ["evidence", "model", "donor", "folder"].contains(role),
      role != "donor" || donors.count < 32
    else { return nil }
    guard let path = pick() else { return "" }
    guard path.hasPrefix("/"), !path.contains("\0") else { return nil }
    switch role {
    case "evidence": self = EmergencySelection(evidence: path)
    case "model": model = path
    case "donor": donors.append(path)
    case "folder": folder = path
    default: return nil
    }
    return path
  }

  mutating func remove(_ raw: String) -> Bool {
    guard let index = Int(raw), String(index) == raw, donors.indices.contains(index) else {
      return false
    }
    donors.remove(at: index)
    return true
  }

  func prepare(_ op: String, expected: String) -> [String: String]? {
    guard let model, let evidence else { return nil }
    var fields = ["op": op, "expected": expected, "model": model, "evidence": evidence]
    if op == "emergency" {
      guard let folder, let encoded = try? JSONEncoder().encode(donors) else { return nil }
      fields["folder"] = folder
      fields["donors"] = String(decoding: encoded, as: UTF8.self)
    }
    return fields
  }
}

final class Host: NSObject, WKScriptMessageHandlerWithReply, WKNavigationDelegate, NSWindowDelegate,
  NSApplicationDelegate
{
  let process = Process(), input = Pipe(), output = Pipe()
  var busy = false
  var folder: String?
  private var emergency = EmergencySelection()
  private var kitFolder: String?
  private var enginePick: (fields: [String: String], folder: String)?
  private var ollamaPick: (fields: [String: String], folder: String)?
  var pick: () -> String? = {
    let panel = NSOpenPanel()
    panel.canChooseFiles = false
    panel.canChooseDirectories = true
    panel.canCreateDirectories = false
    return panel.runModal() == .OK ? panel.url?.path : nil
  }
  var pickPack: () -> String? = {
    let panel = NSOpenPanel()
    panel.canChooseFiles = true
    panel.canChooseDirectories = false
    panel.allowsMultipleSelection = false
    return panel.runModal() == .OK ? panel.url?.path : nil
  }
  var pickComparison: () -> String? = {
    let panel = NSOpenPanel()
    panel.canChooseFiles = true
    panel.canChooseDirectories = false
    panel.canCreateDirectories = false
    panel.allowsMultipleSelection = false
    panel.resolvesAliases = false
    panel.allowedContentTypes = ["yaml", "yml"].compactMap { UTType(filenameExtension: $0) }
    guard panel.runModal() == .OK, let url = panel.url, url.isFileURL,
      ["yaml", "yml"].contains(url.pathExtension.lowercased())
    else { return nil }
    return url.path
  }
  var web: WKWebView!
  var window: NSWindow!
  func start() throws {
    struct MenuLabels: Decodable {
      let brand, aboutApp, hideApp, quitApp: String
    }
    let labels = try JSONDecoder().decode(
      MenuLabels.self, from: Data(contentsOf: asset("locales/en/gallery.json")))
    let brand = labels.brand
    let menuBar = NSMenu()
    let appMenu = NSMenu(title: brand)
    menuBar.addItem(withTitle: brand, action: nil, keyEquivalent: "").submenu = appMenu
    appMenu.addItem(
      withTitle: labels.aboutApp, action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)),
      keyEquivalent: "")
    appMenu.addItem(.separator())
    appMenu.addItem(
      withTitle: labels.hideApp, action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
    appMenu.addItem(
      withTitle: labels.quitApp, action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
    NSApp.mainMenu = menuBar
    if let icon = NSImage(contentsOf: asset("desktop/Reliquary.png")) {
      NSApp.applicationIconImage = icon
      NSApp.dockTile.display()
    }
    process.executableURL =
      bundled
      ? Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS/gallery")
      : URL(fileURLWithPath: "target/debug/examples/gallery")
    process.standardInput = input
    process.standardOutput = output
    try process.run()
    let config = WKWebViewConfiguration()
    config.websiteDataStore = .nonPersistent()
    config.userContentController.addScriptMessageHandler(self, contentWorld: .page, name: "library")
    web = GalleryView(frame: .zero, configuration: config)
    web.navigationDelegate = self
    let size = NSScreen.main?.visibleFrame.size ?? NSSize(width: 1200, height: 800)
    window = NSWindow(
      contentRect: NSRect(
        x: 0, y: 0, width: min(1440, size.width), height: min(820, size.height - 40)),
      styleMask: [.titled, .closable, .resizable, .miniaturizable], backing: .buffered, defer: false
    )
    window.delegate = self
    window.contentMinSize = NSSize(width: 340, height: 400)
    window.title = brand
    window.contentView = web
    window.center()
    web.loadHTMLString(try document(), baseURL: nil)
    window.makeKeyAndOrderFront(nil)
    NSApp.activate(ignoringOtherApps: true)
  }
  func webView(
    _ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
    decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
  ) {
    decisionHandler(
      action.request.url?.absoluteString == "about:blank" && action.targetFrame?.isMainFrame == true
        ? .allow : .cancel)
  }
  func windowShouldClose(_ sender: NSWindow) -> Bool { !busy }
  func windowWillClose(_ notification: Notification) { NSApp.terminate(nil) }
  func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
    busy ? .terminateCancel : .terminateNow
  }
  func applicationWillTerminate(_ notification: Notification) {
    try? input.fileHandleForWriting.close()
  }

  func userContentController(
    _ controller: WKUserContentController, didReceive message: WKScriptMessage,
    replyHandler: @escaping (Any?, String?) -> Void
  ) {
    // A provider store selection is single-use, even across malformed requests.
    let store = ollamaPick
    ollamaPick = nil
    if busy, message.frameInfo.isMainFrame, let stop = message.body as? [String: String],
      stop == ["op": "interrupt"], process.isRunning
    {
      kill(process.processIdentifier, SIGUSR1)
      replyHandler(["result": true], nil)
      return
    }
    guard !busy, message.frameInfo.isMainFrame, var request = message.body as? [String: String],
      let op = request["op"], request["folder"] == nil, request["file"] == nil
    else {
      replyHandler(nil, "INVALID_INPUT")
      return
    }
    // The signed media picker grants only the next kit preview a path.
    let media = kitFolder
    kitFolder = nil
    let grant = enginePick
    enginePick = nil
    var pickedPath: String?
    var selectedEngine: [String: String]?
    let runtimeSigner: String?
    if ["enginefolder", "repairengine", "removeengine", "cacheengine"].contains(op) || (op == "runcheck" && request["key"] != nil) {
      var fields: Set<String> = ["op", "drive", "key", "version"]
      if op == "runcheck" {
        fields = ["op", "drive", "model", "key"]
        if request["version"] != nil { fields.insert("version") }
        if request["context"] != nil { fields.insert("context") }
      }
      if op == "enginefolder" { fields.insert("selection") }
      if op == "removeengine" { fields.insert("retention") }
      if op == "cacheengine" { fields.formUnion(["target", "mode"]) }
      guard Set(request.keys) == fields,
        let key = request["key"], key.hasPrefix("ed25519:"),
        let bytes = Data(base64Encoded: String(key.dropFirst(8))), bytes.count == 32,
        "ed25519:" + bytes.base64EncodedString() == key
      else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      let fingerprint = SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
      runtimeSigner = op == "enginefolder" ? nil : fingerprint
      if op == "enginefolder" {
        busy = true
        let path = pick()
        busy = false
        if let path {
          request["op"] = "addengine"
          enginePick = (request, path)
          selectedEngine = ["folder": path, "signer": fingerprint]
        } else {
          pickedPath = ""
        }
      }
    } else {
      runtimeSigner = nil
    }
    switch op {
    case "ollamafolder":
      guard Set(request.keys) == ["op", "drive", "model"] else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      folder = nil
      busy = true
      let path = pick()
      busy = false
      if let path {
        request["op"] = "ollamaimport"
        ollamaPick = (request, path)
      }
      pickedPath = path ?? ""
    case "ollamaimport":
      guard let store, request == store.fields else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      request["folder"] = store.folder
    case "addengine":
      guard let grant, request == grant.fields else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      request["folder"] = grant.folder
    case "kitfolder":
      guard request.count == 1 else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      busy = true
      kitFolder = pick()
      busy = false
      pickedPath = kitFolder ?? ""
    case "addkit":
      guard Set(request.keys) == ["op", "drive", "key"], let media else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      request["folder"] = media
    case "emergencyPick":
      guard request.count == 2, let role = request["role"] else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      busy = true
      let path = emergency.choose(role, using: pick)
      busy = false
      guard let path else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      pickedPath = path
    case "emergencyRemove":
      guard request.count == 2, let index = request["index"], emergency.remove(index) else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
    case "emergencyReset":
      guard request.count == 1 else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      emergency = EmergencySelection()
    case "inspectsealed", "emergency":
      guard request.count == 2, let expected = request["expected"],
        let prepared = emergency.prepare(op, expected: expected)
      else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      request = prepared
    case "approve", "list":
      emergency = EmergencySelection()
    default: break
    }
    // Editing a selection also retires any previous worker approval.
    let edited = ["enginefolder", "kitfolder", "ollamafolder", "emergencyPick", "emergencyRemove", "emergencyReset"].contains(op)
    if edited { request = ["op": "cancel"] }
    let chosenPath = pickedPath
    let chosenEngine = selectedEngine
    if op == "openpack" {
      guard request.count == 1, let path = pickPack() else {
        replyHandler(["result": false], nil)
        return
      }
      request["file"] = path
    }
    if op == "compare" {
      let fields: Set<String> = ["op", "models", "repeat", "blind"]
      let keys = Set(request.keys)
      guard keys == fields || keys == fields.union(["key", "version"]) else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      guard let path = pickComparison() else {
        replyHandler(["result": false], nil)
        return
      }
      request["file"] = path
    }
    if op == "choose" {
      folder = pick()
      replyHandler(["result": folder ?? ""], nil)
      return
    }
    if ["register", "save", "create", "discoverfolder", "evidence", "verifyrecords", "packexport", "exporttails"].contains(op) {
      guard let chosen = folder else {
        replyHandler(nil, "INVALID_INPUT")
        return
      }
      request["folder"] = chosen
      if ["evidence", "verifyrecords", "packexport", "exporttails"].contains(op) { folder = nil }
      if op == "discoverfolder" {
        request["op"] = "discover"
        folder = nil
      }
    }
    if ["cancel", "approve", "list"].contains(op) { folder = nil }
    if op == "ollamachat" || op == "ollamaturn" {
      let field = op == "ollamachat" ? "confirmation" : "prompt"
      guard Set(request.keys) == ["op", "id", "drive", "model", field] else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
    }
    let turnID = op == "ollamaturn" ? request["id"] : nil
    var payload: [String: Any] = request
    if ["fit", "shrink", "runcheck", "providercheck"].contains(op), let text = request["context"] {
      guard let tokens = UInt64(text), tokens > 0, String(tokens) == text else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      payload["context"] = tokens
    }
    if op == "organize", let revision = request.removeValue(forKey: "revision") {
      request.removeValue(forKey: "op")
      payload = ["op": op, "revision": revision, "change": request]
    }
    guard var data = try? JSONSerialization.data(withJSONObject: payload), data.count < 65535 else {
      replyHandler(nil, "INVALID_INPUT")
      return
    }
    data.append(10)
    busy = true
    let packet = data
    DispatchQueue.global(qos: .userInitiated).async { [self] in
      do {
        try input.fileHandleForWriting.write(contentsOf: packet)
        var buffer = Data()
        var deltaBytes = 0
        var deltaCount = 0
        // Allow escaped UTF-8 plus framing, but never queue a whole stream.
        let frameLimit = (op == "ollamaturn" ? 8 : 64) * 1024 * 1024
        while buffer.count < frameLimit {
          let chunk = output.fileHandleForReading.availableData
          if chunk.isEmpty { break }
          buffer.append(chunk)
          while let end = buffer.firstIndex(of: 10) {
            let line = buffer.prefix(upTo: end)
            guard line.count <= frameLimit else { throw CocoaError(.fileReadCorruptFile) }
            let decoded = try JSONSerialization.jsonObject(with: line)
            buffer.removeSubrange(...end)
            guard let response = decoded as? [String: Any] else {
              throw CocoaError(.fileReadCorruptFile)
            }
            if let frame = response["delta"] {
              guard response.count == 1, let turnID, let delta = frame as? [String: String],
                delta.count == 2, delta["id"] == turnID, let text = delta["text"], !text.isEmpty,
                deltaCount < 65_536, text.utf8.count <= 1_048_576 - deltaBytes
              else { throw CocoaError(.fileReadCorruptFile) }
              deltaCount += 1
              deltaBytes += text.utf8.count
              // Only the pipe reader waits. Keep the main queue free for Stop
              // and require delivery before reading another delta or final result.
              let finished = DispatchSemaphore(value: 0)
              let accepted = DispatchSemaphore(value: 0)
              let deadline = DispatchTime.now() + .seconds(10)
              DispatchQueue.main.async {
                guard DispatchTime.now() < deadline else { return }
                self.web.callAsyncJavaScript(
                  "return window.ollamaDelta(delta)",
                  arguments: ["delta": delta], in: nil, in: .page
                ) { result in
                  if case .success(let value) = result, value as? Bool == true {
                    accepted.signal()
                  }
                  finished.signal()
                }
              }
              guard finished.wait(timeout: deadline) == .success,
                accepted.wait(timeout: .now()) == .success
              else { throw CocoaError(.fileReadCorruptFile) }
            } else if let event = response["event"] {
              guard op != "ollamaturn" else { throw CocoaError(.fileReadCorruptFile) }
              DispatchQueue.main.async {
                self.web.callAsyncJavaScript(
                  "window.progress(event,message)",
                  arguments: ["event": event, "message": response["message"] ?? ""], in: nil,
                  in: .page, completionHandler: nil)
              }
            } else {
              DispatchQueue.main.async {
                self.busy = false
                if let runtimeSigner, let plan = response["result"], response["error"] == nil {
                  let kind = op == "runcheck" ? "check" : "plan"
                  replyHandler(["result": [kind: plan, "signer": runtimeSigner]], nil)
                } else if edited && response["error"] == nil {
                  if let chosenEngine {
                    replyHandler(["result": chosenEngine], nil)
                  } else if let chosenPath {
                    replyHandler(["result": chosenPath], nil)
                  } else {
                    replyHandler(["result": true], nil)
                  }
                } else {
                  replyHandler(response, nil)
                }
              }
              return
            }
          }
        }
      } catch {}
      if op == "ollamaturn", process.isRunning {
        kill(process.processIdentifier, SIGUSR1)
        try? output.fileHandleForReading.close()
      }
      try? input.fileHandleForWriting.close()
      DispatchQueue.main.async {
        self.busy = false
        replyHandler(nil, "CHECK_INCOMPLETE")
      }
    }
  }
}

if let name = Bundle.main.object(forInfoDictionaryKey: "CFBundleDisplayName") as? String {
  ProcessInfo.processInfo.processName = name
}
let app = NSApplication.shared
let host = Host()
app.delegate = host
app.setActivationPolicy(.regular)
try host.start()
app.run()
