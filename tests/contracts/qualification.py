"""Explicit opt-in real model interruption, recovery and disposable cleanup."""
from pathlib import Path
import resource
import shutil
import tempfile
import time
import public_trial
import trial_recovery


if __name__ == "__main__":
    assert __debug__ and shutil.disk_usage("target").free >= 9 << 30
    with tempfile.TemporaryDirectory(dir="target", prefix="qualification-") as tmp:
        base = Path(tmp).resolve()
        public_trial.run(base, "plan")
        start = time.monotonic()
        committed = public_trial.run(base, "interrupt")
        reused = public_trial.run(base, "transfer")
        assert reused == committed
        print("Verified reuse", reused, "elapsed", round(time.monotonic()-start, 2),
              "child maxrss", resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss, flush=True)
        public_trial.run(base, "verify")
        trial_recovery.run(base)
    assert not base.exists()
    print("Disposable trial removed", flush=True)
