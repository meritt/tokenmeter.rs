import hashlib
import json
import os
import sys
import tomllib
from pathlib import Path

directory = Path(sys.argv[1])
tag = os.environ["TAG"]
version = tag.removeprefix("v")
npm = f"tokenmeter-{tag}-npm.tgz"
swift = f"tokenmeter-{tag}-xcframework.zip"
expected = {npm, swift, "SHA256SUMS", "release-manifest.json"}
entries = list(directory.iterdir())
if {entry.name for entry in entries} != expected or any(entry.is_symlink() or not entry.is_file() for entry in entries):
    sys.exit("Unexpected release files")

with Path("Cargo.toml").open("rb") as source:
    workspace = tomllib.load(source)["workspace"]["package"]
package = json.loads(Path("packages/npm/package.json").read_text())
manifest = json.loads((directory / "release-manifest.json").read_text())
if workspace["version"] != version or package["version"] != version or manifest["version"] != version:
    sys.exit("Release version differs from the tag")
if manifest["name"] != "tokenmeter" or manifest["commit"] != os.environ["SOURCE_COMMIT"] or manifest["dirty"] is not False:
    sys.exit("Manifest does not describe the tagged source")
if manifest["tools"]["xcode"] != "Xcode " + Path(".xcode-version").read_text().strip():
    sys.exit("Release was built with a different Xcode version")

files = {entry["name"]: entry for entry in manifest["files"]}
if len(manifest["files"]) != 2 or set(files) != {npm, swift}:
    sys.exit("Unexpected manifest files")
if files[npm]["product"] != "npm" or files[npm]["package"] != package["name"] or files[swift]["product"] != "xcframework":
    sys.exit("Unexpected product identity")

sums = []
for name in (npm, swift):
    path = directory / name
    with path.open("rb") as archive:
        digest = hashlib.file_digest(archive, "sha256").hexdigest()
    if files[name]["sha256"] != digest or files[name]["size"] != path.stat().st_size:
        sys.exit(f"Manifest does not match {name}")
    sums.append(f"{digest}  {name}\n")
if (directory / "SHA256SUMS").read_text() != "".join(sums):
    sys.exit("SHA256SUMS does not match the release archives")

checksum = files[swift]["sha256"]
url = f"{workspace['repository']}/releases/download/{tag}/{swift}"
pin = f'let release: (url: String, checksum: String)? = (url: "{url}", checksum: "{checksum}")'
if files[swift]["swiftpm_checksum"] != checksum or pin not in Path("Package.swift").read_text().splitlines():
    sys.exit("Swift pin does not match the release archive")
