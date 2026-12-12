"""Collect the license texts shipped with crates resolved by Cargo.lock."""
from pathlib import Path
import sys
import tomllib

root = Path(sys.argv[1])
target = Path(sys.argv[2])
blocks = ["SQL Time Machine | dependency notices", 
          "Rust runtime and standard library credits: https://doc.rust-lang.org/stable/copyright.html"]
for crate in sorted(p for p in root.iterdir() if p.is_dir()):
    package = tomllib.loads((crate / "Cargo.toml").read_text("utf-8"))["package"]
    blocks.append(f"{package['name']} {package['version']}  {package.get('license','')}")
    matches = sorted(f for f in crate.iterdir() if f.is_file()
                     and f.name.upper().startswith(("LICENSE", "COPYING", "NOTICE")))
    if not matches:
        raise SystemExit(f"No license files for {crate.name}")
    blocks.extend(f.read_text("utf-8") for f in matches)
target.write_text("\n\n".join(blocks), encoding="utf-8")

