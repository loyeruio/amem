import hashlib
import json
from pathlib import Path
import shutil
import sys
import tarfile
import zipfile


def package(target: str, platform: str) -> None:
    root = Path("dist-release")
    root.mkdir(exist_ok=True)
    windows = platform.startswith("windows_")
    executable = "amem.exe" if windows else "amem"
    binary = root / f'amem-{platform}{".exe" if windows else ""}'
    shutil.copy2(Path("target") / target / "release" / executable, binary)
    readme = Path("README.md")
    license_file = Path("LICENSE")
    bundle = root / f'amem-{platform}{".zip" if windows else ".tar.gz"}'
    if windows:
        with zipfile.ZipFile(bundle, "w", zipfile.ZIP_DEFLATED) as archive:
            for path, name in [(binary, executable), (readme, readme.name), (license_file, license_file.name)]:
                archive.write(path, name)
    else:
        with tarfile.open(bundle, "w:gz") as archive:
            for path, name in [(binary, executable), (readme, readme.name), (license_file, license_file.name)]:
                archive.add(path, name)
            if platform.startswith("macos_"):
                archive.add("scripts/install.sh", "install.sh")

    def sha(path: Path) -> str:
        return hashlib.sha256(path.read_bytes()).hexdigest()

    for artifact in (binary, bundle):
        (root / f"{artifact.name}.sha256").write_text(f"{sha(artifact)}  {artifact.name}\n")
    metadata = {"platform": platform, "file": binary.name, "sha256": sha(binary), "archive": bundle.name}
    (root / f"metadata-{platform}.json").write_text(json.dumps(metadata, indent=2) + "\n")


if __name__ == "__main__":
    package(*sys.argv[1:])
