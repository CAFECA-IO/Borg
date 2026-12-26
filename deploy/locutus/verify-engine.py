# Info: (20261226 - Luphia) 只接受固定的官方 CUDA 13 元件，使用 Strata 的簽章及檔案驗證流程。
import hashlib
from pathlib import Path
import shutil
import sys

sys.path.insert(0, "/opt/strata/terminal")
from strata_control import engine_component as ec, signing, shape_engine, updater

root = Path("/opt/strata/components/shapes/q4_lite/engine")
version = "0.1.94"
folder = root / f"{version}-linux-x86_64-cuda-cuda13"
if len(sys.argv) == 2:
    archive = Path(sys.argv[1])
    if root.exists():
        shutil.rmtree(root)
    root.mkdir(parents=True)
    updater.extract(archive, folder, "tar.gz", 1063320113)
if [path for path in root.iterdir() if path.is_dir()] != [folder]:
    raise SystemExit("Unexpected Qwen engine installation")
digest = hashlib.sha256((folder / ec.MANIFEST).read_bytes()).hexdigest()
if digest != "c6c4f8305247f90436a0f0b42602fc28cce83ae39b1145300ccbbab438cdfc28":
    raise SystemExit("Invalid Qwen engine manifest")
component = ec.read_manifest(folder, component_id=shape_engine.component_id("q4_lite"))
if component.version != version or component.variant != "cuda13":
    raise SystemExit("Wrong Qwen engine version or variant")
signing.install_component_verifier(signing.load_trusted_keys())
ec.verify_signature(component, {ec.ENV_REQUIRE_SIGNED: "1"})
ec.verify(component, full=True)
print(version)
