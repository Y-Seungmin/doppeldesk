"""Build the release: regenerate THIRD-PARTY-NOTICES.txt (before the build: doppel.exe has it in it, `doppel
licenses`), cargo build --release, run the smoke test on the built exe, then put into dist/ doppel.exe with
doppel.exe.sha256 next to it, and THIRD-PARTY-NOTICES.txt, which the release has beside the exe. The guest and the agent
skill are built into doppel.exe. Nothing is uploaded. (install.ps1 adds an empty .doppeldesk to the folder it installs
to, as its mark.)
Run: python scripts/package.py"""
import hashlib, os, shutil, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def run(*cmd):
    print(">", " ".join(cmd), flush=True)
    subprocess.run(cmd, cwd=ROOT, check=True)


def main():
    run("cargo", "fetch", "--locked")  # the crates' sources, which third_party.py reads
    run(sys.executable, "-X", "utf8", "scripts/third_party.py")
    run("cargo", "build", "--release", "--locked")
    run(sys.executable, "-X", "utf8", "scripts/smoke.py", "release")
    dist = os.path.join(ROOT, "dist")
    os.makedirs(dist, exist_ok=True)
    out = os.path.join(dist, "doppel.exe")
    shutil.copyfile(os.path.join(ROOT, "target", "release", "doppel.exe"), out)
    digest = hashlib.sha256(open(out, "rb").read()).hexdigest()
    open(out + ".sha256", "w", newline="\n").write("%s  doppel.exe\n" % digest)
    shutil.copyfile(os.path.join(ROOT, "THIRD-PARTY-NOTICES.txt"), os.path.join(dist, "THIRD-PARTY-NOTICES.txt"))
    print("%s (%d KB)\nsha256 %s" % (out, os.path.getsize(out) // 1024, digest))


if __name__ == "__main__":
    main()
