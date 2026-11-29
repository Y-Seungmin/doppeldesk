"""Build the release zip: cargo build --release, regenerate THIRD-PARTY-NOTICES.txt, run the smoke test on the built
binaries, then pack doppel.exe, doppel-guest.exe, README.md, LICENSE, THIRD-PARTY-NOTICES.txt and the agent skill into
dist/doppeldesk-<version>-windows-x64.zip with a .sha256 file next to it. Nothing is uploaded. (install.ps1 adds an
empty .doppeldesk to the folder it installs to, as its mark; the zip does not have it.)
Run: python scripts/package.py"""
import hashlib, json, os, subprocess, sys, zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FILES = [("target/release/doppel.exe", "doppel.exe"), ("target/release/doppel-guest.exe", "doppel-guest.exe"),
         ("README.md", "README.md"), ("LICENSE", "LICENSE"), ("THIRD-PARTY-NOTICES.txt", "THIRD-PARTY-NOTICES.txt"),
         ("skills/doppeldesk/SKILL.md", "skills/doppeldesk/SKILL.md")]


def run(*cmd):
    print(">", " ".join(cmd), flush=True)
    subprocess.run(cmd, cwd=ROOT, check=True)


def main():
    run("cargo", "build", "--release", "--locked")
    run(sys.executable, "-X", "utf8", "scripts/third_party.py")
    run(sys.executable, "-X", "utf8", "scripts/smoke.py", "release")
    meta = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--no-deps"], cwd=ROOT,
                                     capture_output=True, text=True, check=True).stdout)
    version = next(p["version"] for p in meta["packages"] if p["name"] == "doppel")
    os.makedirs(os.path.join(ROOT, "dist"), exist_ok=True)
    name = "doppeldesk-%s-windows-x64" % version
    out = os.path.join(ROOT, "dist", name + ".zip")
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for src, dst in FILES:
            z.write(os.path.join(ROOT, src), "%s/%s" % (name, dst))
    digest = hashlib.sha256(open(out, "rb").read()).hexdigest()
    open(out + ".sha256", "w", newline="\n").write("%s  %s\n" % (digest, os.path.basename(out)))
    print("%s (%d KB)\nsha256 %s" % (out, os.path.getsize(out) // 1024, digest))


if __name__ == "__main__":
    main()
