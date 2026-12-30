// Publish one locally staged app. Never merge, replace, or clean up a bundle.
import Darwin

private let bundle = "Reliquary AI.app"
private let flags = O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC

private enum Role {
    case ancestor, applications, staging, app

    func accepts(_ info: stat) -> Bool {
        guard info.st_mode & S_IFMT == S_IFDIR else { return false }
        if self == .ancestor { return true }
        guard info.st_uid == geteuid() else { return false }
        let mode = info.st_mode & 0o7777
        if self == .staging { return mode == 0o700 }
        return mode & 0o700 == 0o700 && mode & 0o7022 == 0
    }
}

private struct Held {
    let fd: Int32
    let identity: stat
    let role: Role

    init?(_ fd: Int32, _ role: Role) {
        guard fd >= 0 else { return nil }
        var info = stat()
        guard fstat(fd, &info) == 0, role.accepts(info) else {
            close(fd)
            return nil
        }
        self.fd = fd
        self.identity = info
        self.role = role
    }

    func matches(_ info: stat) -> Bool {
        role.accepts(info) && identity.st_dev == info.st_dev && identity.st_ino == info.st_ino
    }

    func current() -> Bool {
        var info = stat()
        return fstat(fd, &info) == 0 && matches(info)
    }

    func contains(_ name: String, _ child: Held) -> Bool {
        var info = stat()
        return fstatat(fd, name, &info, AT_SYMLINK_NOFOLLOW) == 0 && child.matches(info)
            && child.current()
    }

    func vacant() -> Bool {
        var info = stat()
        return fstatat(fd, bundle, &info, AT_SYMLINK_NOFOLLOW) == -1 && errno == ENOENT
    }
}

private func validStage(_ name: String) -> Bool {
    let prefix = ".rlq-build."
    let suffix = name.utf8.dropFirst(prefix.utf8.count)
    return name.hasPrefix(prefix) && suffix.count == 8 && suffix.allSatisfy {
        (48...57).contains($0) || (65...90).contains($0) || (97...122).contains($0)
    }
}

private func run(_ args: [String]) -> Bool {
    let check = args.count == 2 && args.first == "--check"
    guard check || args.count == 1, let path = args.last, path.utf8.first == 47,
          !path.contains("\u{fffd}"), getuid() == geteuid() else { return false }
    // A slash followed by a combining mark may be one Swift Character.
    // Split on the filesystem separator byte so openat sees one leaf only.
    var parts = path.utf8.dropFirst().split(separator: 47, omittingEmptySubsequences: false)
        .map { String(decoding: $0, as: UTF8.self) }
    guard parts.count <= 128,
          parts.allSatisfy({ !$0.isEmpty && $0 != "." && $0 != ".." }) else { return false }
    var stageName = ""
    if !check {
        guard parts.popLast() == bundle, let name = parts.popLast(), validStage(name) else { return false }
        stageName = name
    }
    guard parts.count >= 2, parts.popLast() == "Applications",
          let root = Held(open("/", flags), .ancestor) else { return false }
    defer { close(root.fd) }
    var edges: [(Held, String, Held)] = []
    defer { for (_, _, child) in edges.reversed() { close(child.fd) } }
    var parent = root
    for component in parts {
        guard let next = Held(openat(parent.fd, component, flags), .ancestor) else { return false }
        edges.append((parent, component, next))
        parent = next
    }
    guard let apps = Held(openat(parent.fd, "Applications", flags), .applications) else { return false }
    edges.append((parent, "Applications", apps))
    func linked() -> Bool {
        root.current() && edges.allSatisfy { $0.0.contains($0.1, $0.2) }
    }
    guard linked(), apps.vacant() else { return false }
    if check { return true }

    guard let stage = Held(openat(apps.fd, stageName, flags), .staging) else { return false }
    edges.append((apps, stageName, stage))
    guard let source = Held(openat(stage.fd, bundle, flags), .app) else { return false }
    defer { close(source.fd) }
    guard linked(), apps.vacant(), stage.contains(bundle, source),
          renameatx_np(stage.fd, bundle, apps.fd, bundle, UInt32(RENAME_EXCL)) == 0 else {
        return false
    }
    // Never retry or undo a completed move on an uncertain postcondition.
    return linked() && stage.vacant() && apps.contains(bundle, source)
}

exit(run(Array(CommandLine.arguments.dropFirst())) ? 0 : 1)
