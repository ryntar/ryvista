#!/usr/bin/env python3
"""What the desktop program reads to find a new version: latest.py VERSION FOLDER, with the packages of a release in the folder.
Signs them with the key in TAURI_SIGNING_PRIVATE_KEY and writes latest.json beside them."""
import base64, json, os, pathlib, shutil, subprocess, sys, time

version, folder = sys.argv[1], pathlib.Path(sys.argv[2])
# (with the kind of package at the end: a .deb must not become an AppImage)
WHERE = {
    "*.app.tar.gz": ["darwin-aarch64", "darwin-x86_64"],
    "*.AppImage": ["linux-x86_64-appimage"],
    "*.deb": ["linux-x86_64-deb"],
    "*-setup.exe": ["windows-x86_64-nsis"],
}
key_of = lambda text: base64.b64decode(base64.b64decode(text).decode().splitlines()[1])[2:10]
public = json.loads((pathlib.Path(__file__).parent.parent / "desktop/tauri.conf.json").read_text())["plugins"]["updater"]["pubkey"]
env = {**os.environ, "TAURI_SIGNING_PRIVATE_KEY_PASSWORD": os.environ.get("TAURI_SIGNING_PRIVATE_KEY_PASSWORD", "")}
platforms = {}
for end, names in WHERE.items():
    found = list(folder.glob(end))
    if len(found) != 1 or version not in found[0].name:
        sys.exit(f"{end}: one package of {version} was expected, and there is {[f.name for f in found]}")
    file = found[0].resolve()
    subprocess.run([shutil.which("npx"), "--yes", "@tauri-apps/cli@2.13.1", "signer", "sign", "--app-version", version, str(file)], check=True, env=env, stdout=subprocess.DEVNULL)
    made = file.with_name(file.name + ".sig")
    signature = made.read_text()
    made.unlink()
    if key_of(signature) != key_of(public):
        sys.exit("The key does not belong to the one in desktop/tauri.conf.json: no program would take this version")
    for name in names:
        platforms[name] = {"signature": signature, "url": f"https://github.com/ryntar/ryvista/releases/download/v{version}/{file.name}"}
answer = {"version": version, "pub_date": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "platforms": platforms}
(folder / "latest.json").write_text(json.dumps(answer, indent=2) + "\n")
print(f"latest.json: {version} for {', '.join(platforms)}")
