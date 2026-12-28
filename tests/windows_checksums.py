"""Native qualification of the exact Windows guide. No installed model files."""
import hashlib
import os
import textwrap
from pathlib import Path
import subprocess
import tempfile

guide = (Path(__file__).resolve().parents[1]/"locales/en/verify-windows.txt").read_text()
_, script = guide.split("BEGIN CHECK\n")
script, tail = script.split("\nEND CHECK")
assert not tail.strip() and "Get-FileHash -Algorithm SHA256 -InputStream $stream" in script
assert "[IO.File]::OpenRead($item.FullName)" in script and "$stream.Dispose()" in script
single = textwrap.dedent("    " + guide.split("\n\n    ",1)[1].split("\n\n",1)[0])
module = r"Import-Module -Name ($PSHOME + '\Modules\Microsoft.PowerShell.Utility\Microsoft.PowerShell.Utility.psd1')"
assert module in single and module in script
assert r"Get-FileHash -Algorithm SHA256 -LiteralPath '.\files\model one.gguf'" in single
assert single.count("REPLACE WITH THE EXPECTED SHA256") == 1
assert "Invoke-Expression" not in script
assert "exit 6" in script and "exit 0" in script
assert script.isascii()


def fixtures(root, invoke):
    files = root/"files"
    folder = files/"space and [brackets]"
    folder.mkdir(parents=True)
    outside = root/"outside"
    outside.write_bytes(b"keep")
    empty = files/"a"
    empty.write_bytes(b"")
    model = folder/"café 模型 $(exit 13).bin"
    model.write_bytes(b"keep")
    sums = root/"SHA256SUMS"

    def entry(file):
        return (hashlib.sha256(file.read_bytes()).hexdigest()+"  "+file.relative_to(root).as_posix()+"\n").encode()
    first, last = entry(empty), entry(model)
    valid = first+last
    for case, content in [
        ("valid", valid), ("empty",b""), ("bom",b"\xef\xbb\xbf"+valid),
        ("unordered", last+first), ("duplicate", first+valid), ("missing", first),
        ("missing-lf",valid[:-1]), ("crlf",valid.replace(b"\n",b"\r\n")),
        ("invalid-utf8",valid.replace(b"caf",b"\xff")), ("bad-hash",b"g"+valid[1:]),
        ("unlisted",last), ("traversal",first+last[:66]+b"files/../outside\n"),
        ("stream",valid[:-1]+b":data\n"), ("extra-space",valid.replace(b"  files/",b"   files/")),
    ]:
        sums.write_bytes(content)
        invoke(case,0 if case=="valid" else 6)
    sums.write_bytes(valid)
    model.write_bytes(b"evil")
    invoke("mismatch",6)
    model.unlink()
    invoke("absent",6)
    model.hardlink_to(outside)
    invoke("hardlink",6)
    model.unlink()
    model.write_bytes(b"keep")
    alias = root/"alias"
    alias.hardlink_to(sums)
    invoke("linked manifest",6)
    alias.unlink()
    assert outside.read_bytes()==b"keep"
    return files


def main():
    if os.name != "nt":
        with tempfile.TemporaryDirectory() as tmp:
            cases=[]
            fixtures(Path(tmp),lambda label,status:cases.append((label,status)))
            assert len(cases)==18
        print("Guide extraction and fixture construction only. Windows execution pending.")
        return
    shell = Path(os.environ["SystemRoot"])/"System32/WindowsPowerShell/v1.0/powershell.exe"
    assert shell.is_file()
    with tempfile.TemporaryDirectory(dir=os.getenv("RUNNER_TEMP")) as tmp:
        root=Path(tmp).resolve()

        # The launching pwsh process can export a different module search
        # path. Start the built-in shell with its own default discovery.
        env = {k:v for k,v in os.environ.items() if k.casefold() != "psmodulepath"}
        def ps(code):
            return subprocess.run([shell,"-NoProfile","-NonInteractive","-Command",code],
                                  cwd=root, env=env, capture_output=True, timeout=30)
        assert ps("if ($PSVersionTable.PSVersion.Major -ne 5 -or $PSVersionTable.PSVersion.Minor -ne 1) {exit 9}").returncode==0

        def diagnosis(code):
            # Output only numeric source positions and ErrorCategory values.
            marker = "[Console]::Error.WriteLine(([string]$_.InvocationInfo.ScriptLineNumber + ',' + [int]$_.CategoryInfo.Category))"
            if "} catch {" in code:
                probe = code.replace("} catch {", "} catch {\n    " + marker)
            else:
                probe = "try {\n" + code + "\n} catch {\n" + marker + "\n}"
            lines = ps(probe).stderr.splitlines()
            parts = lines[0].split(b",") if lines else []
            if len(parts) == 2 and all(v.isdigit() and len(v) <= 5 for v in parts):
                return ("line",int(parts[0]),"category",int(parts[1]))
            return ("no numeric diagnostic",)

        example = root/"files"/"model one.gguf"
        example.parent.mkdir()
        example.write_bytes(b"inert")
        digest = hashlib.sha256(example.read_bytes()).hexdigest()
        check_one = single.replace("REPLACE WITH THE EXPECTED SHA256", digest)
        matched = ps(check_one)
        failures = []
        if matched.returncode != 0:
            failures.append(("single valid", matched.returncode, diagnosis(check_one)))
        example.write_bytes(b"changed")
        mismatched = ps(check_one)
        if mismatched.returncode == 0:
            failures.append(("single mismatch accepted",))
        example.unlink()

        def invoke(label,expected):
            result=ps(script)
            if result.returncode != expected:
                # Locate a failure in the trusted guide, without reporting
                # exception messages, names, manifest data or absolute paths.
                raise AssertionError([*failures, (label, result.returncode, diagnosis(script))])
            if expected:
                assert b"Verification failed while " in result.stderr
                assert b"exit 13" not in result.stderr and b"outside" not in result.stderr
            else:
                assert b"All listed files match" in result.stdout

        files=fixtures(root,invoke)
        (root/"other").mkdir()
        assert ps("New-Item -ItemType Junction -Path files/junction -Target (Resolve-Path other).Path -ErrorAction Stop").returncode==0
        try:
            invoke("junction",6)
        finally:
            (files/"junction").rmdir()
        invoke("restored",0)
        assert not failures, failures
    print("Windows PowerShell 5.1 checksum guide passed")


if __name__=="__main__":
    main()
