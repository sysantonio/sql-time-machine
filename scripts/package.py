"""Bundle the tested executable and public examples. No local plans or credentials."""
from hashlib import sha256
from pathlib import Path
import sys
import tomllib
from zipfile import ZIP_DEFLATED, ZipFile

exe = Path(sys.argv[1])
version = tomllib.loads(Path("Cargo.toml").read_text("utf-8"))["package"]["version"]
target = Path("dist") / f"sql-time-machine-{version}-{sys.argv[2]}.zip"
with ZipFile(target, "w", compression=ZIP_DEFLATED) as out:
    out.write(exe, exe.name)
    out.write("THIRD_PARTY.txt")
    if Path("LICENSE").exists():
        out.write("LICENSE")
    for path in ["README.md", "CHANGELOG.md", "RELEASE_NOTES_0.3.0.md", "docs/budgets.md", "examples/before.json", "examples/after.json"]:
        out.write(path)
digest = sha256(target.read_bytes()).hexdigest()
# Write identical LF-terminated checksum files on Linux, macOS and Windows.
target.with_suffix(".zip.sha256").write_bytes(f"{digest}  {target.name}\n".encode("ascii"))
print(target.name, digest)
