import AppKit
import CryptoKit

// Only fixed resources from the native build can be put on the pasteboard.
// Finder resolves the references later, so users must check the saved copy too.
struct RecoveryCopy {
  struct Labels: Decodable {
    let recoveryCopyMenu, recoveryCopyTitle, recoveryCopyInstructions: String
    let recoveryVerifyMenu, recoveryVerifyPrompt, recoveryVerifying: String
    let recoveryVerified, recoveryVerifiedDetail, recoveryVerifyFailed, recoveryVerifyAdvice: String
    let recoveryCopyConfirm, recoveryCopyFailed, cancel: String
  }

  let bundle: URL
  let utilityHash: String
  let guideHash: String

  private struct Source {
    let url: URL
    let handle: FileHandle
    let identity: stat

    init?(_ url: URL, executable: Bool) {
      let parent = open(url.deletingLastPathComponent().path,
                        O_RDONLY | O_DIRECTORY | O_CLOEXEC | O_NOFOLLOW_ANY)
      guard parent >= 0 else { return nil }
      defer { close(parent) }
      var info = stat()
      let leaf = url.lastPathComponent
      guard fstatat(parent, leaf, &info, AT_SYMLINK_NOFOLLOW) == 0,
        info.st_mode & S_IFMT == S_IFREG, info.st_uid == geteuid(), info.st_nlink == 1,
        info.st_mode & 0o7022 == 0, info.st_mode & 0o400 != 0,
        (executable ? info.st_mode & 0o100 != 0 : info.st_mode & 0o111 == 0),
        info.st_size > 0, info.st_size <= (executable ? 512 * 1024 * 1024 : 1024 * 1024)
      else { return nil }
      let fd = openat(parent, leaf, O_RDONLY | O_CLOEXEC | O_NONBLOCK | O_NOFOLLOW)
      guard fd >= 0 else { return nil }
      self.url = url
      self.handle = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
      self.identity = info
      guard unchanged(fd) else { return nil }
    }

    private func unchanged(_ fd: Int32) -> Bool {
      var now = stat()
      return fstat(fd, &now) == 0 && identity.st_dev == now.st_dev && identity.st_ino == now.st_ino
        && identity.st_mode == now.st_mode && identity.st_nlink == now.st_nlink
        && identity.st_uid == now.st_uid && identity.st_size == now.st_size
        && identity.st_ctimespec.tv_sec == now.st_ctimespec.tv_sec
        && identity.st_ctimespec.tv_nsec == now.st_ctimespec.tv_nsec
        && identity.st_mtimespec.tv_sec == now.st_mtimespec.tv_sec
        && identity.st_mtimespec.tv_nsec == now.st_mtimespec.tv_nsec
    }

    func current() -> Bool {
      let fd = open(url.path, O_RDONLY | O_CLOEXEC | O_NONBLOCK | O_NOFOLLOW_ANY)
      guard fd >= 0 else { return false }
      defer { close(fd) }
      return unchanged(handle.fileDescriptor) && unchanged(fd)
    }

    func matches(_ expected: String) -> Bool {
      var hash = SHA256()
      var remaining = Int(identity.st_size)
      while remaining > 0 {
        guard !Task.isCancelled,
          let chunk = try? handle.read(upToCount: min(remaining, 256 * 1024)),
          !chunk.isEmpty else { return false }
        hash.update(data: chunk)
        remaining -= chunk.count
      }
      return hash.finalize().map { String(format: "%02x", $0) }.joined() == expected
    }
  }

  // Hold both files across hashing and recheck the names before reporting success.
  private func matches(tool: URL, guide: URL) -> Bool {
    guard let utility = Source(tool, executable: true),
      let instructions = Source(guide, executable: false) else { return false }
    return utility.matches(utilityHash) && instructions.matches(guideHash)
      && utility.current() && instructions.current()
  }

  func checkedFiles() -> [NSURL]? {
    let tool = bundle.appendingPathComponent("Contents/MacOS/rlq-recover", isDirectory: false)
    let guide = bundle.appendingPathComponent("Contents/Resources/locales/en/recovery.txt", isDirectory: false)
    guard matches(tool: tool, guide: guide) else { return nil }
    return [tool as NSURL, guide as NSURL]
  }

  func verifySaved(in folder: URL) -> Bool {
    guard folder.isFileURL, folder.path.hasPrefix("/") else { return false }
    return matches(
      tool: folder.appendingPathComponent("rlq-recover", isDirectory: false),
      guide: folder.appendingPathComponent("recovery.txt", isDirectory: false))
  }

  @MainActor
  func verifySelection(_ labels: Labels, window: NSWindow) {
    let panel = NSOpenPanel()
    panel.message = labels.recoveryVerifyPrompt
    panel.canChooseFiles = false
    panel.canChooseDirectories = true
    panel.canCreateDirectories = false
    panel.resolvesAliases = false
    panel.allowsMultipleSelection = false
    guard panel.runModal() == .OK, let folder = panel.url else { return }
    let progress = NSAlert()
    progress.messageText = labels.recoveryVerifying
    progress.addButton(withTitle: labels.cancel)
    let check = Task.detached(priority: .userInitiated) { verifySaved(in: folder) }
    progress.beginSheetModal(for: window) { _ in check.cancel() }
    Task { @MainActor in
      let matches = await check.value
      guard window.attachedSheet === progress.window, !check.isCancelled else { return }
      window.endSheet(progress.window)
      let result = NSAlert()
      result.messageText = matches ? labels.recoveryVerified : labels.recoveryVerifyFailed
      result.informativeText = matches ? labels.recoveryVerifiedDetail : labels.recoveryVerifyAdvice
      await result.beginSheetModal(for: window)
    }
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
