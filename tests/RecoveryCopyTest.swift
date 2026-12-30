import AppKit
import CryptoKit

@main
struct RecoveryCopyTest {
  @MainActor
  static func main() throws {
    let root = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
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
  }
}
