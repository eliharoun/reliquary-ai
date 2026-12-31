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
  #if arch(arm64)
  let nativeComparison = true
  #else
  let nativeComparison = false
  #endif
  let nonce = UUID().uuidString
  return """
    <!doctype html><html lang="en"><meta charset="utf-8">
    <meta name="viewport" content="width=device-width,initial-scale=1">
    <meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src blob:; style-src 'unsafe-inline'; script-src 'nonce-\(nonce)'; base-uri 'none'; form-action 'none'">
    <style>\(try read("desktop/gallery.css"))</style><body>
    <script nonce="\(nonce)" type="module">
    const nativeComparison=\(nativeComparison)
    const assets=\(String(decoding:assets,as:UTF8.self))
    const tokens=\(try read("docs/ui/tokens.json"))
    const words=\(try read("locales/en/gallery.json"))
    \(try read("desktop/library.mjs"))
    \(try read("desktop/artwork.mjs"))
    \(try read("desktop/organize.mjs"))
    \(try read("desktop/sources.mjs"))
    \(try read("desktop/packs.mjs"))
    \(try read("desktop/compare.mjs"))
    \(try read("desktop/helpers.mjs"))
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
  enum Primary {
    case model(String)
    case vault(String)
  }

  var evidence: String?
  var primary: Primary?
  var folder: String?
  // The renderer removes by pick order, including interleaved backup vaults.
  var donors: [(path: String, backup: Bool)] = []

  mutating func choose(_ role: String, using pick: () -> String?) -> String? {
    switch role {
    case "evidence": break
    case "model", "vault": guard evidence != nil else { return nil }
    case "donor": guard primary != nil, donors.count < 32 else { return nil }
    case "backup": guard case .vault? = primary, donors.count < 32 else { return nil }
    case "folder": guard case .model? = primary else { return nil }
    default: return nil
    }
    guard let path = pick() else { return "" }
    guard path.hasPrefix("/"), !path.contains("\0") else { return nil }
    switch role {
    case "evidence": self = EmergencySelection(evidence: path)
    case "model": self = EmergencySelection(evidence: evidence, primary: .model(path))
    case "vault": self = EmergencySelection(evidence: evidence, primary: .vault(path))
    case "donor", "backup": donors.append((path, role == "backup"))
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
    guard let primary, let evidence else { return nil }
    var fields = ["op": op, "expected": expected, "evidence": evidence]
    switch primary {
    case .vault(let vault):
      guard op == "vaultinspect" || op == "vaulttrial",
        let sealed = try? JSONEncoder().encode(donors.filter { !$0.backup }.map(\.path)),
        let backups = try? JSONEncoder().encode(donors.filter { $0.backup }.map(\.path))
      else { return nil }
      fields["vault"] = vault
      fields["donors"] = String(decoding: sealed, as: UTF8.self)
      fields["backups"] = String(decoding: backups, as: UTF8.self)
      return fields
    case .model(let model):
      guard !donors.contains(where: { $0.backup }) else { return nil }
      fields["model"] = model
    }
    if op == "emergency" {
      guard let folder else { return nil }
      fields["folder"] = folder
    } else if op == "inspectdonors" {
      guard !donors.isEmpty else { return nil }
    } else if op != "inspectsealed" && op != "testrecovery" {
      return nil
    }
    if op != "inspectsealed" {
      guard let encoded = try? JSONEncoder().encode(donors.map(\.path)) else { return nil }
      fields["donors"] = String(decoding: encoded, as: UTF8.self)
    }
    return fields
  }
}

// These helpers share only the pipe and the native alert. The worker retains
// the live plan and verifies the response independently of the renderer.
private protocol NativeConsent {
  var hash: String { get }
  func fresh(_ now: Int64) -> Bool
  func labels(_ bytes: Data) -> [String: String]?
  func details(_ labels: [String: String]) -> String?
  func approval(typed: String, record: Bool, now: Int64) -> Data?
}

struct DiagnosticConsent {
  fileprivate typealias Fields = [String: Any]
  private let plan: Fields
  private let inputs: Fields
  private let runtime: Fields
  private let challenge: String
  private let labelsDigest: String
  private let issued: Int64
  private let expires: Int64
  let hash: String

  fileprivate static func matches(_ value: Any?, _ pattern: String) -> Bool {
    guard let text = value as? String, text.utf8.count <= 128 else { return false }
    return text.range(of: "\\A" + pattern + "\\z", options: .regularExpression) != nil
  }

  fileprivate static func number(_ value: Any?) -> UInt64? {
    guard let n = value as? NSNumber,
      CFGetTypeID(n) != CFBooleanGetTypeID(), !CFNumberIsFloatType(n)
    else { return nil }
    return UInt64(n.stringValue)
  }

  fileprivate static func flag(_ value: Any?) -> Bool? {
    guard let n = value as? NSNumber, CFGetTypeID(n) == CFBooleanGetTypeID() else { return nil }
    return n.boolValue
  }

  private static func validHistory(_ runtime: Fields) -> Bool {
    guard let generated = flag(runtime["generated_text"]) else { return false }
    if !generated { return runtime.count == 23 && runtime["previous_generation"] == nil }
    guard runtime.count == 24, let old = runtime["previous_generation"] as? Fields,
      let date = old["date"] as? String, matches(date, "[0-9T:.\\-]{19,29}Z"),
      let tokens = number(old["visible_tokens"]), (1...UInt64(UInt32.max)).contains(tokens),
      number(old["measured_millitokens_per_second"]) != nil,
      old["chat_passed"] == nil ? old.count == 3 : old.count == 4 && flag(old["chat_passed"]) != nil
    else { return false }
    let format = ISO8601DateFormatter()
    if date.contains(".") { format.formatOptions.insert(.withFractionalSeconds) }
    return format.date(from: date) != nil
  }

  fileprivate static func validRuntime(_ r: Fields, profile: UInt64) -> Bool {
    guard validHistory(r), r["qualification"] as? String == "matched",
      let grants = r["capabilities"] as? Fields, grants.count == 4,
      ["chat", "comparison", "codex", "claude_code"].allSatisfy({ flag(grants[$0]) != nil }),
      r["target"] as? String == "macos-arm64-metal",
      let version = r["version"] as? String, matches(version, "v[0-9]+\\.[0-9]+\\.[0-9]+"),
      version.dropFirst().split(separator: ".").allSatisfy({ part in
        guard let n = UInt32(part) else { return false }
        return String(n) == part
      }),
      let minimum = r["minimum_os"] as? String, minimum.utf8.count <= 32,
      matches(minimum, "[0-9]+(\\.[0-9]+){0,3}"),
      matches(r["commit"], "[a-f0-9]{40}"),
      ["signer", "server_sha256", "manifest_sha256", "source_manifest_sha256"]
        .allSatisfy({ matches(r[$0], "[a-f0-9]{64}") }),
      ["pinned", "local_space_sufficient", "cache_space_sufficient", "cache_verified"]
        .allSatisfy({ flag(r[$0]) == true }),
      flag(r["loader_verified"]) == false, flag(r["launch_authorized"]) == false,
      number(r["cache_copy_bytes"]) == 0, number(r["cache_peak_bytes"]) == 0,
      let count = number(r["library_count"]), let required = number(r["required_library_count"]),
      required <= count, let code = number(r["code_bytes"]), code > 0,
      let session = number(r["session_peak_bytes"]), session >= code, profile > session
    else { return false }
    return true
  }

  static func validate(_ line: Data, now: Int64) -> DiagnosticConsent? {
    // Wire values are ASCII without escapes. Count keys on the wire because
    // Foundation's dictionary parser would otherwise collapse duplicate keys.
    guard line.count <= 65_535, line.allSatisfy({ (32...126).contains($0) && $0 != 92 }),
      let envelope = try? JSONSerialization.jsonObject(with: line) as? Fields, envelope.count == 3,
      let challenge = envelope["challenge"] as? String, matches(challenge, "[a-f0-9]{64}"),
      let labels = envelope["labels_sha256"] as? String, matches(labels, "[a-f0-9]{64}"),
      let p = envelope["plan"] as? Fields, p.count == 24,
      let inputs = p["inputs"] as? Fields, inputs.count == 5,
      let runtime = p["runtime"] as? Fields
    else { return nil }
    var quoted = false, keys = 0, previous: UInt8 = 0
    for byte in line where byte != 32 {
      if byte == 34 { quoted.toggle() }
      if !quoted && byte == 58 { keys += 1 }
      if !quoted && byte == 125 && previous == 44 { return nil }
      previous = byte
    }
    let historical = (runtime["previous_generation"] as? Fields)?.count ?? 0
    guard keys == envelope.count + p.count + inputs.count + runtime.count + 4 + historical,
      number(p["version"]) == 1, p["caller"] as? String == "desktop",
      p["action"] as? String == "diagnostic.chat-v1", p["effect"] as? String == "costly",
      p["isolation"] as? String == "mac_sandbox",
      ["offline", "execution", "record_measurement"].allSatisfy({ flag(p[$0]) == true }),
      flag(p["network"]) == false, flag(p["history"]) == false,
      number(p["max_tokens"]) == 64, number(p["reserve_bytes"]) == 2_147_483_648,
      let state = number(p["state_budget_bytes"]), state > 1_048_576,
      let workspace = number(p["workspace_budget_bytes"]), workspace > 0,
      let profile = number(p["profile_budget_bytes"]), validRuntime(runtime, profile: profile),
      let context = number(inputs["context"]), (1...UInt64(UInt32.max)).contains(context),
      let files = number(inputs["weight_files"]), files > 0,
      let bytes = number(inputs["weight_bytes"]), bytes >= files,
      matches(inputs["inputs_sha256"], "[a-f0-9]{64}"),
      matches(inputs["template_sha256"], "[a-f0-9]{64}"),
      matches(p["content_id"], "[a-f0-9]{64}"),
      let hash = p["plan_hash"] as? String, matches(hash, "[a-f0-9]{64}"),
      ["plan_id", "vault_id", "model_id"].allSatisfy({
        matches(p[$0], "[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}")
      }),
      let start = number(p["created_at"]), let issued = Int64(exactly: start),
      let end = number(p["expires_at"]), let expires = Int64(exactly: end),
      expires - issued == 1800, issued <= now, now < expires
    else { return nil }
    return DiagnosticConsent(
      plan: p, inputs: inputs, runtime: runtime, challenge: challenge, labelsDigest: labels,
      issued: issued, expires: expires, hash: hash)
  }

  func fresh(_ now: Int64) -> Bool { issued <= now && now < expires }

  func approval(typed: String, record: Bool, now: Int64) -> Data? {
    guard record, typed.utf8.elementsEqual(hash.utf8), fresh(now) else { return nil }
    return Data("{\"challenge\":\"\(challenge)\",\"plan_hash\":\"\(hash)\",\"record\":true}\n".utf8)
  }

  func labels(_ bytes: Data) -> [String: String]? {
    guard bytes.count <= 65_535,
      SHA256.hash(data: bytes).map({ String(format: "%02x", $0) }).joined() == labelsDigest,
      let words = try? JSONDecoder().decode([String: String].self, from: bytes),
      ["cancel", "approve", "title", "summary", "hash", "type", "details", "record", "previous"]
        .allSatisfy({ words[$0]?.isEmpty == false }), details(words) != nil
    else { return nil }
    return words
  }

  func details(_ labels: [String: String]) -> String? {
    guard let effects = labels["effects"] else { return nil }
    var lines = [effects, ""]
    let groups = [
      (plan, ["vault_id", "model_id", "content_id", "plan_id", "created_at", "expires_at"]),
      (inputs, ["context", "weight_files", "weight_bytes", "inputs_sha256", "template_sha256"]),
      (runtime, ["version", "target", "minimum_os", "commit", "signer", "manifest_sha256",
                 "source_manifest_sha256", "server_sha256", "library_count",
                 "required_library_count", "code_bytes", "session_peak_bytes"]),
      (plan, ["state_budget_bytes", "profile_budget_bytes", "workspace_budget_bytes", "reserve_bytes"])
    ]
    for (values, names) in groups {
      for name in names {
        guard let value = values[name], let label = labels[name] else { return nil }
        lines.append("\(label)   \(value)")
      }
      lines.append("")
    }
    if runtime["previous_generation"] != nil {
      guard let previous = labels["previous"] else { return nil }
      lines.append(previous)
    }
    return lines.joined(separator: "\n")
  }
}

@MainActor
private final class DiagnosticDialog: NSObject, NSTextFieldDelegate {
  private let consent: any NativeConsent
  private let parent: pid_t
  private let alert = NSAlert()
  private let field = NSTextField()
  private let record = NSButton(checkboxWithTitle: "", target: nil, action: nil)

  private init(_ consent: any NativeConsent, parent: pid_t) {
    self.consent = consent
    self.parent = parent
  }

  private static var now: Int64 { Int64(Date().timeIntervalSince1970) }

  private static func pollInput(_ timeout: Int32) -> Int32 {
    var input = pollfd(fd: STDIN_FILENO, events: Int16(POLLIN), revents: 0)
    return Darwin.poll(&input, 1, timeout)
  }

  private func valid() -> Bool {
    getppid() == parent && Self.pollInput(0) == 0 && consent.fresh(Self.now)
  }

  private func approval() -> Data? {
    consent.approval(typed: field.stringValue, record: record.state == .on, now: Self.now)
  }

  @objc private func updateConsent() {
    alert.buttons.last?.isEnabled = approval() != nil
  }

  func controlTextDidChange(_ notification: Notification) { updateConsent() }

  private func present(_ words: [String: String]) -> Data? {
    guard let details = consent.details(words), valid() else { return nil }
    let label = { (key: String) in words[key] ?? "" }
    alert.messageText = label("title")
    alert.informativeText = label("summary")
    let cancel = alert.addButton(withTitle: label("cancel"))
    cancel.keyEquivalent = "\r"
    let approve = alert.addButton(withTitle: label("approve"))
    approve.keyEquivalent = ""
    approve.isEnabled = false

    let width: CGFloat = 540
    let panel = NSView(frame: NSRect(x: 0, y: 0, width: width, height: 343))
    let scroll = NSTextView.scrollableTextView()
    guard let text = scroll.documentView as? NSTextView else { return nil }
    scroll.frame = NSRect(x: 0, y: 154, width: width, height: 189)
    scroll.hasVerticalScroller = true
    scroll.borderType = .bezelBorder
    text.isEditable = false
    text.isSelectable = true
    text.textContainerInset = NSSize(width: 5, height: 6)
    text.font = .systemFont(ofSize: 13)
    text.string = details
    text.setAccessibilityLabel(label("details"))
    panel.addSubview(scroll)
    let hashLabel = NSTextField(labelWithString: label("hash"))
    hashLabel.frame = NSRect(x: 0, y: 126, width: width, height: 20)
    panel.addSubview(hashLabel)
    let hash = NSTextField(labelWithString: consent.hash)
    hash.isSelectable = true
    hash.font = .monospacedSystemFont(ofSize: 13, weight: .regular)
    hash.frame = NSRect(x: 0, y: 103, width: width, height: 22)
    hash.setAccessibilityLabel(label("hash"))
    panel.addSubview(hash)
    let prompt = NSTextField(labelWithString: label("type"))
    prompt.frame = NSRect(x: 0, y: 75, width: width, height: 21)
    panel.addSubview(prompt)
    field.frame = NSRect(x: 0, y: 44, width: width, height: 26)
    field.font = .monospacedSystemFont(ofSize: 13, weight: .regular)
    field.setAccessibilityLabel(label("type"))
    field.delegate = self
    panel.addSubview(field)
    if consent is DiagnosticConsent {
      record.title = label("record")
      record.state = .off
      record.frame = NSRect(x: 0, y: 7, width: width, height: 24)
      record.target = self
      record.action = #selector(updateConsent)
      panel.addSubview(record)
    }
    alert.accessoryView = panel
    alert.window.defaultButtonCell = cancel.cell as? NSButtonCell
    alert.window.initialFirstResponder = field
    let monitor = Timer(timeInterval: 0.15, target: self, selector: #selector(checkParent),
                        userInfo: nil, repeats: true)
    RunLoop.main.add(monitor, forMode: .modalPanel)
    // This accessory process has no application menu to route Edit shortcuts.
    let keyboard = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
      if event.keyCode == 53 {
        NSApp.abortModal()
        return nil
      }
      guard event.modifierFlags.intersection(.deviceIndependentFlagsMask) == .command else { return event }
      switch event.charactersIgnoringModifiers {
      case "a": NSApp.sendAction(#selector(NSText.selectAll(_:)), to: nil, from: nil)
      case "c": NSApp.sendAction(#selector(NSText.copy(_:)), to: nil, from: nil)
      case "v": NSApp.sendAction(#selector(NSText.paste(_:)), to: nil, from: nil)
      case "w", "q": NSApp.abortModal()
      default: return event
      }
      return nil
    }
    defer {
      monitor.invalidate()
      if let keyboard { NSEvent.removeMonitor(keyboard) }
    }
    NSApp.activate(ignoringOtherApps: true)
    guard alert.runModal() == .alertSecondButtonReturn, valid() else { return nil }
    return approval()
  }

  @objc private func checkParent() {
    if !valid() { NSApp.abortModal() }
  }

  static func run(conversion: Bool = false, serving: Bool = false, pair: Bool = false,
                  chat: Bool = false) -> Int32 {
    let parent = getppid()
    var info = stat()
    guard bundled, parent > 1, fstat(STDIN_FILENO, &info) == 0,
      info.st_mode & S_IFMT == S_IFIFO, fstat(STDOUT_FILENO, &info) == 0,
      info.st_mode & S_IFMT == S_IFIFO
    else { return 2 }
    let deadline = DispatchTime.now() + .seconds(10)
    var line = Data()
    while true {
      guard getppid() == parent else { return 130 }
      guard DispatchTime.now() < deadline else { return 2 }
      let status = pollInput(100)
      guard status >= 0 else { return 2 }
      if status == 0 { continue }
      var buffer = [UInt8](repeating: 0, count: 4096)
      let n = Darwin.read(STDIN_FILENO, &buffer, 4096)
      guard n >= 0 else { return 2 }
      guard n > 0 else { return 130 }
      let bytes = buffer.prefix(n)
      if let end = bytes.firstIndex(of: 10) {
        guard end == n - 1 else { return 130 }
        line.append(contentsOf: bytes.prefix(end))
        break
      }
      line.append(contentsOf: bytes)
      guard line.count <= 65_535 else { return 2 }
    }
    guard pollInput(0) == 0, getppid() == parent else { return 130 }
    let consent: (any NativeConsent)?
    if chat { consent = VaultChatConsent.validate(line, now: now) }
    else if pair { consent = ServingPairConsent.validate(line, now: now) }
    else if serving { consent = ServingConsent.validate(line, now: now) }
    else if conversion { consent = QuantizeConsent.validate(line, now: now) }
    else { consent = DiagnosticConsent.validate(line, now: now) }
    let labels = chat ? "locales/en/vault-chat.json" : serving || pair ? "locales/en/serving.json" :
      (conversion ? "locales/en/quantize.json" : "locales/en/diagnostic.json")
    guard let consent, let bytes = try? Data(contentsOf: asset(labels)),
      let words = consent.labels(bytes) else { return 2 }
    let application = NSApplication.shared
    application.setActivationPolicy(.accessory)
    application.finishLaunching()
    let dialog = DiagnosticDialog(consent, parent: parent)
    guard let reply = dialog.present(words), dialog.valid() else { return 130 }
    signal(SIGPIPE, SIG_IGN)
    return reply.withUnsafeBytes { Darwin.write(STDOUT_FILENO, $0.baseAddress, $0.count) == $0.count ? 0 : 2 }
  }
}

// Native authority comes only from a completed worker review. Never accept a
// result, a path or the typed confirmation from the web view.
struct SizingConsent {
  private static let uuid = "[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}"
  private static let hashes = ["content_id", "signer_sha256", "manifest_sha256",
                               "executable_sha256", "model_sha256", "imatrix_sha256", "private_sha256"]
  private static let facts = ["temporary_bytes", "target_bytes", "context", "drive", "model", "content_id",
                              "release", "target", "signer_sha256", "manifest_sha256", "executable_sha256",
                              "model_sha256", "imatrix_sha256", "private_sha256", "private_bytes"]
  private let values: [String: String]
  let id: String

  private static func matches(_ text: String?, _ pattern: String) -> Bool {
    guard let text, text.utf8.count <= 128 else { return false }
    return text.range(of: "\\A(?:" + pattern + ")\\z", options: .regularExpression) != nil
  }

  static func signer(_ request: [String: String]) -> String? {
    let required: Set<String> = ["op", "drive", "model", "version", "target", "key", "manifest",
                                 "model_sha256", "imatrix_sha256"]
    guard Set(request.keys).subtracting(["on", "context"]) == required,
      request["op"] == "sizereview" || request["op"] == "convertreview",
      matches(request["drive"], uuid), matches(request["model"], uuid),
      matches(request["manifest"], "[a-f0-9]{64}"), matches(request["model_sha256"], "[a-fA-F0-9]{64}"),
      matches(request["imatrix_sha256"], "[a-fA-F0-9]{64}"),
      matches(request["target"], "macos-arm64-metal|(?:linux|windows)-(?:x64|arm64)-(?:cpu|vulkan|cuda)"),
      let version = request["version"], version.utf8.count <= 33, version.hasPrefix("v"),
      let key = request["key"], key.utf8.count == 52, key.hasPrefix("ed25519:"),
      let bytes = Data(base64Encoded: String(key.dropFirst(8))), bytes.count == 32,
      "ed25519:" + bytes.base64EncodedString() == key
    else { return nil }
    let parts = version.dropFirst().split(separator: ".", omittingEmptySubsequences: false)
    guard parts.count == 3, parts.allSatisfy({ part in
      guard let n = UInt32(part) else { return false }
      return String(n) == part
    }) else { return nil }
    if let on = request["on"], on.isEmpty || on.utf8.count > 128 || on.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains) {
      return nil
    }
    if let text = request["context"] {
      guard let n = UInt64(text), n > 0, String(n) == text else { return nil }
    }
    return SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
  }

  static func ready(_ result: [String: Any], request: [String: String]) -> SizingConsent? {
    guard request["op"] == "sizereview", let signer = signer(request), result["status"] as? String == "ready",
      Set(result.keys) == Set(facts + ["status", "id"]),
      let id = result["id"] as? String, matches(id, uuid),
      result["drive"] as? String == request["drive"], result["model"] as? String == request["model"],
      result["release"] as? String == request["version"], request["target"] == "macos-arm64-metal",
      result["target"] as? String == request["target"], result["signer_sha256"] as? String == signer,
      result["manifest_sha256"] as? String == request["manifest"],
      result["model_sha256"] as? String == request["model_sha256"]?.lowercased(),
      result["imatrix_sha256"] as? String == request["imatrix_sha256"]?.lowercased(),
      hashes.allSatisfy({ matches(result[$0] as? String, "[0-9a-f]{64}") })
    else { return nil }
    var values = result.compactMapValues { $0 as? String }
    for name in ["private_bytes", "temporary_bytes", "target_bytes", "context"] {
      guard let n = result[name] as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID(),
        !CFNumberIsFloatType(n), let value = UInt64(n.stringValue), value > 0
      else { return nil }
      values[name] = String(value)
    }
    guard let size = (result["private_bytes"] as? NSNumber)?.uint64Value, size <= 1 << 30,
      let total = (result["temporary_bytes"] as? NSNumber)?.uint64Value, total >= size,
      total <= UInt64.max - (2 << 30),
      request["context"] == nil || values["context"] == request["context"]
    else { return nil }
    return SizingConsent(values: values, id: id)
  }

  func matches(_ request: [String: String]) -> Bool {
    request.count == 4 && request["op"] == "sizeapprove" && request["id"] == id &&
      request["drive"] == values["drive"] && request["model"] == values["model"]
  }

  func approval(typed: String) -> String? {
    typed.utf8.elementsEqual(id.utf8) ? id : nil
  }

  func details(_ words: [String: String]) -> String? {
    guard (Self.facts + ["title", "summary", "effects", "details", "cancel", "approve", "type", "id"])
      .allSatisfy({ words[$0]?.isEmpty == false }) else { return nil }
    var lines = [String]()
    for key in Self.facts {
      guard let label = words[key], let value = values[key] else { return nil }
      lines.append("\(label)   \(value)")
    }
    return lines.joined(separator: "\n")
  }
}

@MainActor
private final class SizingDialog: NSObject, NSTextFieldDelegate {
  private let consent: SizingConsent
  private let field = NSTextField()
  private let alert = NSAlert()

  init(_ consent: SizingConsent) { self.consent = consent }

  func controlTextDidChange(_ notification: Notification) {
    alert.buttons.last?.isEnabled = consent.approval(typed: field.stringValue) != nil
  }

  func present() -> String? {
    guard let bytes = try? Data(contentsOf: asset("locales/en/sizing.json")), bytes.count <= 65_535,
      let words = try? JSONDecoder().decode([String: String].self, from: bytes),
      let details = consent.details(words)
    else { return nil }
    let label = { (key: String) in words[key] ?? "" }
    alert.messageText = label("title")
    alert.informativeText = label("summary") + "\n\n" + label("effects")
    let cancel = alert.addButton(withTitle: label("cancel"))
    cancel.keyEquivalent = "\r"
    let approve = alert.addButton(withTitle: label("approve"))
    approve.keyEquivalent = ""
    approve.isEnabled = false

    let width: CGFloat = 540
    let panel = NSView(frame: NSRect(x: 0, y: 0, width: width, height: 300))
    let scroll = NSTextView.scrollableTextView()
    guard let text = scroll.documentView as? NSTextView else { return nil }
    scroll.frame = NSRect(x: 0, y: 112, width: width, height: 188)
    scroll.hasVerticalScroller = true
    scroll.borderType = .bezelBorder
    text.isEditable = false
    text.isSelectable = true
    text.textContainerInset = NSSize(width: 5, height: 6)
    text.font = .systemFont(ofSize: 13)
    text.string = details
    text.setAccessibilityLabel(label("details"))
    panel.addSubview(scroll)
    let idLabel = NSTextField(labelWithString: label("id"))
    idLabel.frame = NSRect(x: 0, y: 85, width: width, height: 20)
    panel.addSubview(idLabel)
    let id = NSTextField(labelWithString: consent.id)
    id.isSelectable = true
    id.font = .monospacedSystemFont(ofSize: 13, weight: .regular)
    id.frame = NSRect(x: 0, y: 62, width: width, height: 22)
    id.setAccessibilityLabel(label("id"))
    panel.addSubview(id)
    let prompt = NSTextField(labelWithString: label("type"))
    prompt.frame = NSRect(x: 0, y: 34, width: width, height: 21)
    panel.addSubview(prompt)
    field.frame = NSRect(x: 0, y: 2, width: width, height: 26)
    field.font = .monospacedSystemFont(ofSize: 13, weight: .regular)
    field.setAccessibilityLabel(label("type"))
    field.delegate = self
    panel.addSubview(field)
    alert.accessoryView = panel
    alert.window.defaultButtonCell = cancel.cell as? NSButtonCell
    alert.window.initialFirstResponder = field
    guard alert.runModal() == .alertSecondButtonReturn else { return nil }
    return consent.approval(typed: field.stringValue)
  }
}

struct QuantizeConsent {
  private typealias Fields = [String: Any]
  private let challenge: String
  private let labelsDigest: String
  private let issued: Int64
  private let machine: String?
  private let plan: Fields
  private let sizing: Fields
  let hash: String

  private static let hashes = ["content_id", "signer_sha256", "manifest_sha256", "executable_sha256",
                               "model_sha256", "imatrix_sha256", "private_sha256"]
  private static let identifiers = ["id", "drive", "model"]
  private static let sizes = ["target_bytes", "context", "private_bytes", "temporary_bytes"]
  private static let reserve: UInt64 = 2 << 30

  private static func matches(_ value: Any?, _ pattern: String) -> Bool {
    guard let s = value as? String, s.utf8.count <= 128 else { return false }
    return s.range(of: "\\A(?:" + pattern + ")\\z", options: .regularExpression) != nil
  }

  private static func number(_ value: Any?) -> UInt64? {
    guard let n = value as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID(),
      !CFNumberIsFloatType(n), let v = UInt64(n.stringValue), v > 0 else { return nil }
    return v
  }

  private static func flag(_ value: Any?) -> Bool? {
    guard let n = value as? NSNumber, CFGetTypeID(n) == CFBooleanGetTypeID() else { return nil }
    return n.boolValue
  }

  private static func validMachine(_ value: String) -> Bool {
    guard matches(value, "[A-Za-z0-9 ()+]{1,128}") else { return false }
    let text = value.lowercased().split(separator: " ").joined(separator: " ")
    let memory = "[1-9][0-9]{0,4} ?gi?b"
    let graphics = "(?:integrated|" + memory + " vram|(?:nvidia )?(?:geforce )?rtx [0-9]{4}(?: ti)?(?: super)?(?: " + memory + ")?(?: laptop(?: gpu)?)?)"
    let free = "(?: \\((?:0 ?gi?b|" + memory + ") free\\))?"
    return matches(text, memory + "(?: mac| pc| laptop)?") ||
      matches(text, graphics + free + " ?\\+ ?" + memory + "(?: pc| laptop)?")
  }

  private static func checkedSizing(_ p: Fields) -> Fields? {
    guard Set(p.keys) == ["sizing", "status", "hash", "original_bytes", "requantize", "build",
                          "temporary_bytes", "vault_bytes", "shared_volume"],
      p["status"] as? String == "ready", matches(p["hash"], "[0-9a-f]{64}"),
      matches(p["build"], "b[1-9][0-9]{0,9}"), flag(p["requantize"]) != nil,
      let shared = flag(p["shared_volume"]), let original = number(p["original_bytes"]),
      let temporary = number(p["temporary_bytes"]), let vault = number(p["vault_bytes"]),
      let s = p["sizing"] as? Fields,
      Set(s.keys) == Set(identifiers + hashes + sizes + ["status", "release", "target"]),
      s["status"] as? String == "ready", s["target"] as? String == "macos-arm64-metal",
      hashes.allSatisfy({ matches(s[$0], "[a-f0-9]{64}") }),
      identifiers.allSatisfy({ matches(s[$0], "[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}") }),
      let version = s["release"] as? String, matches(version, "v[0-9]+\\.[0-9]+\\.[0-9]+"),
      version.dropFirst().split(separator: ".").allSatisfy({ part in
        guard let n = UInt32(part) else { return false }
        return String(n) == part
      }),
      number(s["context"]) != nil, let target = number(s["target_bytes"]),
      target >= 64 << 20, target <= 1 << 53, original > target,
      let matrix = number(s["private_bytes"]), matrix <= 1 << 30,
      let staged = number(s["temporary_bytes"]), staged > matrix,
      temporary > target, temporary - target > staged, temporary <= UInt64.max - reserve,
      vault > reserve + target, !shared || vault <= UInt64.max - temporary
    else { return nil }
    return s
  }

  // This ticket can only ask the worker for its own separate native consent.
  static func ticket(_ result: [String: Any], request: [String: String]) -> [String: String]? {
    guard request["op"] == "convertreview", let signer = SizingConsent.signer(request),
      let s = checkedSizing(result), let id = s["id"] as? String,
      let drive = request["drive"], drive == s["drive"] as? String,
      let model = request["model"], model == s["model"] as? String,
      request["target"] == s["target"] as? String, request["version"] == s["release"] as? String,
      signer == s["signer_sha256"] as? String, request["manifest"] == s["manifest_sha256"] as? String,
      request["model_sha256"]?.lowercased() == s["model_sha256"] as? String,
      request["imatrix_sha256"]?.lowercased() == s["imatrix_sha256"] as? String,
      let context = number(s["context"]), request["context"] == nil || request["context"] == String(context)
    else { return nil }
    return ["op": "convertapprove", "id": id, "drive": drive, "model": model]
  }

  static func validate(_ line: Data, now: Int64) -> QuantizeConsent? {
    guard line.count <= 65_535, line.allSatisfy({ (32...126).contains($0) && $0 != 92 }),
      let envelope = try? JSONSerialization.jsonObject(with: line) as? Fields,
      Set(envelope.keys) == ["challenge", "labels_sha256", "plan", "created_at", "machine"],
      let challenge = envelope["challenge"] as? String, matches(challenge, "[0-9a-f]{64}"),
      let labels = envelope["labels_sha256"] as? String, matches(labels, "[0-9a-f]{64}"),
      let time = number(envelope["created_at"]), let issued = Int64(exactly: time),
      issued <= Int64.max - 300, issued <= now, now < issued + 300,
      let p = envelope["plan"] as? Fields, let s = checkedSizing(p), let hash = p["hash"] as? String
    else { return nil }
    let machine = envelope["machine"] as? String
    guard envelope["machine"] is NSNull || machine.map(validMachine) == true else { return nil }
    // Each validated value is a scalar except the two nested dictionaries.
    // Reject duplicates hidden by Foundation and non-standard trailing commas.
    var quoted = false, keys = 0, previous: UInt8 = 0
    for byte in line where byte != 32 {
      if byte == 34 { quoted.toggle() }
      if !quoted && byte == 58 { keys += 1 }
      if !quoted && byte == 125 && previous == 44 { return nil }
      previous = byte
    }
    guard keys == envelope.count + p.count + s.count else { return nil }
    return QuantizeConsent(challenge: challenge, labelsDigest: labels, issued: issued, machine: machine,
                            plan: p, sizing: s, hash: hash)
  }

  func fresh(_ now: Int64) -> Bool { issued <= now && now < issued + 300 }

  func approval(typed: String, record: Bool, now: Int64) -> Data? {
    guard !record, fresh(now), typed.utf8.elementsEqual(hash.utf8) else { return nil }
    return Data("{\"challenge\":\"\(challenge)\",\"plan_hash\":\"\(hash)\",\"convert\":true}\n".utf8)
  }

  func labels(_ bytes: Data) -> [String: String]? {
    guard bytes.count <= 65_535,
      SHA256.hash(data: bytes).map({ String(format: "%02x", $0) }).joined() == labelsDigest,
      let words = try? JSONDecoder().decode([String: String].self, from: bytes),
      details(words) != nil else { return nil }
    return words
  }

  func details(_ words: [String: String]) -> String? {
    let labels = ["title", "summary", "effects", "cancel", "approve", "details", "hash", "type",
                  "local", "machine", "shared", "separate", "requantize", "first", "created", "expires"]
    guard labels.allSatisfy({ words[$0]?.isEmpty == false }),
      let effects = words["effects"], let local = words["local"], let host = words["machine"],
      let issuedLabel = words["created"], let endLabel = words["expires"],
      let storage = words[Self.flag(plan["shared_volume"]) == true ? "shared" : "separate"],
      let precision = words[Self.flag(plan["requantize"]) == true ? "requantize" : "first"]
    else { return nil }
    var lines = [precision, effects, "", storage, machine.map { "\(host)   \($0)" } ?? local]
    let groups = [
      (plan, ["original_bytes", "temporary_bytes", "vault_bytes", "build"]),
      (sizing, Self.sizes + Self.identifiers + ["release", "target"] + Self.hashes)
    ]
    for (values, names) in groups {
      for name in names {
        let key = name == "temporary_bytes" && values["id"] != nil ? "staged_bytes" : name
        guard let label = words[key], !label.isEmpty, let value = values[name] else { return nil }
        lines.append("\(label)   \(value)")
      }
      lines.append("")
    }
    lines.append("\(issuedLabel)   \(issued)")
    lines.append("\(endLabel)   \(issued + 300)")
    return lines.joined(separator: "\n")
  }
}

extension DiagnosticConsent: NativeConsent {}
extension QuantizeConsent: NativeConsent {}

struct ServingConsent {
  fileprivate typealias Fields = [String: Any]
  private let challenge: String
  private let labelsDigest: String
  private let plan: Fields
  private let prompt: String
  private let issued: Int64
  private let expires: Int64
  let hash: String

  static func validPrompt(_ prompt: String) -> Bool {
    guard (1...4096).contains(prompt.utf8.count),
      prompt.unicodeScalars.contains(where: { !$0.properties.isWhitespace })
    else { return false }
    return prompt.unicodeScalars.allSatisfy {
      switch $0.value {
      case 0...31, 127...159, 0x061c, 0x200e, 0x200f, 0x2028...0x202e, 0x2066...0x2069: return false
      default: return true
      }
    }
  }

  static func validVersion(_ version: String) -> Bool {
    DiagnosticConsent.matches(version, "v[0-9]+\\.[0-9]+\\.[0-9]+") &&
      version.dropFirst().split(separator: ".").allSatisfy {
        guard let n = UInt32($0) else { return false }
        return String(n) == $0
      }
  }

  // The pinned Rust writer emits UTF-8. Only quotes and backslashes in the
  // argument strings and prompt need escaping. Count every structural key
  // before trusting Foundation's dictionary, which can collapse duplicates.
  fileprivate static func wireKeys(_ line: Data) -> Int? {
    guard line.count <= 65_535, String(data: line, encoding: .utf8) != nil else { return nil }
    var quoted = false, escaped = false, keys = 0, previous: UInt8 = 0
    for byte in line {
      guard byte >= 32, byte != 127 else { return nil }
      if escaped {
        guard byte == 34 || byte == 92 else { return nil }
        escaped = false
        continue
      }
      if quoted && byte == 92 { escaped = true; continue }
      if byte == 34 { quoted.toggle() }
      if quoted || byte == 32 { continue }
      if byte == 58 { keys += 1 }
      if (byte == 125 || byte == 93) && previous == 44 { return nil }
      previous = byte
    }
    return quoted || escaped ? nil : keys
  }

  private static func validClient(_ route: Fields, image: Fields, model: String, port: UInt64,
                                  context: UInt64) -> Bool {
    let flag = DiagnosticConsent.flag, number = DiagnosticConsent.number
    guard route.count == 8, image.count == 5, number(route["adapter_version"]) == 1,
      flag(route["execution"]) == false, flag(route["proven"]) == false,
      flag(route["context_warning"]) == (context < 64000),
      let args = route["arguments"] as? [String], let env = route["child_environment"] as? [String: String]
    else { return false }
    let origin = "http://127.0.0.1:\(port)"
    switch route["client"] as? String {
    case "codex":
      guard image["version"] as? String == "0.138.0", image["team"] as? String == "2DC432GLL2",
        image["identifier"] as? String == "codex", number(image["bytes"]) == 205539536,
        image["sha256"] as? String == "708f8e554c28bc4bb4a01270cbaea99a5f683e02ebcb0b77511880d3d3a15c5a",
        env.isEmpty, route["credential_variable"] as? String == "RELIQUARY_API_KEY"
      else { return false }
      var expected = ["-m", model, "-c", "model_provider=\"reliquary\"",
                      "-c", "model_providers.reliquary.name=\"Reliquary AI\"",
                      "-c", "model_providers.reliquary.base_url=\"\(origin)/v1/\"",
                      "-c", "model_providers.reliquary.wire_api=\"responses\"",
                      "-c", "model_providers.reliquary.env_key=\"RELIQUARY_API_KEY\"",
                      "--strict-config", "-c", "web_search=disabled"]
      for feature in ["shell_tool", "unified_exec", "multi_agent", "apps", "plugins", "hooks",
                      "plugin_hooks", "browser_use", "computer_use", "image_generation", "tool_suggest",
                      "shell_snapshot", "goals"] {
        expected += ["--disable", feature]
      }
      return args == expected
    case "claude":
      guard image["version"] as? String == "2.1.358", image["team"] as? String == "Q6L2SF6YDW",
        image["identifier"] as? String == "com.anthropic.claude-code", number(image["bytes"]) == 339743312,
        image["sha256"] as? String == "82c0947e258f28cc8531d6d37fb367f06f2731c9bc06368a54038250c34b8d89",
        route["credential_variable"] as? String == "ANTHROPIC_AUTH_TOKEN",
        args == ["--tools", "", "--strict-mcp-config", "--disable-slash-commands", "--setting-sources", ""]
      else { return false }
      return env == [
        "ANTHROPIC_BASE_URL": origin, "ANTHROPIC_API_KEY": "",
        "ANTHROPIC_DEFAULT_OPUS_MODEL": model, "ANTHROPIC_DEFAULT_SONNET_MODEL": model,
        "ANTHROPIC_DEFAULT_HAIKU_MODEL": model, "CLAUDE_CODE_SUBAGENT_MODEL": model,
        "CLAUDE_CODE_MAX_CONTEXT_TOKENS": String(context),
        "CLAUDE_CODE_MAX_OUTPUT_TOKENS": String(min(8192, max(1, context / 2))),
        "CLAUDE_CODE_EFFORT_LEVEL": "unset", "DISABLE_PROMPT_CACHING": "1",
        "CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS": "1", "MAX_THINKING_TOKENS": "0",
        "CLAUDE_CODE_DISABLE_THINKING": "1", "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
        "DISABLE_AUTOUPDATER": "1", "DISABLE_TELEMETRY": "1", "DISABLE_ERROR_REPORTING": "1"
      ]
    default: return false
    }
  }

  static func validate(_ line: Data, now: Int64) -> ServingConsent? {
    guard let count = wireKeys(line),
      let e = try? JSONSerialization.jsonObject(with: line) as? Fields,
      let (consent, expected) = checked(e, now: now), count == expected else { return nil }
    return consent
  }

  fileprivate static func checked(_ e: Fields, now: Int64) -> (ServingConsent, Int)? {
    let number = DiagnosticConsent.number, flag = DiagnosticConsent.flag, matches = DiagnosticConsent.matches
    let digest = "[a-f0-9]{64}"
    guard e.count == 4,
      let challenge = e["challenge"] as? String, matches(challenge, digest),
      let labels = e["labels_sha256"] as? String, matches(labels, digest),
      let prompt = e["prompt"] as? String, validPrompt(prompt),
      let p = e["plan"] as? Fields, p.count == 27, p["action"] as? String == "serve.text-v1",
      number(p["version"]) == 1, p["caller"] as? String == "desktop",
      number(p["turns"]) == 1, number(p["timeout_seconds"]) == 120,
      p["address"] as? String == "127.0.0.1", let port = number(p["port"]), (1...65535).contains(port),
      flag(p["execution"]) == true, flag(p["loopback_only"]) == true,
      ["history", "tools", "record_measurement"].allSatisfy({ flag(p[$0]) == false }),
      number(p["reserve_bytes"]) == 2_147_483_648,
      let workspace = number(p["workspace_budget_bytes"]), workspace > 339743312,
      let profile = number(p["profile_budget_bytes"]), let runtime = p["runtime"] as? Fields,
      DiagnosticConsent.validRuntime(runtime, profile: profile),
      let inputs = p["inputs"] as? Fields, inputs.count == 5,
      let context = number(inputs["context"]), (1...UInt64(UInt32.max)).contains(context),
      let files = number(inputs["weight_files"]), files > 0,
      let bytes = number(inputs["weight_bytes"]), bytes >= files,
      matches(inputs["inputs_sha256"], digest), matches(inputs["template_sha256"], digest),
      matches(p["content_id"], digest),
      ["plan_id", "model_id", "vault_id"].allSatisfy({
        matches(p[$0], "[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}")
      }),
      let hash = p["plan_hash"] as? String, matches(hash, digest),
      let start = number(p["created_at"]), let issued = Int64(exactly: start),
      let end = number(p["expires_at"]), let expires = Int64(exactly: end),
      expires - issued == 1800, issued <= now, now < expires
    else { return nil }
    guard let model = p["model"] as? String, matches(model, "[a-z0-9][a-z0-9._-]{0,63}"),
      !model.hasSuffix("."), !model.hasSuffix("-gguf"),
      !matches(model, "(?:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\\..*)?"),
      let route = p["routing"] as? Fields, let image = p["client_image"] as? Fields,
      validClient(route, image: image, model: model, port: port, context: context),
      let grants = runtime["capabilities"] as? Fields,
      flag(grants[route["client"] as? String == "codex" ? "codex" : "claude_code"]) == true,
      let env = route["child_environment"] as? Fields
    else { return nil }
    let history = (runtime["previous_generation"] as? Fields)?.count ?? 0
    let expected = e.count + p.count + inputs.count + runtime.count + 4 + history
    let consent = ServingConsent(challenge: challenge, labelsDigest: labels, plan: p, prompt: prompt,
                                 issued: issued, expires: expires, hash: hash)
    return (consent, expected + route.count + image.count + env.count)
  }

  func fresh(_ now: Int64) -> Bool { issued <= now && now < expires }

  func approval(typed: String, record: Bool, now: Int64) -> Data? {
    guard !record, fresh(now), typed.utf8.elementsEqual(hash.utf8) else { return nil }
    return Data("{\"challenge\":\"\(challenge)\",\"plan_hash\":\"\(hash)\",\"serve\":true}\n".utf8)
  }

  func labels(_ bytes: Data) -> [String: String]? {
    guard bytes.count <= 65_535,
      SHA256.hash(data: bytes).map({ String(format: "%02x", $0) }).joined() == labelsDigest,
      let words = try? JSONDecoder().decode([String: String].self, from: bytes),
      details(words) != nil else { return nil }
    return words
  }

  func details(_ words: [String: String]) -> String? {
    details(words, includePrompt: true)
  }

  fileprivate func details(_ words: [String: String], includePrompt: Bool) -> String? {
    let required = ["title", "summary", "details", "cancel", "approve", "hash", "type",
                    "prompt", "effects", "arguments", "environment", "warning", "codex", "claude"]
    guard required.allSatisfy({ words[$0]?.isEmpty == false }),
      let route = plan["routing"] as? Fields, let inputs = plan["inputs"] as? Fields,
      let runtime = plan["runtime"] as? Fields, let image = plan["client_image"] as? Fields,
      let program = route["client"] as? String, let client = words[program],
      let version = image["version"] as? String, let arguments = route["arguments"] as? [String],
      let environment = route["child_environment"] as? [String: String],
      let effects = words["effects"], let promptLabel = words["prompt"], let warning = words["warning"],
      let argsLabel = words["arguments"], let envLabel = words["environment"]
    else { return nil }
    var lines = ["\(client)   \(version)"]
    func append(_ values: Fields, _ keys: [String]) -> Bool {
      for key in keys {
        guard let value = values[key], let label = words[key], !label.isEmpty else { return false }
        lines.append("\(label)   \(value)")
      }
      return true
    }
    guard append(plan, ["model", "address", "port"]), append(inputs, ["context"]) else { return nil }
    if includePrompt { lines += ["", promptLabel, prompt, ""] }
    if DiagnosticConsent.flag(route["context_warning"]) == true { lines.append(warning) }
    if includePrompt { lines += [effects, ""] }
    guard append(plan, ["turns", "timeout_seconds", "vault_id", "model_id", "content_id"]),
      append(inputs, ["weight_files", "weight_bytes", "inputs_sha256", "template_sha256"]),
      append(image, ["identifier", "team", "bytes", "sha256"]),
      append(runtime, ["version", "target", "minimum_os", "commit", "signer", "manifest_sha256",
                       "source_manifest_sha256", "server_sha256", "library_count",
                       "required_library_count", "code_bytes", "session_peak_bytes"]),
      append(plan, ["profile_budget_bytes", "workspace_budget_bytes", "reserve_bytes",
                    "plan_id", "created_at", "expires_at"]),
      append(route, ["credential_variable"])
    else { return nil }
    lines += ["", argsLabel]
    lines += arguments.map { $0.isEmpty ? "\"\"" : $0 }
    if !environment.isEmpty {
      lines += ["", envLabel]
      for (name, value) in environment.sorted(by: { $0.key < $1.key }) {
        lines.append("\(name)=\(value)")
      }
    }
    return lines.joined(separator: "\n")
  }
}

struct ServingPairConsent {
  private typealias Fields = [String: Any]
  private let first: ServingConsent
  private let second: ServingConsent
  private let firstModel: String
  private let secondModel: String
  private let challenge: String
  private let prompt: String
  let hash: String

  static func validate(_ line: Data, now: Int64) -> ServingPairConsent? {
    let number = DiagnosticConsent.number
    guard let count = ServingConsent.wireKeys(line),
      var envelope = try? JSONSerialization.jsonObject(with: line) as? Fields,
      let challenge = envelope["challenge"] as? String, let prompt = envelope["prompt"] as? String,
      let pair = envelope["plan"] as? Fields, pair.count == 5,
      pair["action"] as? String == "serve.pair-v1", number(pair["version"]) == 1,
      number(pair["turns"]) == 2, let hash = pair["plan_hash"] as? String,
      let targets = pair["targets"] as? [Fields], targets.count == 2,
      let a = targets.first, let b = targets.last
    else { return nil }
    envelope["plan"] = a
    guard let (first, keysA) = ServingConsent.checked(envelope, now: now) else { return nil }
    envelope["plan"] = b
    guard let (second, keysB) = ServingConsent.checked(envelope, now: now),
      count == keysA + keysB - envelope.count + pair.count,
      let modelA = a["model"] as? String, let modelB = b["model"] as? String, modelA != modelB,
      ["model_id", "content_id", "plan_id", "plan_hash"].allSatisfy({ a[$0] as? String != b[$0] as? String }),
      a["vault_id"] as? String == b["vault_id"] as? String, number(a["port"]) == number(b["port"]),
      let inputsA = a["inputs"] as? Fields, let inputsB = b["inputs"] as? Fields,
      number(inputsA["context"]) == number(inputsB["context"]),
      let routeA = a["routing"] as? Fields, let routeB = b["routing"] as? Fields,
      routeA["client"] as? String == routeB["client"] as? String,
      let runtimeA = a["runtime"] as? Fields, let runtimeB = b["runtime"] as? Fields,
      ["version", "commit", "signer", "manifest_sha256", "source_manifest_sha256", "server_sha256"]
        .allSatisfy({ runtimeA[$0] as? String == runtimeB[$0] as? String })
    else { return nil }
    // Both inputs are validated lowercase hexadecimal hashes. Reconstruct the
    // exact ordered digest computed by the owner, without re-encoding its plans.
    let binding = "[\"offline-client-pair-v1\",[\"\(first.hash)\",\"\(second.hash)\"]]"
    let expected = SHA256.hash(data: Data(binding.utf8)).map { String(format: "%02x", $0) }.joined()
    guard hash.utf8.elementsEqual(expected.utf8) else { return nil }
    return ServingPairConsent(first: first, second: second, firstModel: modelA, secondModel: modelB,
                              challenge: challenge, prompt: prompt, hash: hash)
  }

  func fresh(_ now: Int64) -> Bool { first.fresh(now) && second.fresh(now) }

  func approval(typed: String, record: Bool, now: Int64) -> Data? {
    guard !record, fresh(now), typed.utf8.elementsEqual(hash.utf8) else { return nil }
    return Data("{\"challenge\":\"\(challenge)\",\"plan_hash\":\"\(hash)\",\"serve_pair\":true}\n".utf8)
  }

  func labels(_ bytes: Data) -> [String: String]? {
    guard var words = first.labels(bytes) else { return nil }
    for key in ["title", "summary", "details", "approve", "type", "effects", "hash"] {
      guard let value = words["pair_" + key], !value.isEmpty else { return nil }
      words[key] = value
    }
    return details(words) == nil ? nil : words
  }

  func details(_ words: [String: String]) -> String? {
    guard let one = words["pair_first"], !one.isEmpty, let two = words["pair_second"], !two.isEmpty,
      let promptLabel = words["prompt"], let effects = words["effects"], let hashLabel = words["single_hash"],
      !hashLabel.isEmpty, let a = first.details(words, includePrompt: false),
      let b = second.details(words, includePrompt: false)
    else { return nil }
    let lines = ["\(one)   \(firstModel)", "\(two)   \(secondModel)", "", promptLabel, prompt, "",
                 effects, "", one, a, "\(hashLabel)   \(first.hash)", "",
                 two, b, "\(hashLabel)   \(second.hash)"]
    return lines.joined(separator: "\n")
  }
}

extension ServingConsent: NativeConsent {}
extension ServingPairConsent: NativeConsent {}

struct VaultChatConsent {
  private let challenge: String
  private let labelsDigest: String
  private let plan: [String: Any]
  private let issued: Int64
  private let expires: Int64
  let hash: String

  static func validate(_ line: Data, now: Int64) -> VaultChatConsent? {
    let matches = DiagnosticConsent.matches, number = DiagnosticConsent.number
    let digest = "[a-f0-9]{64}"
    let uuid = "[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}"
    guard ServingConsent.wireKeys(line) == 18,
      let envelope = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
      envelope.count == 3, let challenge = envelope["challenge"] as? String, matches(challenge, digest),
      let labels = envelope["labels_sha256"] as? String, matches(labels, digest),
      let p = envelope["plan"] as? [String: Any], p.count == 15,
      let hash = p["approval"] as? String, matches(hash, digest),
      let model = p["model_id"] as? String, matches(model, uuid),
      let vault = p["vault_id"] as? String, matches(vault, uuid), model != vault,
      let name = p["name"] as? String, (1...256).contains(name.utf8.count),
      name.utf8.first != 32, name.utf8.last != 32,
      name.unicodeScalars.allSatisfy({
        $0.value == 32 || (!$0.properties.isWhitespace && !$0.properties.isDefaultIgnorableCodePoint &&
          !CharacterSet.controlCharacters.contains($0))
      }),
      ["signer", "manifest", "content"].allSatisfy({ matches(p[$0], digest) }),
      p["target"] as? String == "macos-arm64-metal",
      let version = p["version"] as? String, ServingConsent.validVersion(version),
      let context = number(p["context"]), (1...UInt64(UInt32.max)).contains(context),
      let workspace = number(p["workspace_bytes"]), workspace > 0,
      DiagnosticConsent.flag(p["history"]) == false, DiagnosticConsent.flag(p["browser"]) == false,
      let start = number(p["created_at"]), start > 0, let issued = Int64(exactly: start),
      let end = number(p["expires_at"]), let expires = Int64(exactly: end),
      expires - issued == 1800, issued <= now, now < expires
    else { return nil }
    return VaultChatConsent(challenge: challenge, labelsDigest: labels, plan: p, issued: issued,
                            expires: expires, hash: hash)
  }

  func fresh(_ now: Int64) -> Bool { issued <= now && now < expires }

  func approval(typed: String, record: Bool, now: Int64) -> Data? {
    guard !record, fresh(now), typed.utf8.elementsEqual(hash.utf8) else { return nil }
    return Data("{\"challenge\":\"\(challenge)\",\"plan_hash\":\"\(hash)\",\"chat\":true}\n".utf8)
  }

  func labels(_ bytes: Data) -> [String: String]? {
    guard bytes.count <= 65_535,
      SHA256.hash(data: bytes).map({ String(format: "%02x", $0) }).joined() == labelsDigest,
      let words = try? JSONDecoder().decode([String: String].self, from: bytes),
      details(words) != nil else { return nil }
    return words
  }

  func details(_ words: [String: String]) -> String? {
    let required = ["title", "summary", "details", "cancel", "approve", "hash", "type", "effects"]
    guard required.allSatisfy({ words[$0]?.isEmpty == false }), let effects = words["effects"]
    else { return nil }
    var lines = [effects, ""]
    for key in ["name", "context", "version", "target", "workspace_bytes", "vault_id", "model_id",
                "content", "manifest", "signer", "created_at", "expires_at"] {
      guard let value = plan[key], let label = words[key], !label.isEmpty else { return nil }
      lines.append("\(label)   \(value)")
    }
    return lines.joined(separator: "\n")
  }
}

extension VaultChatConsent: NativeConsent {}

// Only the native process reads this short-lived pipe. Its output is never
// part of the library worker's web reply, even on a failed lookup.
struct ReportLocation {
  let id: String
  let state: String
  init?(_ input: [String: String]) {
    guard input.count == 3, input["op"] == "reportlocation",
      let id = input["id"], DiagnosticConsent.matches(id, "[a-f0-9]{64}"),
      let state = input["state"], ["saved", "trashed"].contains(state)
    else { return nil }
    self.id = id
    self.state = state
  }

  var fields: [String: String] { ["id": id, "state": state] }

  func validatedPath(_ data: Data, environment: [String: String]) -> String? {
    guard data.count <= 16384,
      let record = try? JSONSerialization.jsonObject(with: data) as? [String: String],
      record.count == 3, record["id"] == id, record["state"] == state,
      let path = record["path"], path.hasPrefix("/"),
      let home = environment["RELIQUARY_HOME"] ??
        environment["HOME"].map({ $0 + "/Library/Application Support/reliquary-ai" }),
      home.hasPrefix("/"), home != "/",
      !path.unicodeScalars.contains(where: {
        CharacterSet.controlCharacters.contains($0) || CharacterSet.newlines.contains($0)
      }),
      let leaf = path.split(separator: "/").last.map(String.init)
    else { return nil }
    let prefix = state == "saved" ? "comparison-" : ".trash-comparison-"
    let uuid = String(leaf.dropFirst(prefix.count))
    guard leaf.hasPrefix(prefix),
      DiagnosticConsent.matches(uuid, "[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}"),
      path.utf8.elementsEqual(((home.hasSuffix("/") ? home : home + "/") + leaf).utf8)
    else { return nil }
    let binding = Data("[\"comparison-owner-v1\",\"\(uuid)\"]".utf8)
    let token = SHA256.hash(data: binding).map { String(format: "%02x", $0) }.joined()
    guard token == id else { return nil }
    // Refuse aliases or substituted ancestors. Do not resolve the name
    // through Finder to determine what to show.
    var current = ""
    for component in path.dropFirst().split(separator: "/", omittingEmptySubsequences: false) {
      guard !component.isEmpty, component != ".", component != ".." else { return nil }
      current += "/" + component
      var info = stat()
      guard lstat(current, &info) == 0, (info.st_mode & S_IFMT) == S_IFDIR else { return nil }
    }
    return path
  }

  func resolve(_ executable: URL) -> String? {
    guard let data = Self.readLocation(executable, argument: "--report-location", fields: fields)
    else { return nil }
    return validatedPath(data, environment: ProcessInfo.processInfo.environment)
  }

  static func readLocation(_ executable: URL, argument: String, fields: [String: String]) -> Data? {
    let worker = Process(), input = Pipe(), output = Pipe()
    worker.executableURL = executable
    worker.arguments = [argument]
    worker.standardInput = input
    worker.standardOutput = output
    worker.standardError = FileHandle.nullDevice
    do {
      let request = try JSONSerialization.data(withJSONObject: fields)
      try worker.run()
      let timeout = DispatchWorkItem { if worker.isRunning { worker.terminate() } }
      DispatchQueue.global().asyncAfter(deadline: .now() + 30, execute: timeout)
      defer {
        timeout.cancel()
        if worker.isRunning { worker.terminate() }
      }
      try input.fileHandleForWriting.write(contentsOf: request)
      try input.fileHandleForWriting.close()
      var data = Data()
      while let chunk = try output.fileHandleForReading.read(upToCount: 16385 - data.count),
        !chunk.isEmpty
      {
        data.append(chunk)
        guard data.count <= 16384 else { return nil }
      }
      worker.waitUntilExit()
      guard worker.terminationReason == .exit, worker.terminationStatus == 0 else { return nil }
      return data
    } catch { return nil }
  }
}

struct ChatLocation {
  let chat, digest: String

  init?(_ request: [String: String]) {
    guard request.count == 3, request["op"] == "chatlocation",
      let chat = request["chat"],
      DiagnosticConsent.matches(chat, "[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}"),
      let digest = request["digest"], DiagnosticConsent.matches(digest, "[a-f0-9]{64}")
    else { return nil }
    self.chat = chat
    self.digest = digest
  }

  func validatedPath(_ data: Data, binding: String) -> String? {
    let env = ProcessInfo.processInfo.environment
    guard let record = try? JSONSerialization.jsonObject(with: data) as? [String: String],
      record.count == 8, record["binding"] == binding,
      let home = env["RELIQUARY_HOME"] ??
        env["HOME"].map({ $0 + "/Library/Application Support/reliquary-ai" }),
      home.hasPrefix("/"), home != "/", let path = record["path"],
      path.utf8.elementsEqual(((home.hasSuffix("/") ? home : home + "/") + "chat-history/chat-\(chat).json").utf8),
      !path.unicodeScalars.contains(where: {
        CharacterSet.controlCharacters.contains($0) || CharacterSet.newlines.contains($0)
      })
    else { return nil }
    // The worker has exited. Recheck the exact file and private directories
    // on the main queue immediately before requesting Finder selection.
    let components = path.dropFirst().split(separator: "/", omittingEmptySubsequences: false)
    guard components.count >= 3 else { return nil }
    var current = ""
    for (index, component) in components.enumerated() {
      guard !component.isEmpty, component != ".", component != ".." else { return nil }
      current += "/" + component
      var info = stat()
      guard lstat(current, &info) == 0 else { return nil }
      let identity = "\(UInt64(truncatingIfNeeded: info.st_dev)):\(info.st_ino)"
      let depth = components.count - index
      if depth == 1 {
        guard (info.st_mode & S_IFMT) == S_IFREG, info.st_mode & 0o7777 == 0o600,
          info.st_uid == geteuid(), info.st_nlink == 1,
          record["file"] == identity, record["size"] == String(info.st_size),
          record["modified"] == "\(info.st_mtimespec.tv_sec):\(info.st_mtimespec.tv_nsec)",
          record["changed"] == "\(info.st_ctimespec.tv_sec):\(info.st_ctimespec.tv_nsec)"
        else { return nil }
      } else {
        guard (info.st_mode & S_IFMT) == S_IFDIR else { return nil }
        if depth == 2 || depth == 3 {
          guard record[depth == 2 ? "history" : "profile"] == identity,
            info.st_uid == geteuid(), info.st_mode & 0o077 == 0 else { return nil }
        }
      }
    }
    return path
  }
}

// URL resource properties may be cached. Observe a freshly opened regular
// file at each launch boundary, including a transition to offline mode.
struct GalleryWorkerIdentity: Equatable {
  let device: dev_t, inode: ino_t, mode: mode_t, owner: uid_t, group: gid_t, size: off_t
  let changeSeconds: Int, changeNanos: Int, modifiedSeconds: Int, modifiedNanos: Int

  init(_ executable: URL) throws {
    guard executable.isFileURL else { throw CocoaError(.fileReadUnknown) }
    let fd = Darwin.open(executable.path, O_RDONLY | O_CLOEXEC | O_NONBLOCK | O_NOFOLLOW)
    guard fd >= 0 else { throw CocoaError(.fileReadUnknown) }
    defer { Darwin.close(fd) }
    var info = stat()
    guard fstat(fd, &info) == 0, info.st_mode & S_IFMT == S_IFREG else {
      throw CocoaError(.fileReadUnknown)
    }
    device = info.st_dev
    inode = info.st_ino
    mode = info.st_mode
    owner = info.st_uid
    group = info.st_gid
    size = info.st_size
    changeSeconds = info.st_ctimespec.tv_sec
    changeNanos = info.st_ctimespec.tv_nsec
    modifiedSeconds = info.st_mtimespec.tv_sec
    modifiedNanos = info.st_mtimespec.tv_nsec
  }
}

final class Host: NSObject, WKScriptMessageHandlerWithReply, WKNavigationDelegate, NSWindowDelegate,
  NSApplicationDelegate, NSMenuItemValidation
{
  private(set) var process = Process(), input = Pipe(), output = Pipe()
  private var workerIdentity: GalleryWorkerIdentity?
  private var workerStopped = false

  // A macOS resolver can retain channels after HTTPS. Start with new pipes
  // only at a read-only list boundary, never during approval or execution.
  private func replaceSourceWorker() throws {
    let old = process
    guard old.isRunning, let executable = old.executableURL, old.arguments == nil,
      old.environment?["RELIQUARY_OFFLINE"] != "1", let workerIdentity
    else { throw CocoaError(.fileReadUnknown) }
    try input.fileHandleForWriting.close()
    for _ in 0..<200 where old.isRunning { Thread.sleep(forTimeInterval: 0.025) }
    guard !old.isRunning, old.terminationReason == .exit, old.terminationStatus == 0,
      try GalleryWorkerIdentity(executable) == workerIdentity
    else { throw CocoaError(.fileReadUnknown) }
    try output.fileHandleForReading.close()
    let next = Process(), send = Pipe(), receive = Pipe()
    next.executableURL = executable
    next.environment = old.environment ?? ProcessInfo.processInfo.environment
    next.standardInput = send
    next.standardOutput = receive
    try next.run()
    do {
      guard try GalleryWorkerIdentity(executable) == workerIdentity, next.isRunning else {
        throw CocoaError(.fileReadUnknown)
      }
    } catch {
      try? send.fileHandleForWriting.close()
      throw error
    }
    DispatchQueue.main.sync {
      self.process = next
      self.input = send
      self.output = receive
      self.folder = nil
    }
  }
  var busy = false
  private var retiring = false
  var confirmOffline: () -> Bool = { false }
  private var offlineFailure = ""

  @MainActor private var canSwitchOffline: Bool {
    !busy && !retiring && !workerStopped && window?.attachedSheet == nil && process.isRunning
      && process.environment?["RELIQUARY_OFFLINE"] != "1"
  }

  @MainActor func validateMenuItem(_ item: NSMenuItem) -> Bool {
    if item.action == #selector(workOffline(_:)) { return canSwitchOffline }
    return !retiring && item.action != nil
  }

  // Never change a running worker's policy or reuse its renderer, selections,
  // approvals or streams. The application menu is the only entry point.
  @MainActor @objc private func workOffline(_ sender: NSMenuItem) {
    guard canSwitchOffline, confirmOffline(), canSwitchOffline else { return }
    retiring = true
    sender.action = nil
    web.configuration.userContentController.removeScriptMessageHandler(
      forName: "library", contentWorld: .page)
    web.stopLoading()
    web.isHidden = true
    let spinner = NSProgressIndicator()
    spinner.style = .spinning
    spinner.sizeToFit()
    spinner.autoresizingMask = [.minXMargin, .maxXMargin, .minYMargin, .maxYMargin]
    spinner.setFrameOrigin(NSPoint(x: web.bounds.midX - spinner.frame.width / 2,
                                   y: web.bounds.midY - spinner.frame.height / 2))
    let placeholder = NSView(frame: web.bounds)
    placeholder.addSubview(spinner)
    window.contentView = placeholder
    spinner.startAnimation(nil)
    try? input.fileHandleForWriting.close()
    Task { @MainActor in
      for _ in 0..<200 where process.isRunning {
        try? await Task.sleep(nanoseconds: 50_000_000)
      }
      do {
        guard !process.isRunning, process.terminationReason == .exit,
          process.terminationStatus == 0 else { throw CocoaError(.fileReadUnknown) }
        let next = Host()
        guard let workerIdentity else { throw CocoaError(.fileReadUnknown) }
        try next.start(forceOffline: true, expectedWorker: workerIdentity)
        host = next
        NSApp.delegate = next
        window.delegate = nil
        window.isReleasedWhenClosed = false
        window.close()
      } catch {
        let alert = NSAlert()
        alert.messageText = offlineFailure
        alert.runModal()
        NSApp.terminate(nil)
      }
    }
  }
  private var diagnosticActive = false
  private var sizingReview: SizingConsent?
  private var conversionReview: [String: String]?
  private var sizingGeneration = UUID()
  var folder: String?
  private var emergency = EmergencySelection()
  private var kitFolder: String?
  private var enginePick: (fields: [String: String], path: String)?
  private var fetchPick: (fields: [String: String], folder: String, output: String)?
  private var fetchPrompts: (records: String, output: String)?
  private var ollamaPick: (fields: [String: String], folder: String)?
  var confirmReportLocation: (String, String) -> Bool = { _, _ in false }
  var confirmChatLocation: (String) -> Bool = { _ in false }
  var selectChatFile: (String) -> Void = { path in
    NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path, isDirectory: false)])
  }
  var selectReportFolder: (String) -> Void = { path in
    NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path, isDirectory: true)])
  }
  var pickFetch: (String) -> String? = { message in
    let panel = NSOpenPanel()
    panel.message = message
    panel.canChooseFiles = false
    panel.canChooseDirectories = true
    panel.canCreateDirectories = false
    panel.allowsMultipleSelection = false
    panel.resolvesAliases = false
    guard panel.runModal() == .OK, let url = panel.url, url.isFileURL else { return nil }
    return url.path
  }
  var pick: () -> String? = {
    let panel = NSOpenPanel()
    panel.canChooseFiles = false
    panel.canChooseDirectories = true
    panel.canCreateDirectories = false
    return panel.runModal() == .OK ? panel.url?.path : nil
  }
  var pickHelperEvidence: () -> String? = {
    let panel = NSOpenPanel()
    panel.canChooseFiles = false
    panel.canChooseDirectories = true
    panel.canCreateDirectories = false
    panel.resolvesAliases = false
    guard panel.runModal() == .OK, let url = panel.url, url.isFileURL else { return nil }
    return url.path
  }
  var pickPack: () -> String? = {
    let panel = NSOpenPanel()
    panel.canChooseFiles = true
    panel.canChooseDirectories = false
    panel.allowsMultipleSelection = false
    return panel.runModal() == .OK ? panel.url?.path : nil
  }
  var pickEngineRecord: () -> String? = {
    let panel = NSOpenPanel()
    panel.canChooseFiles = true
    panel.canChooseDirectories = false
    panel.canCreateDirectories = false
    panel.allowsMultipleSelection = false
    panel.resolvesAliases = false
    guard panel.runModal() == .OK, let url = panel.url, url.isFileURL else { return nil }
    return url.path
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
  #if RLQ_RECOVERY
  private var recoveryLabels: RecoveryCopy.Labels?
  @MainActor @objc private func copyRecoveryFiles(_ sender: NSMenuItem) {
    if let labels = recoveryLabels { recoveryCopy.present(labels) }
  }
  @MainActor @objc private func verifyRecoveryFiles(_ sender: NSMenuItem) {
    guard let labels = recoveryLabels, window.attachedSheet == nil else { return }
    recoveryCopy.verifySelection(labels, window: window)
  }
  #endif
  func start(forceOffline: Bool = false, expectedWorker: GalleryWorkerIdentity? = nil) throws {
    struct MenuLabels: Decodable {
      let brand, aboutApp, hideApp, quitApp: String
      let workOffline, offline, offlineRestart, offlineRestartNote, offlineRestartFailed: String
      let reportRevealTitle, reportRevealNotice, reportReveal, reportID, cancel: String
      let chatRevealTitle, chatRevealNotice, savedChatID: String
      let reportStates: [String: String]
      let fetchRecordsPrompt, fetchOutputPrompt: String
    }
    let labels = try JSONDecoder().decode(
      MenuLabels.self, from: Data(contentsOf: asset("locales/en/gallery.json")))
    confirmReportLocation = { id, state in
      guard let status = labels.reportStates[state] else { return false }
      let alert = NSAlert()
      alert.messageText = labels.reportRevealTitle
      alert.informativeText = "\(labels.reportRevealNotice)\n\n\(status)\n\(labels.reportID)  \(id)"
      alert.addButton(withTitle: labels.cancel)
      alert.addButton(withTitle: labels.reportReveal)
      return alert.runModal() == .alertSecondButtonReturn
    }
    confirmChatLocation = { id in
      let alert = NSAlert()
      alert.messageText = labels.chatRevealTitle
      alert.informativeText = "\(labels.chatRevealNotice)\n\n\(labels.savedChatID)  \(id)"
      alert.addButton(withTitle: labels.cancel)
      alert.addButton(withTitle: labels.reportReveal)
      return alert.runModal() == .alertSecondButtonReturn
    }
    let brand = labels.brand
    let offline = forceOffline || ProcessInfo.processInfo.environment["RELIQUARY_OFFLINE"] == "1"
    offlineFailure = labels.offlineRestartFailed
    confirmOffline = {
      let alert = NSAlert()
      alert.messageText = labels.offlineRestart
      alert.informativeText = labels.offlineRestartNote
      alert.addButton(withTitle: labels.cancel)
      alert.addButton(withTitle: labels.offline)
      return alert.runModal() == .alertSecondButtonReturn
    }
    fetchPrompts = (labels.fetchRecordsPrompt, labels.fetchOutputPrompt)
    let menuBar = NSMenu()
    let appMenu = NSMenu(title: brand)
    menuBar.addItem(withTitle: brand, action: nil, keyEquivalent: "").submenu = appMenu
    appMenu.addItem(
      withTitle: labels.aboutApp, action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)),
      keyEquivalent: "")
    #if RLQ_RECOVERY
    if bundled {
      let copyLabels = try JSONDecoder().decode(
        RecoveryCopy.Labels.self, from: Data(contentsOf: asset("locales/en/gallery.json")))
      recoveryLabels = copyLabels
      appMenu.addItem(
        withTitle: copyLabels.recoveryCopyMenu, action: #selector(copyRecoveryFiles(_:)),
        keyEquivalent: "").target = self
      appMenu.addItem(
        withTitle: copyLabels.recoveryVerifyMenu, action: #selector(verifyRecoveryFiles(_:)),
        keyEquivalent: "").target = self
    }
    #endif
    appMenu.addItem(.separator())
    let mode = appMenu.addItem(
      withTitle: offline ? labels.offline : labels.workOffline,
      action: offline ? nil : #selector(workOffline(_:)), keyEquivalent: "")
    mode.target = self
    mode.state = offline ? .on : .off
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
    if offline {
      var environment = ProcessInfo.processInfo.environment
      environment["RELIQUARY_OFFLINE"] = "1"
      process.environment = environment
    }
    guard let executable = process.executableURL else { throw CocoaError(.fileReadUnknown) }
    let identity = try GalleryWorkerIdentity(executable)
    guard expectedWorker == nil || expectedWorker == identity else { throw CocoaError(.fileReadUnknown) }
    workerIdentity = identity
    process.standardInput = input
    process.standardOutput = output
    try process.run()
    guard try GalleryWorkerIdentity(executable) == identity else {
      try? input.fileHandleForWriting.close()
      throw CocoaError(.fileReadUnknown)
    }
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
    if offline { window.subtitle = labels.offline }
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
  func windowShouldClose(_ sender: NSWindow) -> Bool { !busy || diagnosticActive }
  func windowWillClose(_ notification: Notification) { NSApp.terminate(nil) }
  func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
    busy && !diagnosticActive ? .terminateCancel : .terminateNow
  }
  func applicationWillTerminate(_ notification: Notification) {
    if diagnosticActive, process.isRunning { kill(process.processIdentifier, SIGUSR1) }
    try? input.fileHandleForWriting.close()
  }

  func userContentController(
    _ controller: WKUserContentController, didReceive message: WKScriptMessage,
    replyHandler: @escaping (Any?, String?) -> Void
  ) {
    // These selections are single-use, even across malformed requests.
    guard !retiring else {
      replyHandler(nil, "CHECK_INCOMPLETE")
      return
    }
    let sizing = sizingReview
    sizingReview = nil
    let conversion = conversionReview
    conversionReview = nil
    let generation = UUID()
    sizingGeneration = generation
    let grant = enginePick
    enginePick = nil
    let fetch = fetchPick
    fetchPick = nil
    let store = ollamaPick
    ollamaPick = nil
    if busy, message.frameInfo.isMainFrame, let stop = message.body as? [String: String],
      stop == ["op": "interrupt"], process.isRunning
    {
      guard kill(process.processIdentifier, SIGUSR1) == 0 else {
        replyHandler(nil, "CHECK_INCOMPLETE")
        return
      }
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
    var pickedPath: String?
    var selectedEngine: [String: String]?
    var selectedGrant: (fields: [String: String], path: String)?
    var selectedFetch: (fields: [String: String], folder: String, output: String)?
    let id = "[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}"
    func valid(_ field: String, _ pattern: String) -> Bool {
      guard let text = request[field], text.utf8.count <= 64 else { return false }
      return text.range(of: "\\A(?:" + pattern + ")\\z", options: .regularExpression) != nil
    }
    guard !workerStopped, process.isRunning else {
      replyHandler(["error": "WORKER_STOPPED"], nil)
      return
    }
    let freshList = op == "list" && request["fresh"] != nil
    if freshList {
      guard request["fresh"] == "1", Set(request.keys).isSubset(of: ["op", "drive", "fresh"]),
        request["drive"] == nil || valid("drive", id),
        process.environment?["RELIQUARY_OFFLINE"] != "1", process.arguments == nil
      else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      request.removeValue(forKey: "fresh")
    }
    let location = ReportLocation(request)
    let chatLocation = ChatLocation(request)
    if (op == "reportlocation" && location == nil) || (op == "chatlocation" && chatLocation == nil) {
      replyHandler(["error": "INVALID_INPUT"], nil)
      return
    }
    let sizingRequest = op == "sizereview" || op == "convertreview" ? request : nil
    if let sizingRequest, SizingConsent.signer(sizingRequest) == nil {
      replyHandler(["error": "INVALID_INPUT"], nil)
      return
    }
    if op == "convertapprove" {
      guard let conversion, conversion == request, process.isRunning else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
    }
    if op == "sizeapprove" {
      guard let sizing, sizing.matches(request), process.isRunning else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      busy = true
      let dialog = SizingDialog(sizing)
      let confirmation = withExtendedLifetime(dialog) { dialog.present() }
      busy = false
      guard let confirmation, sizingGeneration == generation, process.isRunning else {
        replyHandler(["result": false], nil)
        return
      }
      request["confirmation"] = confirmation
    }
    let recoveryPicker = op == "ollamarecover"
    if recoveryPicker {
      guard Set(request.keys) == ["op", "drive", "model", "attempt"],
        valid("drive", id), valid("model", id), valid("attempt", id),
        Set([request["drive"], request["model"], request["attempt"]]).count == 3
      else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
    }
    let lmPicker = op == "lmstudiofolder"
    if lmPicker {
      var fields: Set<String> = ["op", "drive", "model", "mode"]
      if request["context"] != nil { fields.insert("context") }
      guard Set(request.keys) == fields, valid("drive", id), valid("model", id),
        request["model"] != request["drive"], valid("mode", "copy|connected")
      else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
    }
    let shrinkPicker = op == "shrinkfolder" || op == "shrinkmatrix"
    let shrinkOutput = shrinkPicker || op == "shrinkderived"
    if shrinkOutput || op == "shrinkchildren" {
      var fields: Set<String> = ["op", "drive", "model"]
      if shrinkOutput {
        if request["on"] != nil { fields.insert("on") }
        if request["context"] != nil { fields.insert("context") }
      }
      if op == "shrinkmatrix", request["model_sha256"] != nil || request["imatrix_sha256"] != nil {
        guard valid("model_sha256", "[0-9a-fA-F]{64}"), valid("imatrix_sha256", "[0-9a-fA-F]{64}") else {
          replyHandler(["error": "INVALID_INPUT"], nil)
          return
        }
        fields.formUnion(["model_sha256", "imatrix_sha256"])
      }
      if op == "shrinkderived" { fields.insert("child") }
      guard Set(request.keys) == fields, valid("drive", id), valid("model", id),
        op != "shrinkderived" || (valid("child", id) && request["child"] != request["model"])
      else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
    }
    if op == "drillchat" {
      var fields: Set<String> = ["op", "drive", "key"]
      if request["version"] != nil { fields.insert("version") }
      guard Set(request.keys) == fields, valid("drive", id),
        request["version"].map(ServingConsent.validVersion) ?? true,
        let key = request["key"], key.hasPrefix("ed25519:"),
        let bytes = Data(base64Encoded: String(key.dropFirst(8))), bytes.count == 32,
        "ed25519:" + bytes.base64EncodedString() == key
      else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
    }
    if op == "diagnostic" || op == "servetext" || op == "vaultchat" {
      if op == "vaultchat" {
        guard valid("drive", id), valid("model", id), request["drive"] != request["model"],
          let version = request["version"], ServingConsent.validVersion(version)
        else {
          replyHandler(["error": "INVALID_INPUT"], nil)
          return
        }
      }
      // A renderer may only identify a selection for a fresh native review.
      var fields: Set<String> = ["op", "drive", "model", "version", "key", "context", "inputs", "manifest"]
      if op == "servetext" {
        fields.formUnion(["client", "prompt"])
        if request["second"] != nil {
          guard valid("second", id), request["second"] != request["model"],
            request["second"] != request["drive"] else {
              replyHandler(["error": "INVALID_INPUT"], nil)
              return
            }
          fields.insert("second")
        }
        guard valid("drive", id), valid("model", id),
          valid("client", "codex|claude-code"), let prompt = request["prompt"],
          ServingConsent.validPrompt(prompt), let version = request["version"],
          ServingConsent.validVersion(version)
        else {
          replyHandler(["error": "INVALID_INPUT"], nil)
          return
        }
      }
      guard Set(request.keys) == fields,
        let key = request["key"], key.hasPrefix("ed25519:"),
        let bytes = Data(base64Encoded: String(key.dropFirst(8))), bytes.count == 32,
        "ed25519:" + bytes.base64EncodedString() == key,
        let text = request["context"], let value = UInt32(text), value > 0, String(value) == text,
        ["inputs", "manifest"].allSatisfy({ field in
          guard let digest = request[field] else { return false }
          return digest.utf8.count == 64 && digest.utf8.allSatisfy { (48...57).contains($0) || (97...102).contains($0) }
        })
      else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
    }
    let runtimeSigner: String?
    var budgetCancelled = false
    let budgetPicker = op == "runtimeplan" && request["mode"] == "folder"
    let folderAction = [
      "enginefolder": "addengine", "engineexportfolder": "engineexport", "conversionfolder": "addconversion"
    ][op]
    let enginePicker = folderAction != nil || op == "enginerecordpicker" || op == "fetchfolders"
    if enginePicker || ["runtimeplan", "repairengine", "removekit", "removeengine", "cacheengine", "shrinktool"].contains(op) || (op == "runcheck" && request["key"] != nil) {
      var fields: Set<String> = ["op", "drive", "key", "version"]
      if op == "runcheck" {
        fields = ["op", "drive", "model", "key"]
        if request["version"] != nil { fields.insert("version") }
        if request["context"] != nil { fields.insert("context") }
      }
      if op == "shrinktool" {
        fields.formUnion(["model", "target", "tool"])
        if request["on"] != nil { fields.insert("on") }
        if request["context"] != nil { fields.insert("context") }
      }
      if op == "runtimeplan" {
        fields.formUnion(["size", "uses", "priority", "selection", "mode"])
        if request["target"] != nil { fields.insert("target") }
      }
      if op == "enginefolder" { fields.insert("selection") }
      if op == "conversionfolder" { fields.insert("target") }
      if op == "enginerecordpicker" { fields.insert("digest") }
      if op == "fetchfolders" { fields.formUnion(["selection", "resume"]) }
      if op == "removekit" {
        fields = ["op", "drive", "id", "key"]
        guard valid("drive", id), valid("id", "[a-f0-9]{64}") else {
          replyHandler(["error": "INVALID_INPUT"], nil)
          return
        }
      }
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
      runtimeSigner = enginePicker ? nil : fingerprint
      if (enginePicker && op != "enginefolder") || op == "shrinktool" || op == "runtimeplan" {
        guard valid("drive", id),
          let version = request["version"], version.hasPrefix("v"), version.utf8.count <= 33
        else {
          replyHandler(["error": "INVALID_INPUT"], nil)
          return
        }
        let parts = version.dropFirst().split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 3, parts.allSatisfy({ part in
          guard let value = UInt32(part) else { return false }
          return String(value) == part
        }) else {
          replyHandler(["error": "INVALID_INPUT"], nil)
          return
        }
        let runtimeTarget = "macos-arm64-metal|(?:linux|windows)-(?:x64|arm64)-(?:cpu|vulkan|cuda)"
        if op == "runtimeplan" {
          guard valid("mode", "installed|folder"), valid("priority", "models|backups"),
            valid("selection", "standard|extended|" + runtimeTarget),
            valid("size", "[1-9][0-9]{0,3}GB"), let size = request["size"],
            let limit = Int(size.dropLast(2)), limit <= 4096,
            valid("uses", "[a-z,-]+"),
            request["target"] == nil || (valid("target", id) && request["target"] != request["drive"])
          else {
            replyHandler(["error": "INVALID_INPUT"], nil)
            return
          }
          // This picker is a one-use read grant. Never retain it for installation.
          folder = nil
          if budgetPicker {
            busy = true
            let chosen = pick()
            busy = false
            if let chosen, chosen.hasPrefix("/") {
              request["folder"] = chosen
            } else {
              budgetCancelled = true
            }
          }
        }
        if op == "shrinktool" {
          guard valid("model", id), valid("tool", "conversion|quantizer"),
            request["tool"] != "quantizer" || valid("target", runtimeTarget)
          else {
            replyHandler(["error": "INVALID_INPUT"], nil)
            return
          }
        }
        if op == "conversionfolder" || (op == "shrinktool" && request["tool"] == "conversion") {
          // Conversion kits use the portable kit targets, not runtime assets.
          let targets = [
            "aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-pc-windows-msvc",
            "aarch64-unknown-linux-musl", "x86_64-unknown-linux-musl"
          ]
          guard let target = request["target"], targets.contains(target) else {
            replyHandler(["error": "INVALID_INPUT"], nil)
            return
          }
        } else if op == "enginerecordpicker" {
          guard valid("digest", "[a-f0-9]{64}") else {
            replyHandler(["error": "INVALID_INPUT"], nil)
            return
          }
          busy = true
          if let path = pickEngineRecord(), path.hasPrefix("/") {
            request["op"] = "enginerecordrepair"
            selectedGrant = (request, path)
            selectedEngine = ["signer": fingerprint]
          }
          busy = false
        } else if op == "fetchfolders" {
          guard let prompts = fetchPrompts, !prompts.records.isEmpty, !prompts.output.isEmpty,
            prompts.records != prompts.output,
            request["resume"] == "" || valid("resume", "\\.fetch-" + id + "\\.partial"),
            valid("selection", "standard|extended|" + runtimeTarget)
          else {
            replyHandler(["error": "INVALID_INPUT"], nil)
            return
          }
          busy = true
          if let records = pickFetch(prompts.records), records.hasPrefix("/"),
            let output = pickFetch(prompts.output), output.hasPrefix("/")
          {
            request["op"] = "fetchengine"
            selectedFetch = (request, records, output)
            selectedEngine = ["folder": records, "output": output, "signer": fingerprint]
          }
          busy = false
        }
      }
      if let folderAction {
        busy = true
        let path = pick()
        busy = false
        if let path, path.hasPrefix("/") {
          request["op"] = folderAction
          selectedGrant = (request, path)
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
      guard Set(request.keys) == ["op", "drive", "model", "context"],
        valid("drive", id), valid("model", id),
        let text = request["context"], let tokens = UInt32(text), tokens > 0, String(tokens) == text
      else {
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
    case "addengine", "addconversion", "engineexport", "enginerecordrepair":
      guard let grant, request == grant.fields else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      request[op == "enginerecordrepair" ? "file" : "folder"] = grant.path
    case "fetchengine":
      guard let fetch, request == fetch.fields else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      request["folder"] = fetch.folder
      request["output"] = fetch.output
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
    case "inspectsealed", "inspectdonors", "testrecovery", "emergency", "vaultinspect", "vaulttrial":
      guard Set(request.keys) == ["op", "expected"], let expected = request["expected"],
        !["inspectdonors", "testrecovery", "vaultinspect", "vaulttrial"].contains(op) ||
          valid("expected", "[a-f0-9]{64}"),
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
    let cancelledRuntimePlan = budgetCancelled
    let edited = cancelledRuntimePlan || enginePicker || ["kitfolder", "ollamafolder", "emergencyPick", "emergencyRemove", "emergencyReset"].contains(op)
    if edited { request = ["op": "cancel"] }
    let chosenPath = pickedPath
    let chosenEngine = selectedEngine
    let chosenGrant = selectedGrant
    let chosenFetch = selectedFetch
    if op == "openpack" {
      guard request.count == 1, let path = pickPack() else {
        replyHandler(["result": false], nil)
        return
      }
      request["file"] = path
    }
    if op == "helperevidence" {
      let fields: Set<String> = ["op", "drive", "observer", "digest"]
      let keys = Set(request.keys)
      guard keys == fields || keys == fields.union(["key", "version"]) else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      guard let path = pickHelperEvidence() else {
        replyHandler(["result": false], nil)
        return
      }
      request["folder"] = path
    }
    if op == "comparerun" {
      guard Set(request.keys) == ["op", "drive", "review"],
        valid("drive", id), valid("review", id) else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
    }
    if op == "compare" {
      let fields: Set<String> = ["op", "models", "repeat", "blind"]
      let keys = Set(request.keys)
      let runtime = fields.union(["key", "version"])
      if keys == runtime.union(["judge"]) {
        guard valid("judge", id), let judge = request["judge"],
          let models = request["models"], models.utf8.count <= 4096,
          let selected = try? JSONDecoder().decode([String].self, from: Data(models.utf8)),
          !selected.contains(judge) else {
          replyHandler(["error": "INVALID_INPUT"], nil)
          return
        }
      } else if keys != fields && keys != runtime {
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
    // A report destination belongs to this preview alone. Never fall back
    // to a previous selection or to the vault if the picker is cancelled.
    let drillDestination: String?
    if op == "drillexport" {
      folder = nil
      guard request == ["op": op] || request == ["op": op, "external": "true"] else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      if request.removeValue(forKey: "external") != nil {
        busy = true
        let selected = pick()
        busy = false
        guard let selected else {
          replyHandler(["result": false], nil)
          return
        }
        guard selected.hasPrefix("/") else {
          replyHandler(["error": "INVALID_INPUT"], nil)
          return
        }
        request["folder"] = selected
        drillDestination = selected
      } else {
        drillDestination = nil
      }
    } else {
      drillDestination = nil
    }
    if op == "drillsave" {
      guard Set(request.keys) == ["op", "hash"], valid("hash", "[a-f0-9]{64}") else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
    }
    if op == "adopt" {
      // Only the native picker supplies the evidence path. Consume the
      // selection even when the review request is malformed.
      let selected = folder
      folder = nil
      guard let selected, Set(request.keys) == ["op", "drive", "model", "expected"] else {
        replyHandler(nil, "INVALID_INPUT")
        return
      }
      request["folder"] = selected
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
    if op == "askestimates" {
      guard Set(request.keys) == ["op", "id", "drive", "model", "engine", "offset"],
        let offset = request["offset"], let page = UInt(offset),
        String(page) == offset, page.isMultiple(of: 32)
      else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
    }
    if op == "askpreview" {
      guard Set(request.keys) == ["op", "id", "drive", "model", "engine", "prompt", "scope"] else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
    }
    if op == "ollamaask" || op == "lmstudioask" {
      guard Set(request.keys) == ["op", "id", "drive", "model", "prompt", "scope", "confirmation"] else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
    }
    if op == "ollamachat" {
      guard Set(request.keys) == ["op", "id", "drive", "model", "confirmation"] else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
    }
    let isTurn = op == "ollamaturn" || op == "vaultturn"
    if isTurn || op == "vaultend" {
      var fields: Set<String> = ["op", "id", "drive", "model"]
      if isTurn {
        fields.insert("prompt")
        guard let prompt = request["prompt"], prompt.utf8.count <= 8192,
          !prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
          !prompt.unicodeScalars.contains(where: { scalar in
            switch scalar.value {
            case 9, 10: return false
            case 0...31, 127...159, 0x061C, 0x200E, 0x200F, 0x2028...0x202E, 0x2066...0x2069: return true
            default: return false
            }
          })
        else {
          replyHandler(["error": "INVALID_INPUT"], nil)
          return
        }
      }
      guard Set(request.keys) == fields, valid("drive", id), valid("model", id), valid("id", id),
        Set([request["drive"], request["model"], request["id"]]).count == 3 else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
    }
    let turnID = isTurn ? request["id"] : nil
    var payload: [String: Any] = request
    if lmPicker || shrinkOutput || sizingRequest != nil || ["fit", "shrink", "shrinktool", "runcheck", "providercheck", "ollamaimport", "diagnostic", "servetext", "vaultchat"].contains(op), let text = request["context"] {
      guard let tokens = UInt64(text), tokens > 0, String(tokens) == text else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      guard !lmPicker || tokens <= UInt32.max else {
        replyHandler(["error": "INVALID_INPUT"], nil)
        return
      }
      payload["context"] = tokens
    }
    // Use the chosen folder only for this check. Never retain it as a
    // generic selection or send its path back to the renderer.
    if recoveryPicker || lmPicker || shrinkPicker || sizingRequest != nil {
      folder = nil
      busy = true
      let path = pick()
      busy = false
      guard let path, path.hasPrefix("/"), (!recoveryPicker && !lmPicker && sizingRequest == nil) || sizingGeneration == generation else {
        replyHandler(["result": false], nil)
        return
      }
      payload["folder"] = path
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
    diagnosticActive = ["vaultchat", "vaultturn", "vaultend", "diagnostic", "drillchat", "convertapprove", "servetext", "comparerun"].contains(op)
    // The local page can lack WebCrypto. Bind the exact submitted URL without
    // persisting it or accepting a digest supplied by the renderer or worker.
    let sourceDigest: String? = (op == "direct" || op == "alternative")
      ? request["url"].map { url in
        SHA256.hash(data: Data(url.utf8)).map { String(format: "%02x", $0) }.joined()
      } : nil
    let packet = data
    DispatchQueue.global(qos: .userInitiated).async { [self] in
      do {
        if freshList { try replaceSourceWorker() }
        try input.fileHandleForWriting.write(contentsOf: packet)
        var buffer = Data()
        var deltaBytes = 0
        var deltaCount = 0
        // Allow escaped UTF-8 plus framing, but never queue a whole stream.
        let frameLimit = (turnID != nil ? 8 : 64) * 1024 * 1024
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
            if let chatLocation {
              DispatchQueue.main.async {
                guard response.count == 1, let binding = response["result"] as? String,
                  DiagnosticConsent.matches(binding, "[a-f0-9]{64}"),
                  self.sizingGeneration == generation,
                  let executable = self.process.executableURL, self.process.isRunning else {
                  self.busy = false
                  replyHandler(["error": "CHECK_INCOMPLETE"], nil)
                  return
                }
                guard self.confirmChatLocation(chatLocation.chat) else {
                  self.busy = false
                  replyHandler(["result": false], nil)
                  return
                }
                DispatchQueue.global(qos: .userInitiated).async {
                  let data = ReportLocation.readLocation(executable, argument: "--chat-location",
                    fields: ["chat": chatLocation.chat, "digest": chatLocation.digest])
                  DispatchQueue.main.async {
                    defer { self.busy = false }
                    guard self.sizingGeneration == generation, self.process.isRunning, let data,
                      let path = chatLocation.validatedPath(data, binding: binding) else {
                      replyHandler(["error": "CHECK_INCOMPLETE"], nil)
                      return
                    }
                    self.selectChatFile(path)
                    replyHandler(["result": true], nil)
                  }
                }
              }
              return
            }
            if let location {
              DispatchQueue.main.async {
                guard response.count == 1, response["result"] as? [String: String] == location.fields,
                  let executable = self.process.executableURL, self.process.isRunning else {
                  self.busy = false
                  replyHandler(["error": "CHECK_INCOMPLETE"], nil)
                  return
                }
                guard self.confirmReportLocation(location.id, location.state) else {
                  self.busy = false
                  replyHandler(["result": false], nil)
                  return
                }
                DispatchQueue.global(qos: .userInitiated).async {
                  let path = location.resolve(executable)
                  DispatchQueue.main.async {
                    defer { self.busy = false }
                    guard self.sizingGeneration == generation, self.process.isRunning, let path else {
                      replyHandler(["error": "CHECK_INCOMPLETE"], nil)
                      return
                    }
                    self.selectReportFolder(path)
                    replyHandler(["result": true], nil)
                  }
                }
              }
              return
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
              guard turnID == nil else { throw CocoaError(.fileReadCorruptFile) }
              DispatchQueue.main.async {
                self.web.callAsyncJavaScript(
                  "window.progress(event,message)",
                  arguments: ["event": event, "message": response["message"] ?? ""], in: nil,
                  in: .page, completionHandler: nil)
              }
            } else {
              DispatchQueue.main.async {
                self.diagnosticActive = false
                self.busy = false
                if let sizingRequest, response["error"] == nil {
                  guard self.sizingGeneration == generation, response.count == 1,
                    let review = response["result"] as? [String: Any], let status = review["status"] as? String
                  else {
                    replyHandler(["error": "CHECK_INCOMPLETE"], nil)
                    return
                  }
                  if status == "ready" && op == "convertreview" {
                    guard let ticket = QuantizeConsent.ticket(review, request: sizingRequest) else {
                      replyHandler(["error": "CHECK_INCOMPLETE"], nil)
                      return
                    }
                    self.conversionReview = ticket
                  } else if status == "ready" {
                    guard let consent = SizingConsent.ready(review, request: sizingRequest) else {
                      replyHandler(["error": "CHECK_INCOMPLETE"], nil)
                      return
                    }
                    self.sizingReview = consent
                  }
                  replyHandler(response, nil)
                } else if let drillDestination, response["error"] == nil {
                  guard var plan = response["result"] as? [String: Any], plan["destination"] == nil,
                    plan["external"] as? Bool == true else {
                    replyHandler(["error": "CHECK_INCOMPLETE"], nil)
                    return
                  }
                  plan["destination"] = drillDestination
                  replyHandler(["result": plan], nil)
                } else if let sourceDigest, let plan = response["result"], response["error"] == nil {
                  replyHandler(["result": plan, "source_digest": sourceDigest], nil)
                } else if cancelledRuntimePlan && response["error"] == nil {
                  replyHandler(["result": false], nil)
                } else if let runtimeSigner, let plan = response["result"], response["error"] == nil {
                  let kind = op == "runcheck" || op == "shrinktool" ? "check" : "plan"
                  replyHandler(["result": [kind: plan, "signer": runtimeSigner]], nil)
                } else if edited && response["error"] == nil {
                  self.enginePick = chosenGrant
                  self.fetchPick = chosenFetch
                  if let chosenEngine {
                    replyHandler(["result": chosenEngine], nil)
                  } else if enginePicker && op != "enginefolder" {
                    replyHandler(["result": false], nil)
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
      if turnID != nil, process.isRunning {
        kill(process.processIdentifier, SIGUSR1)
        try? output.fileHandleForReading.close()
      }
      try? input.fileHandleForWriting.close()
      DispatchQueue.main.async {
        self.diagnosticActive = false
        self.busy = false
        self.workerStopped = true
        replyHandler(["error": "WORKER_STOPPED"], nil)
      }
    }
  }
}

#if RLQ_COMPARISON
extension ComparisonConsent: NativeConsent {}
extension DiagnosticDialog {
  static func comparison(_ mode: ComparisonConsent.Mode) -> Int32 {
    ComparisonDialog.run(mode, bundled: bundled, labels: asset("locales/en/comparison.json")) {
      consent, parent, words in
      let dialog = DiagnosticDialog(consent, parent: parent)
      guard let reply = dialog.present(words), dialog.valid() else { return nil }
      return reply
    }
  }
}
if CommandLine.arguments.count == 2, let argument = CommandLine.arguments.last,
   let mode = ComparisonConsent.Mode(rawValue: argument) {
  exit(MainActor.assumeIsolated { DiagnosticDialog.comparison(mode) })
}
#endif
// Check the relocated app without creating a window, profile or worker.
if CommandLine.arguments.dropFirst() == ["--check-resources"] {
  guard bundled, (try? document()) != nil else { exit(1) }
  #if RLQ_RECOVERY
  guard recoveryCopy.checkedFiles() != nil,
        let data = try? Data(contentsOf: asset("locales/en/gallery.json")),
        (try? JSONDecoder().decode(RecoveryCopy.Labels.self, from: data)) != nil else { exit(1) }
  #endif
  for name in ["gallery", "diagnostic", "vault-chat", "serving", "comparison", "sizing", "quantize"] {
    guard let data = try? Data(contentsOf: asset("locales/en/\(name).json")),
          let words = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
          !words.isEmpty else { exit(1) }
  }
  exit(0)
}
if CommandLine.arguments.dropFirst() == ["--diagnostic-consent"] {
  exit(MainActor.assumeIsolated { DiagnosticDialog.run() })
}
if CommandLine.arguments.dropFirst() == ["--vault-chat-consent"] {
  exit(MainActor.assumeIsolated { DiagnosticDialog.run(chat: true) })
}
if CommandLine.arguments.dropFirst() == ["--quantize-consent"] {
  exit(MainActor.assumeIsolated { DiagnosticDialog.run(conversion: true) })
}
if CommandLine.arguments.dropFirst() == ["--serving-consent"] {
  exit(MainActor.assumeIsolated { DiagnosticDialog.run(serving: true) })
}
if CommandLine.arguments.dropFirst() == ["--serving-pair-consent"] {
  exit(MainActor.assumeIsolated { DiagnosticDialog.run(pair: true) })
}
if let name = Bundle.main.object(forInfoDictionaryKey: "CFBundleDisplayName") as? String {
  ProcessInfo.processInfo.processName = name
}
let app = NSApplication.shared
var host = Host()
app.delegate = host
app.setActivationPolicy(.regular)
try host.start()
app.run()
