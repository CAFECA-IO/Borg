# Info: (20261226 - Luphia) 只接受固定的官方 CUDA 13 元件，使用 Strata 的簽章及檔案驗證流程。
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys

sys.path.insert(0, "/opt/strata/terminal")
from strata_control import engine_component as ec, signing, shape_engine, updater

# Info: (20270101 - Luphia) DeepSeek 隨固定映像提供，禁止從外部路徑替換。兩個引擎都檢查清單、簽章及所有檔案。
deepseek = sys.argv[1:] == ["--deepseek"]
shape, version, expected = (
    ("dsv41", "0.1.99", "b31cac03ac6f7cc35a0a99ca8e1c8aa99c201385fc3986284f7a1a3af92b0917")
    if deepseek else
    ("q4_lite", "0.1.94", "c6c4f8305247f90436a0f0b42602fc28cce83ae39b1145300ccbbab438cdfc28")
)
root = Path("/opt/strata/components/shapes") / shape / "engine"
folder = root / f"{version}-linux-x86_64-cuda-cuda13"
if not deepseek and len(sys.argv) == 2:
    archive = Path(sys.argv[1])
    if root.exists():
        shutil.rmtree(root)
    root.mkdir(parents=True)
    updater.extract(archive, folder, "tar.gz", 1063320113)
if [path for path in root.iterdir() if path.is_dir()] != [folder]:
    raise SystemExit(f"Unexpected {shape} engine installation")
digest = hashlib.sha256((folder / ec.MANIFEST).read_bytes()).hexdigest()
if digest != expected:
    raise SystemExit(f"Invalid {shape} engine manifest")
component = ec.read_manifest(folder, component_id=shape_engine.component_id(shape))
if component.version != version or component.variant != "cuda13":
    raise SystemExit(f"Wrong {shape} engine version or variant")
signing.install_component_verifier(signing.load_trusted_keys())
ec.verify_signature(component, {ec.ENV_REQUIRE_SIGNED: "1"})
ec.verify(component, full=True)
# Info: (20270101 - Luphia) dsv41 的執行中代號不含完整版本，先驗簽與核對檔案，再核對同一支程式的版本和提交。
if deepseek:
    build = json.loads((folder / "BUILD.json").read_text())
    reported = subprocess.run(
        [str(folder / "strata-dsv41"), "--version"],
        check=True, capture_output=True, text=True, timeout=20,
    ).stdout.strip()
    if (build.get("version") != version or build.get("shape") != shape
            or not build.get("commit") or reported != f"strata-dsv41 {version} build {build['commit']}"):
        raise SystemExit("Unexpected dsv41 executable version or build")
print(version)
