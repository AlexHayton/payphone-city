"""Check a Git tree, or only staged changes, for game data and binary fixtures."""

import argparse
import subprocess
import sys
from pathlib import PurePosixPath


PROBE_DIRECTORIES = {("tools", "dosprobe", "out"), ("tools", "dosprobe", "states")}


def git(*args):
    return subprocess.check_output(["git", *args])


def paths(*args):
    return [p for p in git(*args).split(b"\0") if p]


def rejection(path, blob):
    name = PurePosixPath(path.lower().decode("utf-8", "surrogateescape"))
    parts = name.parts
    suffix = name.suffix
    if suffix in {".cmp", ".fxt", ".g24", ".sdt", ".raw", ".exe"}:
        return "game data"
    if suffix in {".bin", ".dmp", ".dump", ".mem", ".sav", ".state"}:
        return "dump or saved state"
    if any(parent.parts[-3:] in PROBE_DIRECTORIES for parent in name.parents):
        return "probe capture"
    if {"test", "tests", "fixture", "fixtures"}.intersection(parts[:-1]):
        data = git("cat-file", "blob", blob)
        try:
            data.decode("utf-8")
        except UnicodeDecodeError:
            return "binary test fixture"
        if any(byte < 32 and byte not in b"\t\n\r" for byte in data):
            return "binary test fixture"
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--staged", action="store_true")
    mode.add_argument("--tree", default="HEAD")
    args = parser.parse_args()
    if args.staged:
        changed = paths("diff", "--cached", "--name-only", "-z", "--diff-filter=ACMRT")
        entries = ((p, b":" + p) for p in changed)
    else:
        tree = args.tree.encode() + b":"
        entries = ((p, tree + p) for p in paths("ls-tree", "-rz", "--name-only", args.tree))

    failed = False
    for path, blob in entries:
        reason = rejection(path, blob)
        if reason:
            print(f"{reason}: {path.decode('utf-8', 'backslashreplace')!r}", file=sys.stderr)
            failed = True
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
