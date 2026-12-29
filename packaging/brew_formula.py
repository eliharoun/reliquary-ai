"""Render the private tap formula from independently verified native archive pins."""
import json
from pathlib import Path
import re
import tomllib

ROOT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((ROOT/"Cargo.toml").read_text())["workspace"]["package"]["version"]
TEXT = json.loads((ROOT/"locales/en/homebrew.json").read_text())
TARGETS = {
    "aarch64-apple-darwin": ("macos", "arm"),
    "x86_64-apple-darwin": ("macos", "intel"),
    "aarch64-unknown-linux-musl": ("linux", "arm"),
    "x86_64-unknown-linux-musl": ("linux", "intel"),
}
BINARIES = ("rlq", "reliquary", "rlq-recover")
DOCUMENTS = ("README.md", "LICENSE", "SECURITY.md", "dependencies.json",
             "provenance.json", "source-digests.json", "THIRD-PARTY-NOTICES.txt")


def literal(value):
    if not re.fullmatch(r"[A-Za-z0-9/._: ,+-]+", value):
        raise ValueError("unsafe Ruby literal")
    return json.dumps(value)


def formula(records, *, local_target=None):
    if local_target is None:
        if set(records) != set(TARGETS):
            raise ValueError("all four release targets required")
    elif local_target not in TARGETS or set(records) != {local_target}:
        raise ValueError("expected exactly the rehearsal host")
    urls, pins = set(), set()
    lines = ["class ReliquaryAi < Formula", f'  desc {literal(TEXT["description"])}',
             f"  version {literal(VERSION)}", '  license "Apache-2.0"',
             f'  keg_only {literal(TEXT["reason"])}', ""]
    for target, (system, cpu) in TARGETS.items():
        if target not in records:
            continue
        pair = records[target]
        if not isinstance(pair, (list, tuple)) or len(pair) != 2 or not all(isinstance(v, str) for v in pair):
            raise ValueError("expected archive URL and SHA-256")
        url, digest = pair
        scheme = r"file:///private/tmp" if local_target else r"https://[A-Za-z0-9.-]+"
        if (not re.fullmatch(scheme+r"(?:/[A-Za-z0-9_-][A-Za-z0-9_.+-]*)+\.tar\.gz", url)
                or not re.fullmatch(r"[a-f0-9]{64}", digest) or url in urls or digest in pins):
            raise ValueError("invalid archive reference")
        urls.add(url)
        pins.add(digest)
        lines.extend([f"  on_{system} do", f"    on_{cpu} do", f"      url {literal(url)}",
                      f"      sha256 {literal(digest)}", "    end", "  end", ""])
    lines += ["  def install",
              '    raise unless Hardware::CPU.is_64_bit?',
              '    arch = Hardware::CPU.arm? ? "aarch64" : "x86_64"',
              '    system = OS.mac? ? "apple-darwin" : "unknown-linux-musl"',
              '    files = %w[' + " ".join(BINARIES + DOCUMENTS) + ']',
              '    raise unless files.all? { |file| File.file?(file) && File.lstat(file).nlink == 1 && !File.symlink?(file) }',
              '    record = JSON.parse(File.read("provenance.json"))',
              '    raise unless record.fetch("target") == "#{arch}-#{system}"',
              '    %w[rlq reliquary rlq-recover].each do |name|',
              '      raise unless record.fetch("outputs").fetch(name) == Digest::SHA256.file(name).hexdigest',
              '    end',
              "    libexec.install " + ", ".join(map(literal, BINARIES)),
              "    pkgshare.install " + ", ".join(map(literal, DOCUMENTS)),
              "  end", "", "  def caveats", '    ' + literal(TEXT["instructions"]) +
              ' + "\\n#{opt_libexec}/rlq\\n"', "  end", "", "  test do"]
    lines += ['    %w[rlq reliquary rlq-recover].each do |name|',
              '      output = IO.popen([(libexec/name).to_s, "--version"], &:read)',
              '      raise unless $?.success? && output.strip == "Reliquary AI #{version}"',
              '    end']
    return "\n".join(lines + ["  end", "end", ""])


if __name__ == "__main__":
    import sys

    def unique(items):
        values = dict(items)
        if len(items) != len(values):
            raise ValueError("duplicate target")
        return values

    print(formula(json.load(sys.stdin, object_pairs_hook=unique)), end="")
