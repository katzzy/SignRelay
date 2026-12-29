"""Package a previously built binary and its target-specific dependency inventory."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib


def cargo_metadata(target):
    return json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target
    ]))


def inventory(metadata, directory, version):
    packages = {p["id"]: p for p in metadata["packages"]}
    components = []
    notices = []
    for node in metadata["resolve"]["nodes"]:
        pkg = packages[node["id"]]
        if pkg["name"] == "signrelay":
            continue
        name, ver = pkg["name"], pkg["version"]
        component = {"type": "library", "name": name, "version": ver}
        if pkg["source"]:
            component["purl"] = f"pkg:cargo/{name}@{ver}"
            notices.append(f"\n{name} {ver}  {pkg['license']}\nhttps://crates.io/crates/{name}/{ver}\n")
            root = Path(pkg["manifest_path"]).parent
            for file in sorted(root.glob("*")):
                if file.is_file() and file.name.upper().startswith(("LICENSE", "LICENCE", "NOTICE", "COPYING")):
                    notices.append(file.read_text(encoding="utf-8", errors="replace"))
        components.append(component)
    (directory / "THIRD-PARTY.txt").write_text("\n".join(notices), encoding="utf-8")
    bom = {"bomFormat": "CycloneDX", "specVersion": "1.5", "version": 1,
           "metadata": {"component": {"type": "application", "name": "signrelay", "version": version}},
           "components": sorted(components, key=lambda c: (c["name"], c["version"]))}
    return json.dumps(bom, indent=2) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target")
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--tag")
    args = parser.parse_args()
    version = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
    if args.tag and args.tag != "v" + version:
        parser.error("tag does not match Cargo.toml")
    windows = "windows" in args.target
    exe = "signrelay.exe" if windows else "signrelay"
    binary = args.binary or Path("target") / args.target / "release" / exe
    name = f"signrelay-v{version}-{args.target}"
    out = Path("dist")
    out.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        directory = Path(tmp) / name
        directory.mkdir()
        shutil.copy2(binary, directory / exe)
        for file in ["LICENSE", "README.md", "README.zh-CN.md", "SECURITY.md"]:
            shutil.copy2(file, directory)
        shutil.copytree("docs", directory / "docs")
        bom = inventory(cargo_metadata(args.target), directory, version)
        sbom = out / (name + ".cdx.json")
        sbom.write_text(bom, encoding="utf-8")
        shutil.copy2(sbom, directory / "sbom.cdx.json")
        archive = Path(shutil.make_archive(str((out / name).resolve()), "zip" if windows else "gztar", tmp, name))
    checksums = "".join(f"{hashlib.sha256(f.read_bytes()).hexdigest()}  {f.name}\n" for f in [archive, sbom])
    (out / (name + ".sha256")).write_text(checksums, encoding="ascii", newline="\n")
    print(checksums, end="")


if __name__ == "__main__":
    main()
