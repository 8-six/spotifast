#!/usr/bin/env python3
"""Prepares the dependencies this repository changes with patch files.

    python3 patches/apply.py            fetch, patch, and leave in .patched/
    python3 patches/apply.py --check    fail unless .patched/ is up to date
    python3 patches/apply.py --edit librespot
                                        a git checkout with one commit per
                                        patch, to change or add patches in
    python3 patches/apply.py --export librespot
                                        write that checkout's commits back as
                                        the patch files

Run it once after cloning, and again when patches/ changes. It does nothing
when .patched/ is already current, so scripts can call it every time. Builds
without network access pass a source fetched beforehand, at the pinned
commit: --source librespot=/path/to/librespot

Needs Python 3.11 and Git, nothing else.
"""

import argparse
import hashlib
import os
import shutil
import stat
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
STAMP = ".spotifast-patched"
# A fixed author, so the machine's Git identity is neither needed nor used.
IDENTITY = {
    "GIT_AUTHOR_NAME": "Spotifast",
    "GIT_AUTHOR_EMAIL": "patches@invalid",
    "GIT_COMMITTER_NAME": "Spotifast",
    "GIT_COMMITTER_EMAIL": "patches@invalid",
}


class PatchError(Exception):
    pass


def git(folder, *arguments, **extra):
    """Runs git in `folder`, never reaching a repository around it."""
    environment = {key: value for key, value in os.environ.items() if not key.startswith("GIT_DIR")}
    environment |= IDENTITY | {"GIT_CEILING_DIRECTORIES": str(Path(folder).parent)}
    # Line endings as committed: a converted checkout refuses every patch.
    command = ["git", "-c", "core.autocrlf=false", "-c", "core.longpaths=true", "-c", "commit.gpgsign=false"]
    result = subprocess.run(
        [*command, *arguments], cwd=folder, env=environment, capture_output=True, **extra
    )
    if result.returncode:
        said = (result.stderr or result.stdout).decode(errors="replace").strip()
        raise PatchError(f"git {' '.join(arguments[:2])} failed:\n{said}")
    return result.stdout.decode(errors="replace").strip()


def upstreams(root):
    return tomllib.loads((root / "patches/upstream.toml").read_text(encoding="utf-8"))


def series(root, name):
    """The patch files for `name`, in order."""
    folder = root / "patches" / name
    listed = folder / "series"
    lines = listed.read_text(encoding="utf-8").splitlines() if listed.is_file() else []
    names = [line.strip() for line in lines if line.strip() and not line.startswith("#")]
    present = {path.name for path in folder.glob("*.patch")}
    if missing := [entry for entry in names if entry not in present]:
        raise PatchError(f"patches/{name}/series names files that are not there: {', '.join(missing)}")
    if unlisted := sorted(present - set(names)):
        raise PatchError(f"patches/{name}/series does not list: {', '.join(unlisted)}")
    return [folder / entry for entry in names]


def digest(spec, patches):
    """Names one exact result: the source, its commit and every patch."""
    whole = hashlib.sha256(f"1\n{spec['url']}\n{spec['rev']}\n".encode())
    for patch in patches:
        # Without carriage returns, so a Windows checkout agrees.
        whole.update(patch.name.encode() + b"\0" + patch.read_bytes().replace(b"\r\n", b"\n") + b"\0")
    return whole.hexdigest()


def current(target, wanted):
    stamp = target / STAMP
    return stamp.is_file() and stamp.read_text(encoding="utf-8").strip() == wanted


def remove(folder):
    def writable(function, path, _error):
        # Git marks its objects read-only, which Windows refuses to delete.
        os.chmod(path, stat.S_IWRITE)
        function(path)

    if folder.exists():
        shutil.rmtree(folder, onerror=writable)


def fetch(spec, folder):
    folder.mkdir(parents=True)
    git(folder, "init", "--quiet")
    git(folder, "fetch", "--quiet", "--depth=1", spec["url"], spec["rev"])
    git(folder, "checkout", "--quiet", "--detach", "FETCH_HEAD")
    if (found := git(folder, "rev-parse", "HEAD")) != spec["rev"]:
        raise PatchError(f"{spec['url']} answered {found}, not {spec['rev']}")


def apply(folder, patches):
    for patch in patches:
        try:
            text = patch.read_bytes().replace(b"\r\n", b"\n")
            git(folder, "apply", "--whitespace=nowarn", "-", input=text)
        except PatchError as error:
            raise PatchError(f"{patch.parent.name}/{patch.name} does not apply.\n{error}") from None


def prepare(root, name, spec, source=None):
    """Brings .patched/<name> up to date. Returns whether it changed."""
    patches = series(root, name)
    wanted = digest(spec, patches)
    target = root / ".patched" / name
    if current(target, wanted):
        return False
    # Build beside the target and swap, so an interrupted run or a patch that
    # does not apply never leaves half a dependency behind.
    fresh = root / ".patched" / f"{name}.new"
    remove(fresh)
    if source:
        shutil.copytree(source, fresh, ignore=shutil.ignore_patterns(".git", "target"))
        for path in [fresh, *fresh.rglob("*")]:
            path.chmod(path.stat().st_mode | stat.S_IWUSR)
    else:
        fetch(spec, fresh)
        remove(fresh / ".git")
    apply(fresh, patches)
    (fresh / STAMP).write_text(wanted + "\n", encoding="utf-8")
    remove(target)
    fresh.rename(target)
    return True


def edit(root, name, spec):
    """A checkout with one commit per patch, under .cache/patches/<name>."""
    folder = root / ".cache/patches" / name
    if folder.exists():
        raise PatchError(f"{folder} exists already. Export or delete it first.")
    fetch(spec, folder)
    git(folder, "tag", "upstream")
    git(folder, "switch", "--quiet", "--create", "patched")
    for patch in series(root, name):
        git(folder, "am", "--quiet", "--keep-non-patch", str(patch))
    return folder


def export(root, name, spec):
    """Writes the edited checkout's commits as the patch files."""
    folder = root / ".cache/patches" / name
    if not folder.exists():
        raise PatchError(f"No checkout to export. Run --edit {name} first.")
    if git(folder, "status", "--porcelain"):
        raise PatchError(f"{folder} has changes that are not committed.")
    if git(folder, "rev-parse", "upstream") != spec["rev"]:
        raise PatchError(f"{folder} starts from another commit than patches/upstream.toml.")
    destination = root / "patches" / name
    for old in destination.glob("*.patch"):
        old.unlink()
    # No Git version, commit id or index hashes, so an unchanged patch keeps
    # its exact text.
    flags = ["--zero-commit", "--no-signature", "--no-numbered", "--keep-subject", "--full-index"]
    git(folder, "format-patch", "--quiet", *flags, "-o", str(destination), "upstream..HEAD")
    names = sorted(path.name for path in destination.glob("*.patch"))
    (destination / "series").write_text("".join(f"{entry}\n" for entry in names), encoding="utf-8", newline="\n")
    return names


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true", help="only report whether .patched/ is current")
    parser.add_argument("--edit", metavar="NAME", help="open a checkout to change patches in")
    parser.add_argument("--export", metavar="NAME", help="write the checkout's commits as patches")
    parser.add_argument("--source", metavar="NAME=DIR", action="append", default=[], help="an already fetched source")
    arguments = parser.parse_args()
    known = upstreams(ROOT)
    sources = dict(entry.split("=", 1) for entry in arguments.source)
    for name in [arguments.edit, arguments.export, *sources]:
        if name is not None and name not in known:
            raise PatchError(f"patches/upstream.toml has no {name}.")
    if arguments.edit:
        print(f"Commit in {edit(ROOT, arguments.edit, known[arguments.edit])}, then run --export {arguments.edit}.")
        return
    if arguments.export:
        print("\n".join(export(ROOT, arguments.export, known[arguments.export])))
        return
    for name, spec in known.items():
        if arguments.check:
            if not current(ROOT / ".patched" / name, digest(spec, series(ROOT, name))):
                raise PatchError(f".patched/{name} is missing or out of date. Run: python3 patches/apply.py")
        elif prepare(ROOT, name, spec, sources.get(name)):
            print(f"Prepared .patched/{name} with {len(series(ROOT, name))} patches.")


if __name__ == "__main__":
    try:
        main()
    except PatchError as problem:
        sys.exit(f"patches/apply.py: {problem}")
