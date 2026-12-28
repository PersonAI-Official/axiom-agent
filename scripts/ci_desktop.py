"""Validate packaging metadata and collect the installers used by GitHub Actions."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tomllib


ROOT = Path(__file__).resolve().parents[1]
PACKAGES = {
    "linux-x64": ("x86_64-unknown-linux-gnu", ("appimage/*.AppImage", "deb/*.deb", "rpm/*.rpm")),
    "windows-x64": ("x86_64-pc-windows-msvc", ("nsis/*.exe",)),
    "macos-arm64": ("aarch64-apple-darwin", ("dmg/*.dmg",)),
}
# The Windows job is temporarily disabled in build.yml; allow a release without it.
# If a Windows artifact is present (manual run with the job re-enabled), it is included.
OPTIONAL_PLATFORMS = {"windows-x64"}


def check_version():
    workspace = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    desktop = tomllib.loads((ROOT / "src-tauri/Cargo.toml").read_text(encoding="utf-8"))
    frontend = json.loads((ROOT / "front/package.json").read_text(encoding="utf-8"))
    lock = json.loads((ROOT / "front/package-lock.json").read_text(encoding="utf-8"))
    versions = {
        "workspace": workspace["workspace"]["package"]["version"],
        "desktop": desktop["package"]["version"],
        "frontend": frontend["version"],
        "npm lockfile": lock["version"],
        "npm root package": lock["packages"][""]["version"],
    }
    tag = os.environ.get("RELEASE_TAG") or os.environ["GITHUB_REF_NAME"]
    if tag.startswith("release/"):
        tag = tag.removeprefix("release/")
    if any(version != tag for version in versions.values()):
        raise RuntimeError(f"Tag {tag!r} must exactly match package versions: {versions}")
    print(f"Packaging version {tag}")


def copy_installers(source, patterns, destination):
    for pattern in patterns:
        matches = sorted(source.glob(pattern))
        if len(matches) != 1:
            raise RuntimeError(f"Expected one installer for {source / pattern}, found {len(matches)}")
        file = matches[0]
        output = destination / file.name
        if not file.is_file() or file.stat().st_size == 0:
            raise RuntimeError(f"Missing or empty installer: {file}")
        if output.exists():
            raise RuntimeError(f"Duplicate installer: {output.name}")
        shutil.copy2(file, output)
        print(f"Collected {output.name} ({output.stat().st_size} bytes)")


def collect(platform):
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"], cwd=ROOT, text=True,
    ))
    target, patterns = PACKAGES[platform]
    source = Path(metadata["target_directory"]) / target / "release/bundle"
    destination = ROOT / "output" / platform
    destination.mkdir(parents=True, exist_ok=False)
    copy_installers(source, patterns, destination)


def prepare_release():
    destination = ROOT / "release"
    destination.mkdir(exist_ok=False)
    for platform, (_, patterns) in PACKAGES.items():
        source = ROOT / "artifacts" / f"axiom-desktop-{platform}"
        if platform in OPTIONAL_PLATFORMS and not source.is_dir():
            print(f"Skipping {platform}: no artifact directory")
            continue
        copy_installers(source, [Path(pattern).name for pattern in patterns], destination)
    checksums = []
    for file in sorted(destination.iterdir()):
        with file.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        checksums.append(f"{digest}  {file.name}\n")
    (destination / "SHA256SUMS").write_text("".join(checksums), encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("version", "collect", "release"))
    parser.add_argument("platform", nargs="?", choices=PACKAGES)
    args = parser.parse_args()
    if args.command == "version":
        check_version()
    elif args.command == "release":
        prepare_release()
    elif args.platform:
        collect(args.platform)
    else:
        parser.error("collect requires a platform")
