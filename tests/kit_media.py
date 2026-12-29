"""Offline distribution fixture. No persistent secret or release signer."""
import base64
import hashlib
import io
import json
from pathlib import Path
import subprocess
import tarfile
import tempfile

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey


def sign(media, target):
    archive = media/"kit.tar.gz"
    key = Ed25519PrivateKey.generate()
    public = "ed25519:" + base64.b64encode(key.public_key().public_bytes_raw()).decode()
    with archive.open("rb") as stream:
        digest = hashlib.file_digest(stream,"sha256").hexdigest()
    raw = json.dumps(dict(version=1, targets=[target], size=archive.stat().st_size,
                          sha256=digest), sort_keys=True).encode()
    (media/"kit.json").write_bytes(raw)
    (media/"kit.sig").write_bytes(base64.b64encode(key.sign(b"Reliquary-ai recovery kit v1\n"+raw)))
    return public


def command(binary,vault,env):
    def invoke(*args,status=0):
        r=subprocess.run([binary,"--vault",vault,"--json",*args],env=env,
                         capture_output=True,timeout=90)
        result=json.loads(r.stdout)
        assert r.returncode==status,(r.returncode,result.get("error"))
        return result.get("data")

    return invoke


def check_guide(vault):
    guide = vault/"recovery"/"VERIFY-WINDOWS.txt"
    assert "recovery/VERIFY-WINDOWS.txt" in (vault/"START-HERE.txt").read_text()
    expected = Path(__file__).resolve().parents[1]/"locales/en/verify-windows.txt"
    assert guide.read_bytes() == expected.read_bytes()
    assert not guide.is_symlink() and not guide.stat().st_mode & 0o111


def exercise(binary, media, key, root, target):
    vault=root/"vault"
    env=dict(RELIQUARY_OFFLINE="1", HOME=str(root), RELIQUARY_HOME=str(root/"state"))

    invoke=command(binary,vault,env)
    flags=["--kit",media,"--kit-key",key]
    create=["vault","create",*flags]
    invoke(*create,"--dry-run",status=0)
    invoke(*create[:-1],"ed25519:"+base64.b64encode(bytes(32)).decode(),"--yes",status=4)
    plan=invoke(*create,"--dry-run")
    assert plan["kit"]["targets"]==[target] and len(plan["kit"]["missing"])==4
    assert plan["kit"]["bytes"]==sum(f.stat().st_size for f in media.iterdir())
    assert plan["peak_bytes"]>plan["kit"]["bytes"]
    assert not vault.exists() and not (root/"state").exists()
    preview=root/"plan"
    preview.write_text(json.dumps(plan))
    run=["--apply-plan",preview,"--yes"]
    invoke(*run,"vault","create",status=4)
    old=(media/"kit.json").read_bytes()
    (media/"kit.json").write_bytes(old+b" ")
    invoke(*run,*create,status=4)
    (media/"kit.json").write_bytes(old)
    assert not vault.exists()
    invoke(*run,*create)
    check_guide(vault)
    installed,=(vault/"recovery").glob("kit-*")
    assert {p.name for p in installed.iterdir()}=={"kit.json","kit.sig","kit.tar.gz"}
    assert not (installed/"kit.tar.gz").stat().st_mode & 0o111
    for path in installed.iterdir():
        with path.open("rb") as copy, (media/path.name).open("rb") as original:
            assert hashlib.file_digest(copy,"sha256").digest()==hashlib.file_digest(original,"sha256").digest()
    return invoke


def add_to_existing(binary,media,key,root):
    vault=root/"existing"
    env=dict(RELIQUARY_OFFLINE="1", HOME=str(root), RELIQUARY_HOME=str(root/"state"))
    flags=["--kit",media,"--kit-key",key]
    preview=root/"add-plan"
    run=["--apply-plan",preview,"--yes"]
    installed,=(root/"vault"/"recovery").glob("kit-*")
    invoke=command(binary,vault,env)
    invoke("vault","create","--yes")
    check_guide(vault)
    add=["vault","add-kit",*flags]
    recovery=vault/"recovery"
    invoke(*add,"--dry-run")
    invoke("vault","add-kit","--yes",status=2)
    invoke(*add[:-1],"ed25519:"+base64.b64encode(bytes(32)).decode(),"--yes",status=4)
    slots=[recovery/f"kit-{i:064x}" for i in range(256)]
    for slot in slots:
        slot.mkdir()
    invoke(*add,"--dry-run",status=4)
    slots.pop().rmdir()
    plan=invoke(*add,"--dry-run")
    assert not plan["kit"]["present"] and plan["trust_change"]
    plain=subprocess.run([binary,"--vault",vault,"--plain",*add,"--dry-run"],env=env,
                         capture_output=True,timeout=30,check=True)
    assert plan["kit"]["id"].encode() in plain.stdout
    assert not (recovery/installed.name).exists()
    preview.write_text(json.dumps(plan))
    invoke(*run,*add)
    member=recovery/installed.name/"kit.tar.gz"
    assert member.read_bytes()==(media/"kit.tar.gz").read_bytes()
    invoke(*run,*add,status=4)
    before=member.stat()
    assert invoke(*add,"--dry-run")["kit"]["present"]
    invoke(*add,"--yes")
    after=member.stat()
    assert (after.st_ino,after.st_ctime_ns)==(before.st_ino,before.st_ctime_ns)
    old_home=env["RELIQUARY_HOME"]
    env["RELIQUARY_HOME"]=str(root/"kit-only")
    invoke(*add,"--yes")
    assert not invoke("vault","list")["drives"]
    env["RELIQUARY_HOME"]=old_home
    member.write_bytes(b"changed")
    invoke(*add,"--yes",status=4)
    assert member.read_bytes()==b"changed"


def inspect_installed(root,binary,key,target):
    vault=root/"vault"
    media=root/"media"
    disconnected=root/"disconnected"
    media.rename(disconnected)
    stored,=(vault/"recovery").glob("kit-*")
    expected=hashlib.sha256((stored/"kit.json").read_bytes()).hexdigest()
    archive=stored/"kit.tar.gz"
    initial=archive.read_bytes()
    def snapshot():
        return {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    def inspect(*args,code=0,plain=False):
        before=snapshot()
        command=binary.with_name("reliquary") if plain else binary
        result=subprocess.run([command,"--offline","--vault",vault,"--plain" if plain else "--json","vault","kits",*args],
            capture_output=True,timeout=30,env=dict(RELIQUARY_HOME=str(root/"fresh"),HOME=str(root)))
        assert before==snapshot() and not (root/"fresh").exists()
        assert result.returncode==code,(result.returncode,result.stdout[:250],result.stderr[:100])
        assert key.encode() not in result.stdout+result.stderr
        assert str(root).encode() not in result.stdout+result.stderr
        if plain:
            return result.stdout+result.stderr
        doc=json.loads(result.stdout)
        assert doc["action"]=="vault.kits" and doc["ok"]==(code==0)
        return doc.get("data")
    assert inspect()["recovery_kits"]==[{"id":expected,"verified":False}]
    assert b"unverified" in inspect(plain=True).lower()
    verify=["--verify-key",key]
    proof,=inspect(*verify)["recovery_kits"]
    assert proof["id"]==expected and proof["verified"] and proof["targets"]==[target]
    assert proof["archive_sha256"]==hashlib.sha256(initial).hexdigest()
    assert len(proof["missing"])==4 and proof["archive_bytes"]==len(initial)
    assert not proof["execution"] and not proof["qualified"]
    assert target.encode() in inspect(*verify,plain=True)
    inspect(*verify,"--yes",code=2)
    inspect(*verify,"--id","../outside",code=2)
    inspect(*verify,"--id","0"*64,code=3)
    inspect("--verify-key","ed25519:"+base64.b64encode(bytes(32)).decode(),code=4)
    archive.write_bytes(initial[:-1]+bytes([initial[-1]^1]))
    inspect(*verify,code=4)
    archive.write_bytes(initial)
    archive.chmod(0o700)
    inspect(*verify,code=4)
    archive.chmod(0o600)
    extra=stored/"unexpected"
    extra.write_bytes(b"x")
    inspect(*verify,code=4)
    extra.unlink()
    wrong=stored.with_name("kit-"+"1"*64)
    stored.rename(wrong)
    inspect(*verify,code=4)
    wrong.rename(stored)
    wrong.mkdir(mode=0o700)
    inspect(*verify,code=2)
    assert inspect(*verify,"--id",expected)["recovery_kits"]==[proof]
    wrong.rmdir()
    held=root/"held"
    stored.rename(held)
    inspect(code=3)
    assert b"No matching recovery kit" in inspect(code=3,plain=True)
    stored.symlink_to(held)
    inspect(*verify,code=4)
    stored.unlink()
    held.rename(stored)
    disconnected.rename(media)


def remove_installed(root, binary, key):
    vault = root/"vault"
    env = dict(RELIQUARY_OFFLINE="1", HOME=str(root), RELIQUARY_HOME=str(root/"state"))
    invoke = command(binary, vault, env)
    recovery = vault/"recovery"
    stored, = recovery.glob("kit-*")
    kit = stored.name.removeprefix("kit-")
    remove = ["vault", "remove-kit", kit, "--verify-key", key]
    saved = root/"remove-plan"
    apply = ["--apply-plan", saved, "--yes", "--permanently", "--confirm-id", kit]
    signer = hashlib.sha256(base64.b64decode(key.removeprefix("ed25519:"))).hexdigest()

    def snapshot(folder):
        return {p: (p.stat().st_ino, p.stat().st_mtime_ns, p.stat().st_size)
                for p in folder.rglob("*")}

    # A second independent kit must stay installed and verifiable.
    other = root/"other"
    other.mkdir()
    (other/"kit.tar.gz").write_bytes(b"inert")
    other_key = sign(other, "x86_64-apple-darwin")
    other_id = hashlib.sha256((other/"kit.json").read_bytes()).hexdigest()
    invoke("vault", "add-kit", "--kit", other, "--kit-key", other_key, "--yes")
    before = snapshot(vault)
    source = snapshot(root/"media")
    preview = invoke(*remove, "--dry-run")
    assert preview["input"] == dict(action="remove_kit", id=kit, signer=signer)
    assert preview["kit_removal"] == dict(last=False, staged=False)
    assert preview["destination"] == "VAULT/recovery/" + stored.name
    assert preview["permanent"] and preview["offline"]
    assert not any(preview[x] for x in ("network", "execution", "trust_change", "disclosure"))
    assert key not in json.dumps(preview)
    assert {f["path"] for f in preview["files"]} == {p.name for p in stored.iterdir()}
    for f in preview["files"]:
        data = (stored/f["path"]).read_bytes()
        assert f["size"] == len(data) and f["sha256"] == hashlib.sha256(data).hexdigest()
    saved.write_text(json.dumps(preview))
    invoke(*remove, "--yes", status=4)
    invoke(*remove, "--yes", "--permanently", status=4)
    invoke(*remove, "--yes", "--permanently", "--confirm-id", other_id, status=4)
    invoke(*apply, status=2)
    invoke(*apply, *remove[:-1], other_key, status=4)
    invoke(*remove[:-1], other_key, "--dry-run", status=4)
    invoke("vault", "remove-kit", "../outside", "--verify-key", key, "--dry-run", status=2)
    invoke("vault", "remove-kit", "0"*64, "--verify-key", key, "--dry-run", status=3)
    assert snapshot(vault) == before

    extra = stored/"unexpected"
    extra.write_bytes(b"retain")
    invoke(*remove, "--dry-run", status=4)
    assert extra.read_bytes() == b"retain"
    extra.unlink()
    saved.write_text(json.dumps(invoke(*remove, "--dry-run")))
    archive = stored/"kit.tar.gz"
    hold = root/"same-archive"
    archive.rename(hold)
    archive.write_bytes(hold.read_bytes())
    archive.chmod(0o600)
    before = snapshot(vault)
    invoke(*apply, *remove, status=4)
    assert snapshot(vault) == before

    plan = invoke(*remove, "--dry-run")
    saved.write_text(json.dumps(plan))
    receipt = invoke(*apply, *remove)
    assert receipt["operation_id"] == plan["plan_id"] and receipt["vault_id"] == plan["vault_id"]
    assert not stored.exists()
    invoke(*apply, *remove, status=4)
    assert snapshot(root/"media") == source
    check_guide(vault)
    remaining, = invoke("vault", "kits", "--verify-key", other_key)["recovery_kits"]
    assert remaining["id"] == other_id and remaining["verified"]
    last = ["vault", "remove-kit", other_id, "--verify-key", other_key]
    assert invoke(*last, "--dry-run")["kit_removal"] == dict(last=True, staged=False)
    plain = subprocess.run([binary.with_name("reliquary"), "--vault", vault, "--plain", *last,
                            "--dry-run"], env=env, capture_output=True, timeout=30, check=True)
    assert other_id.encode() in plain.stdout and b"No other installed kit" in plain.stdout
    assert b"kit.tar.gz" in plain.stdout and other_key.encode() not in plain.stdout
    invoke(*last, "--yes", "--permanently", "--confirm-id", other_id)
    assert not list(recovery.glob("kit-*"))
    check_guide(vault)


def test(root,binary):
    media=root/"media"
    media.mkdir()
    archive=media/"kit.tar.gz"
    with tarfile.open(archive,"x:gz") as tar:
        # The installer must never unpack or execute supplied material.
        info=tarfile.TarInfo("../outside")
        info.size=3
        tar.addfile(info,io.BytesIO(b"bad"))
    target="aarch64-apple-darwin"
    key=sign(media,target)
    invoke=exercise(binary,media,key,root,target)
    add_to_existing(binary,media,key,root)
    inspect_installed(root,binary,key,target)
    assert not (root/"outside").exists()
    model=root/"model"
    model.mkdir()
    (model/"data").write_bytes(b"sample")
    invoke("add",model,"--yes")
    dest=root/"second"
    invoke("--offline","vault","list")
    env=dict(RELIQUARY_OFFLINE="1", HOME=str(root),RELIQUARY_HOME=str(root/"state"))
    subprocess.run([binary,"--json","--vault",dest,"vault","create","--yes"],env=env,check=True,capture_output=True)
    args=["copy",dest,"--kit",media,"--kit-key",key]
    invoke(*args,"--yes")
    assert invoke(*args,"--dry-run")["kit"]["present"]
    stored,=(dest/"recovery").glob("kit-*")
    for member,mode in [("kit.tar.gz",0o700),("kit.json",0o644),("kit.sig",0o660),("",0o755)]:
        path=stored/member
        previous=path.stat().st_mode & 0o777
        path.chmod(mode)
        try:
            invoke(*args,"--dry-run",status=4)
            assert path.stat().st_mode & 0o777 == mode
        finally:
            path.chmod(previous)
    assert invoke(*args,"--dry-run")["kit"]["present"]
    remove_installed(root, binary, key)
    (stored/"kit.tar.gz").write_bytes(b"altered")
    invoke(*args,"--yes",status=4)
    assert (stored/"kit.tar.gz").read_bytes()==b"altered"
    archive.rename(root/"old")
    archive.symlink_to(root/"old")
    invoke(*args,"--dry-run",status=4)
    print("Kit trust, selection, cost, no extraction, copy, reuse and substitution refusal OK")


if __name__=="__main__":
    with tempfile.TemporaryDirectory() as tmp:
        test(Path(tmp).resolve(),Path("target/debug/rlq").resolve())
