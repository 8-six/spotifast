# Patched dependencies

Spotifast changes librespot with the patch files in this folder instead of a
fork. `upstream.toml` pins the source, `<name>/series` lists the patches in
order, and `apply.py` leaves the result in `.patched/<name>`, which
`[patch.crates-io]` in `Cargo.toml` points at. `.patched/` is generated and
never committed.

After cloning, and whenever this folder changes:

```sh
python3 patches/apply.py
```

It needs Python 3.11 and Git, and does nothing when everything is current.
Cargo says it cannot read `.patched/librespot` when this step was missed.

## Change or add a patch

```sh
python3 patches/apply.py --edit librespot
```

That opens `.cache/patches/librespot`, a Git checkout with one commit per
patch. Change it there: a new commit is a new patch, and amending or
reordering commits changes the existing ones. Then write them back, rebuild,
and delete the checkout:

```sh
python3 patches/apply.py --export librespot
python3 patches/apply.py
```

- One topic per patch. The commit message becomes the patch's description:
  say what goes wrong without it.
- Include a test in librespot's own suite when the change can have one.
- Keep patches small. What Spotifast can do from its own side stays there.
- Nothing that decrypts audio to disk, stores keys or gets around DRM.

## Move to a newer source

Change `rev` in `upstream.toml` and in the Flatpak manifest
(`packaging/flatpak/rocks.spotifast.Spotifast.yml`), and run `apply.py`. It
names the first patch that no longer applies. Drop the patches the new source
already contains.
