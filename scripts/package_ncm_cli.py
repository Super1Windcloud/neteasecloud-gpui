"""Stage the locked npm dependencies and the Node runtime for the target platform."""

import hashlib
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
import zipfile


NODE_VERSION = "v24.23.0"
# https://nodejs.org/dist/v24.23.0/SHASUMS256.txt
NODE_ARCHIVES = {
    "aarch64-apple-darwin": (
        "darwin-arm64.tar.gz", "fceeebf57c1f4f18aa6aa92114e60e3a55fa8a31210fffac52a2886b24a957c6",
    ),
    "x86_64-apple-darwin": (
        "darwin-x64.tar.gz", "fea7684ed898b204119a840a8283e7062eb61c5a185c1965996d2ebfc36ef666",
    ),
    "x86_64-unknown-linux-gnu": (
        "linux-x64.tar.xz", "2fc22187ff0f84142061112bb34fa8e1f5161172f0735b8aa98ba45917fa2369",
    ),
    "aarch64-unknown-linux-gnu": (
        "linux-arm64.tar.xz", "2887a787e600588c0bac69748f8544b5627aff1e6957634225e6f59940297d7b",
    ),
    "x86_64-pc-windows-msvc": (
        "win-x64.zip", "7f8cb5585b380e593928948c25f94dedea987f5f5a8d51fbbf3b2a1511cc8772",
    ),
    "aarch64-pc-windows-msvc": (
        "win-arm64.zip", "aae1d7736df4a9ba8d29aa4e15690b067f3444d19c1988ffddc9edfa7e9fc348",
    ),
}


def file_sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def node_archive(cache, target):
    try:
        suffix, digest = NODE_ARCHIVES[target]
    except KeyError:
        raise ValueError(f"No bundled Node.js runtime for {target}") from None
    cached = cache / f"node-{NODE_VERSION}-{suffix}"
    if cached.is_file() and file_sha256(cached) == digest:
        return cached
    cache.mkdir(parents=True, exist_ok=True)
    print(f"Downloading Node.js runtime for {target}", flush=True)
    with tempfile.TemporaryDirectory(dir=cache) as temporary:
        archive = Path(temporary) / cached.name
        url = f"https://nodejs.org/dist/{NODE_VERSION}/{cached.name}"
        with urllib.request.urlopen(url, timeout=60) as response, archive.open("wb") as output:
            shutil.copyfileobj(response, output)
        if file_sha256(archive) != digest:
            raise RuntimeError(f"Node.js archive checksum mismatch: {archive.name}")
        archive.replace(cached)
    return cached


def install_node(archive, node, license_file):
    basename = archive.name.split(".tar.", 1)[0].removesuffix(".zip")
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive) as zipped:
            for name, path in (("node.exe", node), ("LICENSE", license_file)):
                with zipped.open(f"{basename}/{name}") as source, path.open("wb") as output:
                    shutil.copyfileobj(source, output)
    else:
        with tarfile.open(archive) as tar:
            for name, path in (("bin/node", node), ("LICENSE", license_file)):
                with tar.extractfile(f"{basename}/{name}") as source, path.open("wb") as output:
                    shutil.copyfileobj(source, output)
        node.chmod(0o755)


def stage_cli(root, cache, target, directory, node):
    npm = shutil.which("npm.cmd" if sys.platform == "win32" else "npm")
    if npm is None:
        raise RuntimeError("npm is required on the build machine to package the bundled CLI")
    archive = node_archive(cache, target)
    directory.mkdir(parents=True)
    node.parent.mkdir(parents=True, exist_ok=True)
    install_node(archive, node, directory / "NODE-LICENSE.txt")
    for name in ("package.json", "package-lock.json"):
        shutil.copy2(root / "packaging/ncm-cli" / name, directory / name)
    subprocess.run(
        [npm, "ci", "--omit=dev", "--ignore-scripts", "--no-audit", "--no-fund"],
        cwd=directory, check=True,
    )
    # ffprobe-static includes binaries for several unrelated systems and CPUs.
    target_arch, _, target_os = target.split("-")[:3]
    platform = "win32" if target_os == "windows" else target_os
    architecture = {"aarch64": "arm64", "x86_64": "x64"}[target_arch]
    ffprobe = directory / "node_modules/ffprobe-static/bin"
    for binary in ffprobe.glob("*/*/ffprobe*"):
        if binary.parent != ffprobe / platform / architecture:
            binary.unlink()
    entry = directory / "node_modules/@music163/ncm-cli/dist/index.js"
    if not entry.is_file():
        raise RuntimeError("The locked npm package did not install the ncm-cli entry point")


def bundle_cli_paths(output, platform):
    if platform == "darwin":
        contents = output / "Contents"
        return contents / "Resources/ncm-cli", contents / "Helpers/node"
    directory = output / "ncm-cli"
    return directory, directory / ("node.exe" if platform == "win32" else "node")
