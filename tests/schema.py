"""Compare action contracts against their committed schema."""
from pathlib import Path
import subprocess
import sys

path = Path("docs/schema/actions.json")
data = subprocess.check_output(["cargo", "run", "--locked", "--offline", "--quiet",
                               "-p", "rlq-actions", "--example", "schema"]) + b"\n"
if sys.argv[1:] == ["--generate"]:
    path.write_bytes(data)
elif path.read_bytes().replace(b"\r\n", b"\n") != data:
    raise SystemExit("Action schema drift. Review changes before regenerating.")
