"""Write THIRD-PARTY-NOTICES.txt: every crate built into doppel.exe and doppel-guest.exe for Windows x64 (normal
dependencies of the workspace, followed through the dependency graph), with its licence and the licence and notice
files it ships. Uses only `cargo metadata` and the crate sources cargo has already downloaded.
Run: python scripts/third_party.py   (fails if a crate has no licence text to copy)"""
import json, os, re, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "THIRD-PARTY-NOTICES.txt")
LICENSE_FILE = re.compile(r"^(licen[cs]e|copying|notice|copyright|unlicense)([-_.].*)?$", re.I)


def main():
    meta = json.loads(subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--filter-platform", "x86_64-pc-windows-msvc"],
        cwd=ROOT, capture_output=True, text=True, check=True).stdout)
    pkgs = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    members = set(meta["workspace_members"])
    # Walk normal (non-dev, non-build) dependencies from the workspace members.
    seen, todo = set(), list(members)
    while todo:
        nid = todo.pop()
        for d in nodes[nid]["deps"]:
            if any(k["kind"] is None for k in d["dep_kinds"]) and d["pkg"] not in seen:
                seen.add(d["pkg"]); todo.append(d["pkg"])
    crates = sorted((pkgs[i] for i in seen - members), key=lambda p: (p["name"], p["version"]))

    missing, parts, first_seen = [], [], {}
    for p in crates:
        d = os.path.dirname(p["manifest_path"])
        files = sorted(f for f in os.listdir(d) if LICENSE_FILE.match(f) and os.path.isfile(os.path.join(d, f)))
        head = "%s %s\nLicense: %s\n%s" % (p["name"], p["version"], p.get("license") or "(see files)", (p.get("repository") or "") + "\n")
        texts = []
        for f in files:
            body = open(os.path.join(d, f), encoding="utf-8", errors="replace").read().strip()
            # Word-for-word repeats (the Apache-2.0 text, mostly) are printed once; MIT texts differ by copyright line.
            key = " ".join(body.split())
            if key in first_seen:
                texts.append("--- %s: the same text as %s above ---\n" % (f, first_seen[key]))
            else:
                first_seen[key] = "%s %s (%s)" % (p["name"], p["version"], f)
                texts.append("--- %s ---\n%s\n" % (f, body))
        if not texts:
            missing.append("%s %s" % (p["name"], p["version"]))
        parts.append(head + "\n" + "\n".join(texts))

    intro = ("doppeldesk is MIT licensed (see LICENSE). Its programs, doppel.exe and doppel-guest.exe, include the "
             "following %d open-source crates. Each is listed with its licence and the licence and notice files it "
             "ships with.\n" % len(crates))
    sep = "\n" + "=" * 78 + "\n\n"
    open(OUT, "w", encoding="utf-8", newline="\n").write(intro + sep + sep.join(parts))
    print("%d crates -> %s (%d KB)" % (len(crates), OUT, os.path.getsize(OUT) // 1024))
    if missing:
        print("no licence file in:", ", ".join(missing))
        sys.exit(1)


if __name__ == "__main__":
    main()
