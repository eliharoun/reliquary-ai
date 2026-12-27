"""Link inert files with Clang and rust-lld. Run only the host header reader."""

from pathlib import Path
import subprocess
import tempfile

SOURCE = Path("crates/rlq-engine/src/archive/bundle/conversion/native.rs").resolve()
TARGETS = [
    ("x86_64-pc-windows-msvc", "pkg.pyd"),
    ("aarch64-apple-darwin", "pkg.so"),
    ("x86_64-apple-darwin", "pkg.so"),
    ("x86_64-unknown-linux-musl", "pkg.so"),
    ("aarch64-unknown-linux-musl", "pkg.so"),
]


def test(root):
    def run(*args):
        subprocess.run(args, check=True, cwd=root, timeout=60)

    host = next(
        line[6:]
        for line in subprocess.check_output(["rustc", "-vV"], text=True).splitlines()
        if line.startswith("host: ")
    )
    linker = (
        Path(
            subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()
        )
        / "lib/rustlib"
        / host
        / "bin/rust-lld"
    )
    (root / "empty.c").write_text("int inert(void) { return 0; }\n")
    (root / "probe.rs").write_text(r"""
#![forbid(unsafe_code)]
#[derive(Debug)]
enum Error { Content, Limit }
#[path="native.rs"]
mod native;
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [target, name, file, expected] = args.as_slice() else { panic!("missing test arguments"); };
    let data = std::fs::read(file).expect("read generated image");
    let program = name.starts_with("python/");
    assert!(program || native::named_image(name));
    for chunk in [1, 63, 32768] {
        let mut scan = native::Images::new(target, program.then_some(name.as_str()), false);
        let result = data.chunks(chunk).try_for_each(|bytes|scan.block(name,bytes))
            .and_then(|_|scan.finish());
        assert_eq!(result.is_ok(), expected=="yes", "{target} {file} {chunk}");
    }
}
""")
    (root / "native.rs").write_bytes(SOURCE.read_bytes())
    run("rustc", "--edition=2024", "probe.rs", "-o", "probe")
    for target, name in TARGETS:
        run(
            "clang",
            "--target=" + target,
            *(["-mmacosx-version-min=13.0"] if "darwin" in target else []),
            "-c",
            "-fPIC" if "windows" not in target else "-ffreestanding",
            "empty.c",
            "-o",
            "empty.o",
        )
        interpreter = (
            "python/python.exe" if "windows" in target else "python/bin/python3"
        )
        for path, program in [(name, False), (interpreter, True)]:
            output = target + (".program" if program else ".library")
            if "windows" in target:
                args = (
                    ["/entry:inert", "/subsystem:console"]
                    if program
                    else ["/dll", "/noentry"]
                )
                run(
                    linker,
                    "-flavor",
                    "link",
                    *args,
                    "/nodefaultlib",
                    "/out:" + output,
                    "empty.o",
                )
            elif "darwin" in target:
                arch = "arm64" if target.startswith("aarch64") else "x86_64"
                args = ["-e", "_inert"] if program else ["-bundle"]
                run(
                    linker,
                    "-flavor",
                    "darwin",
                    "-arch",
                    arch,
                    "-platform_version",
                    "macos",
                    "13.0",
                    "13.0",
                    *args,
                    "empty.o",
                    "-o",
                    output,
                )
            else:
                args = ["-e", "inert"] if program else ["-shared"]
                run(linker, "-flavor", "gnu", *args, "empty.o", "-o", output)
            for selected, _ in TARGETS:
                run(
                    root / "probe",
                    selected,
                    path,
                    output,
                    "yes" if selected == target else "no",
                )
    for path, suffix in [("pkg.so", ".library"), ("python/bin/python3", ".program")]:
        files = [t + suffix for t, _ in TARGETS if "darwin" in t]
        run("lipo", "-create", *files, "-output", "universal" + suffix)
        for target, _ in TARGETS:
            run(
                root / "probe",
                target,
                path,
                "universal" + suffix,
                "yes" if "darwin" in target else "no",
            )
    print(
        "Five program and library pairs plus two universal images passed target checks. No target image was loaded."
    )


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        test(Path(folder).resolve())
