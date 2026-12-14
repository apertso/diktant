"""Install/update the debug app and provision offline models on one USB device."""
import hashlib
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parent
PROJECT = ROOT.parent
PKG = "app.diktant"
HUB = Path.home() / ".cache/huggingface/hub"
GIGA = HUB / "models--istupakov--gigaam-v4-onnx/snapshots/a4c476374f33b39f014838dc0e7fb2232e4700d0"
MURMUR = HUB / "models--satoshiNakomoroReal--murmur-cleanup/snapshots/4568426cc5992d3a4b2b307f7f4760db45ac1d52"
FRONTEND = PROJECT / ".venv/Lib/site-packages/onnx_asr/preprocessors/data/gigaam_v4.onnx"
FILES = {
    FRONTEND: "0196a5ba14af53db9ed37b8647d2c8f10ecdedaf643c758e30fbd9f1fa84b56f",
    GIGA / "v4_rnnt_encoder.int8.onnx": "3abfdcb3eb0d5577b217c3e5ccb7ce7a758aa3d44e8f4b5e3ebe27d03d39c157",
    GIGA / "v4_rnnt_e2e_joint.int8.onnx": "e1071b3d31206d9afcc4e9f9e13fea4f8e2fe3f32aaecce1195d1a886849372b",
    GIGA / "v4_rnnt_e2e_decoder.int8.onnx": "2a99ad1b0628ed070c1abacfa96625580b9bdc53c698191a4946855e3c42bd5a",
    GIGA / "v4_rnnt_e2e_vocab.txt": "4af4f59269ff664ea6a55838b12fa0cb5e07bd5e019202b4d38b3fbc9275e923",
    MURMUR / "murmur-lfm3-1.7b-lfm3-r16-Q4_0.gguf": "2d3ffe87ee0a50b2cb7ea1087d16f2a02bfd106841b8ec96047812134ade9d52",
}


def adb(*args, **kwargs):
    return subprocess.check_output(["adb", "-d", *args], **kwargs).decode("utf8").strip()


def private(cmd):
    return adb("shell", f"run-as {PKG} sh -c '{cmd}'")


def upload(path, dest, required=None):
    with path.open("rb") as stream:
        expected = hashlib.file_digest(stream, "sha256").hexdigest()
    if required and expected != required:
        raise ValueError(f"{path.name} has unexpected SHA-256 {expected}")
    if private(f"if test -f {dest}; then sha256sum {dest}; fi").startswith(expected):
        print(f"Verified {path.name}", flush=True)
        return
    # A previous USB session may have ended after streaming but before the rename.
    if private(f"if test -f {dest}.part; then sha256sum {dest}.part; fi").startswith(expected):
        print(f"Recovered {path.name}", flush=True)
    else:
        print(f"Transferring {path.name} ({path.stat().st_size:,} bytes)", flush=True)
        # Stream to the app sandbox. Never stage models in shared phone storage.
        with path.open("rb") as stream:
            adb("exec-in", f"run-as {PKG} sh -c 'cat > {dest}.part'", stdin=stream, timeout=300)
        if not private(f"sha256sum {dest}.part").startswith(expected):
            raise ValueError(f"Device checksum failed for {path.name}")
    private(f"mv {dest}.part {dest}")


def install():
    apk = ROOT / "app/build/outputs/apk/debug/app-debug.apk"
    print(adb("install", "-r", "-g", str(apk)), flush=True)


def provision():
    private("mkdir -p files")
    for path, digest in FILES.items():
        upload(path, "files/" + path.name, digest)


def launch():
    print(adb("shell", "am", "start", "-W", "-n", PKG + "/.MainActivity"))


if __name__ == "__main__":
    actions = {"install": install, "provision": provision, "launch": launch}
    print("USB device", adb("shell", "getprop", "ro.product.model"), flush=True)
    for name in sys.argv[1:] or actions:
        actions[name]()
