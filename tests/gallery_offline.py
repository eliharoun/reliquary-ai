"""Drive the native offline menu against an isolated profile and the real worker."""
from pathlib import Path
import subprocess
import tempfile

driver = r"""
@MainActor
func offlineTrial() async throws {
  func ready(_ current: Host) async throws {
    for _ in 0..<400 {
      if !current.busy, !current.web.isLoading,
        (try? await current.web.evaluateJavaScript("!!document.querySelector('.brand')")) as? Bool == true
      { return }
      try await Task.sleep(nanoseconds: 50_000_000)
    }
    exit(40)
  }
  func message(_ fields: [String: String]) async throws -> [String: Any] {
    let response = try await host.web.callAsyncJavaScript(
      "return await window.webkit.messageHandlers.library.postMessage(fields)",
      arguments: ["fields":fields], in: nil, contentWorld: .page)
    guard let value = response as? [String: Any] else { exit(41) }
    return value
  }
  let previous = host
  try await ready(previous)
  let first = try await message(["op":"list"])["result"] as? [String:Any]
  let inherited = ProcessInfo.processInfo.environment["RELIQUARY_OFFLINE"] == "1"
  guard first?["offline"] as? Bool == inherited else { exit(42) }
  if !inherited {
    guard let menu = NSApp.mainMenu?.items.first?.submenu,
      let item = menu.item(withTitle: "Work Offline…") else { exit(43) }
    let index = menu.index(of: item)
    var approvals = 0
    previous.confirmOffline = { approvals += 1; return approvals == 2 }
    previous.busy = true
    guard !previous.validateMenuItem(item) else { exit(53) }
    menu.performActionForItem(at: index)
    previous.busy = false
    guard approvals == 0, previous.validateMenuItem(item) else { exit(44) }
    menu.performActionForItem(at: index)
    guard approvals == 1, previous.process.isRunning, host === previous else { exit(45) }
    previous.folder = CommandLine.arguments[1]
    let plan = try await message(["op":"create", "name":"Discarded"])["result"] as? [String:Any]
    guard let hash = plan?["plan_hash"] as? String else { exit(46) }
    menu.performActionForItem(at: index)
    for _ in 0..<400 where host === previous {
      try await Task.sleep(nanoseconds: 50_000_000)
    }
    guard host !== previous, !previous.process.isRunning, previous.process.terminationStatus == 0,
      !previous.window.isVisible, approvals == 2, host.web !== previous.web,
      host.process.processIdentifier != previous.process.processIdentifier else { exit(47) }
    try await ready(host)
    guard host.folder == nil else { exit(48) }
    let stale = try await message(["op":"approve", "hash":hash])
    guard stale["error"] as? String == "PLAN_USED" else { exit(49) }
  }
  let menu = NSApp.mainMenu?.items.first?.submenu
  guard menu?.item(withTitle: "Work Offline…") == nil,
    let item = menu?.item(withTitle: "Offline mode"), item.state == .on, item.action == nil,
    host.window.subtitle == "Offline mode", host.process.environment?["RELIQUARY_OFFLINE"] == "1"
    else { exit(50) }
  let state = try await message(["op":"list"])["result"] as? [String:Any]
  guard state?["offline"] as? Bool == true else { exit(51) }
  try host.input.fileHandleForWriting.close()
  host.process.waitUntilExit()
  exit(host.process.terminationStatus)
}
Task { @MainActor in
  do { try await offlineTrial() } catch { print(error); exit(52) }
}
"""

with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    src = Path("desktop/Host.swift").read_text()
    assert src.count("app.run()") == 1
    swift = root / "main.swift"
    swift.write_text(src.replace("app.run()", driver + "\napp.run()"))
    program = root / "preview"
    subprocess.run(["swiftc", "-module-cache-path", "target/swift-cache", swift,
                    "-o", program], check=True, timeout=180)
    for mode in ("0", "1"):
        home = root / mode
        home.mkdir(mode=0o700)
        env = dict(HOME=str(home), RELIQUARY_HOME=str(home/"profile"),
                   RELIQUARY_LANGUAGE="en", RELIQUARY_OFFLINE=mode, PATH="/usr/bin:/bin")
        subprocess.run([program, home], env=env, check=True, timeout=60)
        assert not (home / "Discarded").exists()
print("Native offline transition, cancellation, pending review retirement and inherited offline passed")
