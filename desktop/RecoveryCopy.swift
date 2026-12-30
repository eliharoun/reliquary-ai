import AppKit
import CryptoKit

// Only fixed resources from the native build can be put on the pasteboard.
// Finder resolves the references later, so users must check the saved copy too.
struct RecoveryCopy {
  struct Labels: Decodable {
    let recoveryCopyMenu, recoveryCopyTitle, recoveryCopyInstructions: String
    let recoveryCopyConfirm, recoveryCopyFailed, cancel: String
  }

  let bundle: URL
  let utilityHash: String
  let guideHash: String

  private func matches(_ url: URL, _ expected: String, executable: Bool) -> Bool {
    let fd = open(url.path, O_RDONLY | O_CLOEXEC | O_NONBLOCK | O_NOFOLLOW_ANY)
    guard fd >= 0 else { return false }
    defer { close(fd) }
    var info = stat()
    guard fstat(fd, &info) == 0, info.st_mode & S_IFMT == S_IFREG,
      info.st_uid == geteuid(), info.st_nlink == 1, info.st_mode & 0o7022 == 0,
      info.st_mode & 0o400 != 0, (info.st_mode & 0o100 != 0) == executable,
      info.st_size > 0, info.st_size <= (executable ? 512 * 1024 * 1024 : 1024 * 1024)
    else { return false }
    let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: false)
    var hash = SHA256()
    var remaining = Int(info.st_size)
    while remaining > 0 {
      guard let chunk = try? handle.read(upToCount: min(remaining, 256 * 1024)),
        !chunk.isEmpty else { return false }
      hash.update(data: chunk)
      remaining -= chunk.count
    }
    var after = stat()
    guard lstat(url.path, &after) == 0, info.st_dev == after.st_dev, info.st_ino == after.st_ino,
      info.st_ctimespec.tv_sec == after.st_ctimespec.tv_sec,
      info.st_ctimespec.tv_nsec == after.st_ctimespec.tv_nsec else { return false }
    return hash.finalize().map { String(format: "%02x", $0) }.joined() == expected
  }

  func checkedFiles() -> [NSURL]? {
    let tool = bundle.appendingPathComponent("Contents/MacOS/rlq-recover")
    let guide = bundle.appendingPathComponent("Contents/Resources/locales/en/recovery.txt")
    guard matches(tool, utilityHash, executable: true), matches(guide, guideHash, executable: false)
    else { return nil }
    return [tool as NSURL, guide as NSURL]
  }

  @MainActor
  func copy(to board: NSPasteboard, confirm: (String) -> Bool, failure: () -> Void) {
    guard checkedFiles() != nil else { return failure() }
    guard confirm(utilityHash) else { return }
    guard let files = checkedFiles() else { return failure() }
    board.prepareForNewContents(with: .currentHostOnly)
    if !board.writeObjects(files) { failure() }
  }

  @MainActor
  func present(_ labels: Labels) {
    copy(to: .general) { digest in
      let alert = NSAlert()
      alert.messageText = labels.recoveryCopyTitle
      alert.informativeText = labels.recoveryCopyInstructions
      let field = NSTextField(labelWithString: digest)
      field.font = .monospacedSystemFont(ofSize: 11, weight: .regular)
      field.isSelectable = true
      field.sizeToFit()
      alert.accessoryView = field
      alert.addButton(withTitle: labels.cancel)
      alert.addButton(withTitle: labels.recoveryCopyConfirm)
      return alert.runModal() == .alertSecondButtonReturn
    } failure: {
      let alert = NSAlert()
      alert.messageText = labels.recoveryCopyFailed
      alert.runModal()
    }
  }
}
