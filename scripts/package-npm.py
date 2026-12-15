import argparse
import hashlib
import json
from pathlib import Path
import tarfile
import tempfile
import tomllib


def package(artifacts: Path, output: Path) -> Path:
    root = Path(__file__).resolve().parents[1]
    npm = root / "npm"
    manifest = json.loads((npm / "package.json").read_text(encoding="utf-8"))
    with (root / "Cargo.toml").open("rb") as cargo:
        version = tomllib.load(cargo)["package"]["version"]
    if manifest["version"] != version:
        raise ValueError("The npm package and Rust binary versions must match.")

    files = {
        "package.json": (npm / "package.json", 0o644),
        "LICENSE": (root / "LICENSE", 0o644),
        "NOTICE": (root / "NOTICE", 0o644),
        "README.md": (root / "README.md", 0o644),
        "bin/amem.js": (npm / "bin/amem.js", 0o755),
    }
    for filename, destination in {
        "amem-linux_x86_64": "vendor/amem",
        "amem-macos_aarch64": "vendor/amem-macos-arm64",
        "amem-macos_x86_64": "vendor/amem-macos-x64",
        "amem-windows_x86_64.exe": "vendor/amem.exe",
    }.items():
        binary = artifacts / filename
        with binary.open("rb") as handle:
            digest = hashlib.file_digest(handle, "sha256").hexdigest()
        expected = (artifacts / f"{filename}.sha256").read_text(encoding="ascii").split()
        if expected != [digest, filename]:
            raise ValueError(f"SHA-256 mismatch for {filename}.")
        files[destination] = (binary, 0o755)

    output.mkdir(parents=True, exist_ok=True)
    name = manifest["name"].lstrip("@").replace("/", "-")
    archive = output / f"{name}-{version}.tgz"
    with tempfile.TemporaryDirectory(dir=output) as temporary:
        candidate = Path(temporary) / archive.name
        with tarfile.open(candidate, "w:gz") as package_tar:
            for destination, (source, mode) in files.items():
                member = package_tar.gettarinfo(str(source), arcname=f"package/{destination}")
                member.mode = mode
                with source.open("rb") as handle:
                    package_tar.addfile(member, handle)
        candidate.replace(archive)
    return archive


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Package all four binaries for npm registry delivery.")
    parser.add_argument("artifacts", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    print(package(args.artifacts, args.output))
