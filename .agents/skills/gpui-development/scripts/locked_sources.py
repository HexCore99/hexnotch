"""Resolve HexNotch dependency aliases and the GPUI backend's Windows binding."""
import json
from pathlib import Path
import subprocess

root = Path(__file__).resolve().parents[4]
data = json.loads(subprocess.check_output([
    "cargo", "metadata", "--format-version", "1", "--locked", "--offline",
    "--filter-platform", "x86_64-pc-windows-msvc",
], cwd=root))
packages = {p["id"]: p for p in data["packages"]}
nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
app = data["resolve"]["root"]
for parent in [app] + [key for key in nodes if packages[key]["name"] == "gpui-pre-windows"]:
    for dep in nodes[parent]["deps"]:
        package = packages[dep["pkg"]]
        if parent != app and package["name"] != "windows":
            continue
        source = Path(package["manifest_path"]).parent / "src"
        print(f'{packages[parent]["name"]} -> {dep["name"]} = '
              f'{package["name"]} {package["version"]}  {source}')
