#!/usr/bin/env python3
"""The desktop program changes itself for a new version, on the system this runs on: updates.py [--built]
It builds two versions for trying out (into the target folder), signs the new one with a key of its own, and lets the old one
find it. Nothing of the user's own Ryvista is touched on a Mac and on Linux; on Windows it is installed as people install it,
so there this is for a computer nobody works on. --built: with the two versions of the last time."""
import http.server, json, os, pathlib, platform, shutil, subprocess, sys, tempfile, threading, time

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGET = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
CLI = "@tauri-apps/cli@2.13.1"
SYSTEM = platform.system()
KINDS = {"Darwin": ["app"], "Linux": ["appimage", "deb"], "Windows": ["nsis"]}[SYSTEM]
ENDS = {"app": "*.app", "appimage": "*.AppImage", "deb": "*.deb", "nsis": "*-setup.exe"}
NAME = {"Darwin": "darwin", "Linux": "linux", "Windows": "windows"}[SYSTEM]
NAME += "-aarch64" if platform.machine() in ("arm64", "aarch64") else "-x86_64"
NPX = shutil.which("npx")
OLD, NEW = "0.0.1", "0.0.2"


def tauri(*args):
    r = subprocess.run([NPX, "--yes", CLI, *map(str, args)], cwd=ROOT / "desktop", stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace")
    if r.returncode:
        sys.exit(f"failed: tauri {args[0]}\n{r.stdout[-3000:]}")


def build(version, into):
    """The packages of one version, as people load them."""
    shutil.rmtree(TARGET / "debug/bundle", ignore_errors=True)
    tauri("build", "--debug", "--features", "check", "--bundles", ",".join(KINDS), "--config", json.dumps({"version": version}))
    into.mkdir()
    for kind in KINDS:
        found = next(p for p in (TARGET / "debug/bundle").rglob(ENDS[kind]))
        shutil.copytree(found, into / found.name, symlinks=True) if kind == "app" else shutil.copy2(found, into / found.name)


def sign(file, key, version):
    tauri("signer", "sign", "-f", key, "-p", "", "--app-version", version, file)
    return file.with_name(file.name + ".sig").read_text()


class Releases(http.server.BaseHTTPRequestHandler):
    """Where the program looks. What it is given changes from try to try."""
    answer, file, asked = {}, b"", []

    def do_GET(self):
        Releases.asked.append(self.path)
        data = json.dumps(Releases.answer).encode() if self.path == "/latest.json" else Releases.file
        self.send_response(200)
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *_):
        pass


def stop_all(p):
    if SYSTEM == "Windows":
        subprocess.run(["taskkill", "/F", "/IM", "ryvista-desktop.exe"], capture_output=True)
    else:
        try:
            os.killpg(p.pid, 9)
        except ProcessLookupError:
            pass
    p.wait()


def try_it(title, program, what, wanted, signature, version=NEW, settings=None, seconds=90):
    """Starts the old version and waits until what it says, or what is on the disk, is as `wanted`."""
    Releases.asked.clear()
    Releases.answer = {"version": version, "platforms": {NAME: {"url": f"{at}/new", "signature": signature}}}
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        folder = pathlib.Path(folder)
        (folder / "settings").mkdir()
        if settings:
            (folder / "settings/desktop.json").write_text(json.dumps(settings))
        env = {**os.environ, "RYVISTA_CHECK": str(folder), "RYVISTA_CHECK_UPDATES": f"{at}/latest.json", "RYVISTA_CHECK_KEY": public, "RYVISTA_CHECK_WHAT": what, "APPIMAGE_EXTRACT_AND_RUN": "1"}
        # (the program that follows writes to the same place)
        with open(folder / "out", "w") as out:
            p = subprocess.Popen([program], env=env, stdout=out, stderr=subprocess.STDOUT, start_new_session=SYSTEM != "Windows")
        text, good, until = "", False, time.time() + seconds
        while time.time() < until and not good:
            time.sleep(0.25)
            text = (folder / "out").read_text(encoding="utf-8", errors="replace")
            good = wanted(text, p)
        stop_all(p)
    print(("ok  " if good else "BAD ") + title, flush=True)
    if not good:
        print(text[-3000:], "asked for", Releases.asked)
        bad.append(title)


def version_of(program):
    """What is on the disk now."""
    if SYSTEM == "Darwin":
        plist = (program.parent.parent / "Info.plist").read_text()
        return plist.split("<key>CFBundleShortVersionString</key>")[1].split("<string>")[1].split("<")[0]
    if SYSTEM == "Windows":
        r = subprocess.run(["powershell", "-NoProfile", "-Command", f"(Get-Item '{program}').VersionInfo.ProductVersion"], capture_output=True, text=True)
        return ".".join(r.stdout.strip().split(".")[:3])
    if kind == "deb":
        return subprocess.run(["dpkg-query", "-W", "-f=${Version}", "ryvista"], capture_output=True, text=True).stdout.split("-")[0]
    return NEW if program.read_bytes() == new.read_bytes() else OLD


def install(kind):
    """The old version, as if someone had just installed it. Its program."""
    file = next((work / OLD).glob(ENDS[kind]))
    if kind == "app":
        shutil.rmtree(work / "Applications", ignore_errors=True)
        shutil.copytree(file, work / "Applications" / file.name, symlinks=True)
        return work / "Applications" / file.name / "Contents/MacOS/ryvista-desktop"
    if kind == "appimage":
        (work / "bin").mkdir(exist_ok=True)
        return pathlib.Path(shutil.copy2(file, work / "bin/Ryvista.AppImage"))
    if kind == "deb":
        subprocess.run(["sudo", "dpkg", "-i", file], check=True, stdout=subprocess.DEVNULL)
        return pathlib.Path("/usr/bin/ryvista-desktop")
    subprocess.run([file, "/S"], check=True)
    return pathlib.Path(os.environ["LOCALAPPDATA"]) / "Ryvista/ryvista-desktop.exe"


def package(kind):
    """The file the new version comes in."""
    file = next((work / NEW).glob(ENDS[kind]))
    if kind != "app":
        return file
    packed = work / "Ryvista.app.tar.gz"
    subprocess.run(["tar", "-czf", packed, "-C", file.parent, file.name], check=True, env={**os.environ, "COPYFILE_DISABLE": "1"})
    return packed


bad = []
server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Releases)
threading.Thread(target=server.serve_forever, daemon=True).start()
at = f"http://127.0.0.1:{server.server_port}"
work = TARGET / "updates"
if "--built" not in sys.argv:
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir(parents=True)
    for v in (OLD, NEW):
        build(v, work / v)
    for name in ("key", "other"):
        tauri("signer", "generate", "--ci", "-p", "", "-w", work / name)
public = (work / "key.pub").read_text().strip()

for kind in KINDS:
    print(f"== {kind}", flush=True)
    new = package(kind)
    Releases.file = new.read_bytes()
    foreign, older, right = sign(new, work / "other", NEW), sign(new, work / "key", OLD), sign(new, work / "key", NEW)
    program = install(kind)
    opened = f"Ryvista {NEW}: the page is open"
    nothing = lambda text, p: "check note The last look for a new version failed" in text and "button false" in text
    try_it("a file somebody else signed is not taken", program, "look", nothing, foreign)
    try_it("an old file under a new number is not taken", program, "look", nothing, older)
    try_it("the same version is no new one", program, "look", lambda text, p: Releases.asked == ["/latest.json"] and time.sleep(2) is None and "check ready" not in text, right, version=OLD)
    off = {"port": 23456, "databases": [], "no_updates": True}
    try_it("switched off, nobody is asked", program, "look", lambda text, p: "the page is open" in text and time.sleep(4) is None and not Releases.asked, right, settings=off)
    if version_of(program) != OLD:
        sys.exit(f"failed: {version_of(program)} is there before anyone pressed the button")
    if kind == "app":
        try_it("who quits gets it with the next start", program, "quit", lambda text, p: p.poll() is not None and version_of(program) == NEW and opened not in text, right)
        program = install(kind)
    # (on Windows the installer starts the new one, which says nothing here)
    started = lambda text, p: f"check ready {NEW}" in text and (SYSTEM == "Windows" and p.poll() is not None or opened in text) and version_of(program) == NEW
    try_it("one press, and the new version is there and open", program, "press", started, right, seconds=180)
if bad:
    sys.exit(f"failed: {bad}")
print("new versions come")
