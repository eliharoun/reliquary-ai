import AppKit
import CryptoKit

@main
struct RecoveryCopyTest {
  @MainActor
  static func main() async throws {
    let root = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
    let retained = URL(fileURLWithPath: CommandLine.arguments[2], isDirectory: true)
    let installed = RecoveryCopy(
      bundle: root, utilityHash: CommandLine.arguments[3], guideHash: CommandLine.arguments[4])
    precondition(installed.verifySaved(in: retained))
    let tool = root.appendingPathComponent("Contents/MacOS/rlq-recover")
    let guide = root.appendingPathComponent("Contents/Resources/locales/en/recovery.txt")
    func fixture(_ path: URL, _ text: String, _ mode: mode_t) throws -> String {
      try FileManager.default.createDirectory(
        at: path.deletingLastPathComponent(), withIntermediateDirectories: true)
      let bytes = Data(text.utf8)
      try bytes.write(to: path, options: .withoutOverwriting)
      precondition(chmod(path.path, mode) == 0)
      return SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
    }
    let hash = try fixture(tool, "test utility", 0o700)
    let copy = try RecoveryCopy(
      bundle: root, utilityHash: hash, guideHash: fixture(guide, "read me", 0o600))
    let board = NSPasteboard.withUniqueName()
    defer { board.releaseGlobally() }
    precondition(board.setString("untouched", forType: .string))
    let initial = board.changeCount
    copy.copy(to: board) { digest in
      precondition(digest == hash)
      return false
    } failure: { fatalError("cancel") }
    precondition(board.changeCount == initial)
    var refusals = 0
    copy.copy(to: board) { _ in
      precondition(chmod(guide.path, 0o620) == 0)
      return true
    } failure: { refusals += 1 }
    copy.copy(to: board) { _ in fatalError("unexpected confirmation") } failure: { refusals += 1 }
    precondition(refusals == 2 && board.changeCount == initial)
    precondition(board.string(forType: .string) == "untouched")
    precondition(chmod(guide.path, 0o600) == 0)
    copy.copy(to: board) { $0 == hash } failure: { fatalError("copy") }
    let urls = board.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true])
    precondition(urls as? [URL] == [tool, guide])
    let copied = board.changeCount
    let fm = FileManager.default
    let scratch = root.appendingPathComponent("Separate storage", isDirectory: true)
    let folder = scratch.appendingPathComponent("Recovery", isDirectory: true)
    try fm.createDirectory(at: folder, withIntermediateDirectories: true)
    let savedTool = folder.appendingPathComponent(tool.lastPathComponent)
    let savedGuide = folder.appendingPathComponent(guide.lastPathComponent)
    try fm.copyItem(at: tool, to: savedTool)
    try fm.copyItem(at: guide, to: savedGuide)

    // Never follow a fixture link or read a pipe. Ignore access timestamps.
    func snapshot(_ path: URL) throws -> [String] {
      var info = stat()
      precondition(lstat(path.path, &info) == 0)
      let change = info.st_ctimespec
      var rows = [path.path, "\(info.st_ino) \(info.st_mode) \(info.st_nlink)",
                  "\(change.tv_sec) \(change.tv_nsec)"]
      switch info.st_mode & S_IFMT {
      case S_IFDIR:
        for name in try fm.contentsOfDirectory(atPath: path.path).sorted() {
          rows += try snapshot(path.appendingPathComponent(name, isDirectory: false))
        }
      case S_IFREG:
        rows.append(try Data(contentsOf: path).base64EncodedString())
      case S_IFLNK:
        rows.append(try fm.destinationOfSymbolicLink(atPath: path.path))
      default:
        break
      }
      return rows
    }
    func check(_ expected: Bool, in selected: URL) throws {
      let before = try snapshot(scratch)
      let accepted = copy.verifySaved(in: selected)
      let after = try snapshot(scratch)
      precondition(accepted == expected && before == after && board.changeCount == copied)
    }

    try check(true, in: folder)
    let cancelled = await Task.detached {
      withUnsafeCurrentTask { $0?.cancel() }
      return copy.verifySaved(in: folder)
    }.value
    precondition(!cancelled)
    try check(true, in: folder)
    let alias = scratch.appendingPathComponent("Linked folder", isDirectory: false)
    try fm.createSymbolicLink(at: alias, withDestinationURL: folder)
    try check(false, in: alias)
    try fm.removeItem(at: alias)
    for path in [savedTool, savedGuide] {
      let mode: mode_t = path == savedTool ? 0o700 : 0o600
      let original = try Data(contentsOf: path)
      let changed = Data(repeating: 0x78, count: original.count)
      precondition(changed != original)
      try changed.write(to: path)
      precondition(chmod(path.path, mode) == 0)
      try check(false, in: folder)
      try original.write(to: path)
      var invalidModes = [mode | 0o020, mode | 0o002, mode ^ 0o100]
      if path == savedGuide { invalidModes += [0o610, 0o601] }
      for bad in invalidModes {
        precondition(chmod(path.path, bad) == 0)
        try check(false, in: folder)
      }
      precondition(chmod(path.path, mode) == 0)
      let backup = scratch.appendingPathComponent("Original")
      try fm.moveItem(at: path, to: backup)
      try check(false, in: folder)
      try fm.linkItem(at: backup, to: path)
      try check(false, in: folder)
      try fm.removeItem(at: path)
      try fm.createSymbolicLink(at: path, withDestinationURL: backup)
      try check(false, in: folder)
      try fm.removeItem(at: path)
      precondition(mkfifo(path.path, 0o600) == 0)
      try check(false, in: folder)
      try fm.removeItem(at: path)
      try fm.moveItem(at: backup, to: path)
      try check(true, in: folder)
    }
    try fm.removeItem(at: scratch)
  }
}
