import AppKit
import CryptoKit

// This process has no renderer, network client or access to the worker's
// approval handles. Each invocation receives exactly one private envelope.
struct ComparisonConsent {
  enum Mode: String {
    case execute = "--comparison-consent"
    case judge = "--comparison-judge"
    case results = "--comparison-results"
    case save = "--comparison-save"
    var maximum: Int { self == .results ? 48 << 20 : 65_535 }
  }
  typealias Fields = [String: Any]
  let mode: Mode
  let hash: String
  let blind: Bool
  let count: Int
  private let plan: Fields
  private let challenge: String
  private let labelsDigest: String
  private let issued: Int64
  private let expires: Int64
  private let started = ProcessInfo.processInfo.systemUptime

  private static func match(_ s: Any?, _ regex: String) -> Bool {
    guard let text = s as? String, text.utf8.count <= 128 else { return false }
    return text.range(of: "\\A" + regex + "\\z", options: .regularExpression) != nil
  }
  private static let uuid = "[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}"
  private static func digest(_ s: Any?) -> Bool { match(s, "[0-9a-f]{64}") }
  private static func integer(_ value: Any?) -> UInt64? {
    guard let n = value as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID(),
      !CFNumberIsFloatType(n)
    else { return nil }
    return UInt64(n.stringValue)
  }
  private static func bool(_ value: Any?) -> Bool? {
    guard let n = value as? NSNumber, CFGetTypeID(n) == CFBooleanGetTypeID() else { return nil }
    return n.boolValue
  }

  // Reject duplicate object keys before displaying the decoded fields.
  private static func decode(_ data: Data) -> Fields? {
    var quoted = false
    var escaped = false
    var depth = 0
    var keys = 0
    for c in data {
      if c < 32 { return nil }
      if escaped {
        escaped = false
        continue
      }
      if quoted && c == 92 {
        escaped = true
        continue
      }
      if c == 34 {
        quoted.toggle()
        continue
      }
      if quoted { continue }
      if c == 58 { keys += 1 }
      if c == 123 || c == 91 { depth += 1 }
      if c == 125 || c == 93 { depth -= 1 }
      if depth > 16 || depth < 0 || keys > 100_000 { return nil }
    }
    func count(_ value: Any) -> Int {
      if let fields = value as? Fields {
        return fields.values.reduce(fields.count) { $0 + count($1) }
      }
      if let array = value as? [Any] { return array.reduce(0) { $0 + count($1) } }
      return 0
    }
    guard !quoted, depth == 0, let obj = try? JSONSerialization.jsonObject(with: data) as? Fields,
      count(obj) == keys
    else { return nil }
    return obj
  }

  private static func settings(_ v: Any?) -> UInt64? {
    guard let s = v as? Fields, s.count == 3, let temp = s["temperature"] as? NSNumber,
      CFGetTypeID(temp) != CFBooleanGetTypeID(), (0...2).contains(temp.doubleValue),
      integer(s["seed"]) != nil, let tokens = integer(s["max_tokens"]), (1...8192).contains(tokens)
    else { return nil }
    return tokens
  }

  private static func batch(_ p: Fields) -> Bool {
    guard
      match(p["operation_id"], uuid), let version = p["version"] as? String,
      match(version, "v[0-9]+\\.[0-9]+\\.[0-9]+"),
      version.dropFirst().split(separator: ".").allSatisfy({
        UInt32($0).map(String.init) == String($0)
      }),
      digest(p["runtime_digest"]), digest(p["batch_sha256"]),
      let tasks = integer(p["task_count"]), (1...100).contains(tasks),
      bool(p["network"]) == false
    else { return false }
    return true
  }

  private static func judgeSettings(_ value: Any?) -> Bool {
    guard settings(value) == 64, let s = value as? Fields,
      integer(s["seed"]) == 42, let temp = s["temperature"] as? NSNumber
    else { return false }
    return temp.doubleValue == 0
  }

  private static func judge(_ p: Fields) -> Bool {
    guard p.count == 16, p["purpose"] as? String == "ai_judging", batch(p),
      digest(p["model_digest"]), judgeSettings(p["settings"]),
      let bytes = integer(p["batch_bytes"]), bytes > 0, bytes <= 6 << 20,
      bool(p["includes_prompts"]) == true, bool(p["includes_responses"]) == true
    else { return false }
    return true
  }

  private static func execution(_ p: Fields, blind: Bool) -> Bool {
    guard p.count == 24, p["purpose"] as? String == "comparison", batch(p),
      let bytes = integer(p["batch_bytes"]), bytes > 0, bytes <= 2 << 20,
      let ids = p["model_digests"] as? [String], (2...8).contains(ids.count),
      ids.allSatisfy({ digest($0) }), Set(ids).count == ids.count, !blind || ids.sorted() == ids,
      let tasks = integer(p["task_count"]), (1...100).contains(tasks),
      let repetitions = integer(p["repeat"]), (1...10).contains(repetitions),
      let tokens = settings(p["settings"]), let n = integer(p["generations"]),
      n == tasks * repetitions * UInt64(ids.count), integer(p["max_output_tokens"]) == n * tokens,
      integer(p["max_response_bytes"]) == 65536,
      integer(p["max_total_response_bytes"]) == 4_194_304,
      p["destination"] as? String == "memory", bool(p["execution"]) == true,
      bool(p["save_report"]) == false, bool(p["ai_judging"]) == false
    else { return false }
    return true
  }

  private static func save(_ p: Fields, blind: Bool) -> Bool {
    guard p.count == 7, match(p["destination"], "RELIQUARY_HOME/comparison-" + uuid),
      let order = p["ranking"] as? [Any]
    else { return false }
    return order.isEmpty
      || (!blind && (2...8).contains(order.count)
        && order.compactMap(integer).sorted() == Array(1...UInt64(order.count)))
  }

  private static func reportCount(_ p: Fields, blind: Bool) -> Int? {
    let unavailable = p["judge_unavailable"] != nil
    guard p.count == (unavailable ? 4 : 3), !unavailable || bool(p["judge_unavailable"]) == true,
      let doc = p["report"] as? Fields, doc.count == (doc["ai_judging"] == nil ? 4 : 5),
      let name = doc["name"] as? String, (1...256).contains(name.utf8.count),
      settings(doc["settings"]) != nil, let tasks = doc["tasks"] as? [Fields],
      (1...100).contains(tasks.count), let models = doc["models"] as? [Fields],
      (2...8).contains(models.count)
    else { return nil }
    if let value = doc["ai_judging"] {
      guard !unavailable, let verdict = value as? Fields, verdict.count == (blind ? 1 : 4),
        let orders = verdict["rankings"] as? [[Any]], orders.count == tasks.count,
        orders.allSatisfy({ row in
          row.count == models.count
            && row.compactMap(integer).sorted() == Array(1...UInt64(models.count))
        })
      else { return nil }
      if !blind {
        guard let id = verdict["model_digest"] as? String, digest(id),
          digest(verdict["runtime_digest"]), judgeSettings(verdict["settings"]),
          !models.contains(where: { $0["model_digest"] as? String == id })
        else { return nil }
      }
    }
    var total = 0
    for (index, model) in models.enumerated() {
      guard integer(model["slot"]) == UInt64(index + 1), model.count == (blind ? 2 : 4),
        blind || (digest(model["model_digest"]) && digest(model["runtime_digest"])),
        let rows = model["tasks"] as? [Fields], rows.count == tasks.count
      else { return nil }
      for (task, row) in zip(tasks, rows) {
        guard task.count == 3, match(task["id"], "[A-Za-z0-9_-]{1,64}"),
          let prompt = task["prompt"] as? String, (1...8192).contains(prompt.utf8.count),
          let checks = task["checks"] as? [Fields], (1...16).contains(checks.count),
          row.count == 3, row["id"] as? String == task["id"] as? String,
          let runs = row["runs"] as? [Fields], (1...10).contains(runs.count),
          let distinct = integer(row["distinct_responses"]), distinct <= UInt64(runs.count)
        else { return nil }
        for run in runs {
          if run.count == 1, run["error"] is String { continue }
          guard let response = run["response"] as? String, response.utf8.count <= 65536,
            let flags = run["checks"] as? [Any], flags.count == checks.count,
            flags.allSatisfy({ bool($0) != nil }), run.count == (blind ? 2 : 5),
            blind || validMeasurements(run)
          else { return nil }
          total += response.utf8.count
          if total > 4_194_304 { return nil }
        }
      }
    }
    return models.count
  }

  private static func validMeasurements(_ run: Fields) -> Bool {
    guard integer(run["first_visible_ms"]) != nil,
      let rate = run["tokens_per_second"] as? NSNumber,
      CFGetTypeID(rate) != CFBooleanGetTypeID(), rate.doubleValue.isFinite,
      rate.doubleValue >= 0, let peak = run["peak_bytes"]
    else { return false }
    return peak is NSNull || (integer(peak) ?? 0) > 0
  }

  static func validate(_ data: Data, mode: Mode, now: Int64) -> ComparisonConsent? {
    guard now > 0, now < Int64.max - 1800, data.count <= mode.maximum,
      let e = decode(data), e.count == 3, let plan = e["plan"] as? Fields,
      let challenge = e["challenge"] as? String, digest(challenge),
      let labels = e["labels_sha256"] as? String, digest(labels),
      let hash = plan["plan_hash"] as? String, digest(hash),
      let blind = mode == .judge ? false : bool(plan["blind"])
    else { return nil }
    var start = now
    var count = 0
    if mode == .results {
      guard let slots = reportCount(plan, blind: blind) else { return nil }
      count = slots
    } else {
      guard match(plan["vault_id"], uuid), let issued = integer(plan["created_at"]),
        issued <= UInt64(now), UInt64(now) - issued < 1800,
        integer(plan["expires_at"]) == issued + 1800
      else { return nil }
      switch mode {
      case .judge: guard judge(plan) else { return nil }
      case .execute: guard execution(plan, blind: blind) else { return nil }
      case .save: guard save(plan, blind: blind) else { return nil }
      case .results: return nil
      }
      start = Int64(issued)
    }
    return ComparisonConsent(
      mode: mode, hash: hash, blind: blind, count: count, plan: plan,
      challenge: challenge, labelsDigest: labels, issued: start, expires: start + 1800)
  }

  func fresh(_ now: Int64) -> Bool {
    now >= issued && now < expires && ProcessInfo.processInfo.systemUptime - started < 1800
  }

  func labels(_ bytes: Data) -> [String: String]? {
    guard SHA256.hash(data: bytes).map({ String(format: "%02x", $0) }).joined() == labelsDigest,
      var w = try? JSONSerialization.jsonObject(with: bytes) as? [String: String],
      !w.values.contains(where: { $0.isEmpty })
    else { return nil }
    if mode == .save || mode == .judge {
      let prefix = mode == .save ? "save_" : "judge_"
      for key in ["title", "summary", "approve"] { w[key] = w[prefix + key] }
    }
    return w
  }

  func approval(typed: String, record: Bool, now: Int64) -> Data? {
    guard !record, mode != .results, typed.utf8.elementsEqual(hash.utf8), fresh(now) else {
      return nil
    }
    switch mode {
    case .judge: return reply(["judge": true])
    case .save: return reply(["save": true])
    case .execute: return reply(["execute": true])
    case .results: return nil
    }
  }

  func decision(_ rank: String?, now: Int64) -> Data? {
    guard mode == .results, fresh(now) else { return nil }
    var order: [Int] = []
    if let rank {
      guard blind, rank.utf8.count <= 15 else { return nil }
      order = rank.split(separator: " ").compactMap { Int($0) }
      guard order.sorted() == Array(1...count),
        order.map(String.init).joined(separator: " ") == rank
      else { return nil }
    }
    return reply(["ranking": order])
  }

  private func reply(_ effect: Fields) -> Data? {
    var result = effect
    result["challenge"] = challenge
    result["plan_hash"] = hash
    guard var data = try? JSONSerialization.data(withJSONObject: result) else { return nil }
    data.append(10)
    return data
  }

  private func quoted(_ v: Any) -> String? {
    guard
      let data = try? JSONSerialization.data(
        withJSONObject: v,
        options: [.fragmentsAllowed, .sortedKeys, .withoutEscapingSlashes]),
      let raw = String(data: data, encoding: .utf8)
    else { return nil }
    var text = ""
    for c in raw.unicodeScalars {
      switch c.value {
      case 0...31, 127...159, 0x061c, 0x200e, 0x200f, 0x2028...0x202e, 0x2066...0x2069:
        text += String(format: "\\u%04x", c.value)
      default: text.unicodeScalars.append(c)
      }
    }
    return text
  }

  func details(_ w: [String: String]) -> String? {
    var lines = [String]()
    func field(_ key: String, _ value: String) { lines.append((w[key] ?? key) + "   " + value) }
    if mode == .results {
      guard let report = plan["report"] as? Fields, let tasks = report["tasks"] as? [Fields],
        let models = report["models"] as? [Fields]
      else { return nil }
      lines.append(w[blind ? "blind" : "identified"] ?? "")
      if !blind { lines.append(w["peak_scope"] ?? "") }
      let verdict = report["ai_judging"] as? Fields
      if let verdict {
        lines.append(w["advisory"] ?? "")
        if !blind {
          for key in ["model_digest", "runtime_digest"] {
            guard let digest = verdict[key] as? String else { return nil }
            field(key, digest)
          }
          guard let settings = verdict["settings"] as? Fields else { return nil }
          for key in ["temperature", "seed", "max_tokens"] {
            guard let n = settings[key], let text = quoted(n) else { return nil }
            field(key, text)
          }
        }
      } else if plan["judge_unavailable"] != nil {
        lines.append(w["judge_unavailable"] ?? "")
        if blind { lines.append(w["rank_available"] ?? "") }
      }
      for (index, task) in tasks.enumerated() {
        guard let body = quoted(task) else { return nil }
        lines.append("")
        field("task", body)
        if let orders = verdict?["rankings"] as? [[Any]] {
          guard orders.indices.contains(index), let order = quoted(orders[index]) else {
            return nil
          }
          field("suggestion", order)
        }
        for model in models {
          guard let slot = Self.integer(model["slot"]), let rows = model["tasks"] as? [Fields],
            rows.indices.contains(index), let runs = rows[index]["runs"] as? [Fields],
            let distinct = Self.integer(rows[index]["distinct_responses"])
          else { return nil }
          field("slot", String(slot))
          if !blind, let modelID = model["model_digest"] as? String,
            let runtime = model["runtime_digest"] as? String
          {
            field("model_digests", modelID)
            field("runtime_digest", runtime)
          }
          field("distinct", String(distinct))
          for (i, run) in runs.enumerated() {
            guard let text = quoted(run) else { return nil }
            field("run", "\(i+1)   " + text)
          }
        }
      }
    } else {
      let formatter = ISO8601DateFormatter()
      field("vault_id", plan["vault_id"] as? String ?? "")
      field("created_at", formatter.string(from: Date(timeIntervalSince1970: Double(issued))))
      field("expires_at", formatter.string(from: Date(timeIntervalSince1970: Double(expires))))
      if mode == .save {
        lines.append(w[blind ? "anonymous" : "identified"] ?? "")
        field("destination", plan["destination"] as? String ?? "")
        if let rank = plan["ranking"] as? [Any], !rank.isEmpty {
          field("ranking", quoted(rank) ?? "")
        }
      } else {
        lines.append(w["timeout"] ?? "")
        if mode == .judge {
          lines.append(w["judge_scope"] ?? "")
          lines.append(w["advisory"] ?? "")
        } else {
          lines.append(w[blind ? "blind" : "identified"] ?? "")
          if blind { lines.append(w["ordered"] ?? "") }
        }
        guard let settings = plan["settings"] as? Fields else { return nil }
        let keys =
          mode == .judge
          ? [
            "operation_id", "version", "runtime_digest", "model_digest", "batch_sha256",
            "batch_bytes",
            "task_count", "temperature", "seed", "max_tokens",
          ]
          : [
            "operation_id", "version", "runtime_digest", "model_digests", "batch_sha256",
            "batch_bytes",
            "task_count", "repeat", "temperature", "seed", "max_tokens", "generations",
            "max_output_tokens",
            "max_response_bytes", "max_total_response_bytes",
          ]
        for key in keys {
          guard let v = plan[key] ?? settings[key], let value = quoted(v) else { return nil }
          field(key, value)
        }
      }
    }
    return lines.joined(separator: "\n")
  }
}

@MainActor
final class ComparisonDialog: NSObject, NSTextFieldDelegate {
  private let consent: ComparisonConsent
  private let parent: pid_t
  private let alert = NSAlert()
  private let field = NSTextField()

  private init(_ consent: ComparisonConsent, _ parent: pid_t) {
    self.consent = consent
    self.parent = parent
  }

  private static var now: Int64 { Int64(Date().timeIntervalSince1970) }
  private static func poll(_ timeout: Int32) -> Int32 {
    var fd = pollfd(fd: STDIN_FILENO, events: Int16(POLLIN), revents: 0)
    return Darwin.poll(&fd, 1, timeout)
  }
  private func valid() -> Bool {
    getppid() == parent && Self.poll(0) == 0 && consent.fresh(Self.now)
  }
  @objc private func checkOwner() {
    if !valid() { NSApp.abortModal() }
  }
  func controlTextDidChange(_ notification: Notification) {
    alert.buttons.last?.isEnabled = consent.decision(field.stringValue, now: Self.now) != nil
  }
  private func present(_ words: [String: String]) -> Data? {
    guard let body = consent.details(words), valid() else { return nil }
    let label = { (k: String) in words[k] ?? "" }
    alert.messageText = label("results")
    alert.informativeText = label("caution")
    let close = alert.addButton(withTitle: label("close"))
    close.keyEquivalent = "\r"
    alert.addButton(withTitle: label("review")).keyEquivalent = ""
    let width: CGFloat = 620
    let panel = NSView(frame: NSRect(x: 0, y: 0, width: width, height: 390))
    let scroll = NSTextView.scrollableTextView()
    guard let text = scroll.documentView as? NSTextView else { return nil }
    let bottom: CGFloat = consent.blind ? 74 : 0
    scroll.frame = NSRect(x: 0, y: bottom, width: width, height: 390 - bottom)
    scroll.hasVerticalScroller = true
    scroll.borderType = .bezelBorder
    text.isEditable = false
    text.isSelectable = true
    text.isRichText = false
    text.isAutomaticLinkDetectionEnabled = false
    text.isAutomaticDataDetectionEnabled = false
    text.isContinuousSpellCheckingEnabled = false
    text.isGrammarCheckingEnabled = false
    if #available(macOS 15.0, *) { text.writingToolsBehavior = .none }
    text.textContainerInset = NSSize(width: 6, height: 6)
    text.font = .systemFont(ofSize: 13)
    text.string = body
    text.setAccessibilityLabel(label("results"))
    panel.addSubview(scroll)
    if consent.blind {
      let lock = alert.addButton(withTitle: label("lock"))
      lock.keyEquivalent = ""
      lock.isEnabled = false
      let rank = NSTextField(wrappingLabelWithString: label("rank"))
      rank.frame = NSRect(x: 0, y: 32, width: width, height: 40)
      panel.addSubview(rank)
      field.frame = NSRect(x: 0, y: 2, width: width, height: 26)
      field.delegate = self
      field.setAccessibilityLabel(label("rank"))
      panel.addSubview(field)
    }
    alert.accessoryView = panel
    alert.window.defaultButtonCell = close.cell as? NSButtonCell
    alert.window.initialFirstResponder = close
    let timer = Timer(
      timeInterval: 0.15, target: self, selector: #selector(checkOwner), userInfo: nil,
      repeats: true)
    RunLoop.main.add(timer, forMode: .modalPanel)
    let keyboard = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
      if event.keyCode == 53 {
        NSApp.abortModal()
        return nil
      }
      guard event.modifierFlags.intersection(.deviceIndependentFlagsMask) == .command else {
        return event
      }
      switch event.charactersIgnoringModifiers {
      case "c": NSApp.sendAction(#selector(NSText.copy(_:)), to: nil, from: nil)
      case "v": NSApp.sendAction(#selector(NSText.paste(_:)), to: nil, from: nil)
      case "w", "q": NSApp.abortModal()
      default: return event
      }
      return nil
    }
    defer {
      timer.invalidate()
      if let keyboard { NSEvent.removeMonitor(keyboard) }
    }
    NSApp.activate(ignoringOtherApps: true)
    let result = alert.runModal()
    guard valid() else { return nil }
    if result == .alertSecondButtonReturn { return consent.decision(nil, now: Self.now) }
    if result == .alertThirdButtonReturn {
      return consent.decision(field.stringValue, now: Self.now)
    }
    return nil
  }

  static func run(
    _ mode: ComparisonConsent.Mode, bundled: Bool, labels: URL,
    approve: (ComparisonConsent, pid_t, [String: String]) -> Data?
  ) -> Int32 {
    let parent = getppid()
    var info = stat()
    guard bundled, parent > 1, fstat(STDIN_FILENO, &info) == 0, info.st_mode & S_IFMT == S_IFIFO,
      fstat(STDOUT_FILENO, &info) == 0, info.st_mode & S_IFMT == S_IFIFO
    else { return 2 }
    let deadline = DispatchTime.now() + .seconds(10)
    var line = Data()
    var buffer = [UInt8](repeating: 0, count: 65536)
    while true {
      guard getppid() == parent else { return 130 }
      guard DispatchTime.now() < deadline else { return 2 }
      let status = poll(100)
      guard status >= 0 else { return 2 }
      if status == 0 { continue }
      let n = Darwin.read(STDIN_FILENO, &buffer, 65536)
      guard n >= 0 else { return 2 }
      if n == 0 { return 130 }
      let bytes = buffer.prefix(n)
      let end = bytes.firstIndex(of: 10)
      if let end, end != n - 1 { return 130 }
      guard line.count + (end ?? n) <= mode.maximum else { return 2 }
      line.append(contentsOf: bytes.prefix(end ?? n))
      if end != nil { break }
    }
    guard getppid() == parent, poll(0) == 0 else { return 130 }
    guard let consent = ComparisonConsent.validate(line, mode: mode, now: now),
      let words = try? Data(contentsOf: labels), let labels = consent.labels(words)
    else { return 2 }
    let dialog = ComparisonDialog(consent, parent)
    guard dialog.valid() else { return 130 }
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    app.finishLaunching()
    let reply = mode == .results ? dialog.present(labels) : approve(consent, parent, labels)
    guard let reply, dialog.valid() else { return 130 }
    signal(SIGPIPE, SIG_IGN)
    return reply.withUnsafeBytes {
      Darwin.write(STDOUT_FILENO, $0.baseAddress, $0.count) == $0.count ? 0 : 2
    }
  }
}
