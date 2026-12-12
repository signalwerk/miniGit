#!/usr/bin/env python3
"""Regenerate site/img/{changes,history,conflict}.png from native macOS windows.

Requires Python 3, Rust, Xcode command-line tools, and Screen Recording permission
for the terminal running this script. Uses stdlib only. Personal MiniGit settings
and existing windows are untouched; each capture has its own temporary profile,
works on a demo repository (scripts/demo-repo.sh) and ignores the global git
config, so no personal name, email or path appears in the images.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent


class FrameNotReady(RuntimeError):
    """A visible window did not produce a complete frame within the deadline."""


def run(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def png_info(path):
    data = path.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise RuntimeError(f"Invalid screenshot: {path}")
    dimensions = struct.unpack(">II", data[16:24])
    # Ignore metadata timestamps when checking whether the rendered frame settled.
    pixels = hashlib.sha256()
    offset = 8
    while offset < len(data):
        length = struct.unpack(">I", data[offset:offset + 4])[0]
        if data[offset + 4:offset + 8] == b"IDAT":
            pixels.update(data[offset + 8:offset + 8 + length])
        offset += length + 12
    return dimensions, pixels.digest()


def capture(binary, helper, args, env, profile, destination, width, height, log, display):
    # winit stores global positions multiplied by the target display's scale.
    scale = display["scale"]
    x, y = display["x"] + 80, display["y"] + 80
    window = (
        f"(inner_position_pixels:Some((x:{x * scale},y:{(y + 28) * scale})),"
        f"outer_position_pixels:Some((x:{x * scale},y:{y * scale})),fullscreen:false,"
        f"maximized:false,inner_size_points:Some((x:{width}.0,y:{height}.0)))"
    )
    # eframe stores a RON map of strings. JSON is valid RON for this map.
    profile.write_text(json.dumps({
        "window": window,
        "app": "(theme:Dark,auto_update:false,reopen_last:false,tools_detected:true,"
               "diff_tool:MiniDiff,merge_tool:MiniDiff)",
    }))
    bundle = binary.parent.parent.parent
    # LaunchServices supplies the native app lifecycle and initial drawing events.
    env = {"MINIGIT_STORAGE_PATH": str(profile), "MINIGIT_SCREENSHOT_PROFILE": "1",
           "GIT_CONFIG_GLOBAL": "/dev/null",
           "GIT_CONFIG_NOSYSTEM": "1", **env}
    run("open", "-n", *(arg for k, v in env.items() for arg in ("--env", f"{k}={v}")),
        "--stdout", str(log), "--stderr", str(log), str(bundle), "--args", *args,
        cwd=ROOT)
    pid = None
    deadline = time.monotonic() + 20
    started = time.monotonic()
    previous = None
    settled = 0
    captures = 0
    info = None
    try:
        while time.monotonic() < deadline:
            if pid is None:
                pid = json.loads(run(
                    str(helper), "pid", str(bundle), capture_output=True, text=True
                ).stdout)
            if pid:
                info = json.loads(run(
                    str(helper), "window", str(pid), capture_output=True, text=True
                ).stdout)
            if info and time.monotonic() - started >= 2:
                if info["width"] != width or abs(info["height"] - height - 28) > 4:
                    raise RuntimeError(
                        f"Window is {info['width']}×{info['height']}, not the requested "
                        f"{width}×{height} content size. Make room on your display."
                    )
                if not (display["x"] <= info["x"] and display["y"] <= info["y"]
                        and info["x"] + info["width"] <= display["x"] + display["width"]
                        and info["y"] + info["height"] <= display["y"] + display["height"]):
                    raise RuntimeError(f"Capture window is not entirely on {display['name']}: {info}")
                result = subprocess.run([
                    "/usr/sbin/screencapture", "-x", "-o", "-l", str(info["id"]),
                    str(destination),
                ], capture_output=True, text=True)
                if result.returncode:
                    raise RuntimeError(
                        "Window capture failed. Allow Screen Recording for your terminal "
                        f"in System Settings, then retry.\n{result.stderr}"
                    )
                captures += 1
                colours = int(run(
                    str(helper), "colours", str(destination), capture_output=True, text=True
                ).stdout)
                if colours < 12:
                    previous = None
                    settled = 0
                    time.sleep(0.5)
                    continue
                dimensions, digest = png_info(destination)
                expected = (round(info["width"] * scale), round(info["height"] * scale))
                if dimensions != expected:
                    raise RuntimeError(
                        f"Screenshot density mismatch: got {dimensions}, expected {expected} "
                        f"for {scale:g}× capture on {display['name']}."
                    )
                settled = settled + 1 if digest == previous else 0
                previous = digest
                if settled >= 2:
                    return png_info(destination)[0]
            time.sleep(0.5)
        detail = log.read_text() if log.exists() else "No app log."
        raise FrameNotReady(
            f"Screenshot did not settle: {destination.name} "
            f"(pid={pid}, window={info}, frames={captures}).\n{detail}"
        )
    finally:
        # Terminate only our instance, never an existing user window.
        if pid:
            try:
                os.kill(pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            # Finish disposing of this app before launching the next capture instance.
            for _ in range(20):
                if run(str(helper), "pid", str(bundle), capture_output=True, text=True).stdout.strip() == "null":
                    break
                time.sleep(0.1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--display", choices=("internal", "main"), default="internal",
                        help="Capture display (default: internal, verified at 2× density)")
    parser.add_argument("--binary", type=Path, help="Use an existing binary instead of cargo build")
    parser.add_argument("--width", type=int, default=1120, help="App window content width in points (default: 1120)")
    parser.add_argument("--height", type=int, default=700, help="App window content height in points (default: 700)")
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("Native screenshot capture requires macOS.")
    if args.width < 900 or args.height < 560:
        parser.error("Use at least 900×560 points so all three panes fit.")
    for command in ("swiftc", "codesign"):
        if not shutil.which(command):
            parser.error(f"Missing {command}; install the Xcode command-line tools.")
    if args.binary:
        binary = args.binary.resolve()
    else:
        run("cargo", "build", "--locked", cwd=ROOT)
        binary = ROOT / "target/debug/minigit"
    if not binary.is_file():
        parser.error(f"Binary not found: {binary}")

    with tempfile.TemporaryDirectory(prefix="minigit-screenshots-") as scratch:
        temp = Path(scratch)
        # A real bundle gives macOS the correct high-resolution window behaviour.
        bundle = temp / "MiniGit.app/Contents"
        executable = bundle / "MacOS/minigit"
        executable.parent.mkdir(parents=True)
        shutil.copy2(binary, executable)
        resources = bundle / "Resources"
        resources.mkdir()
        shutil.copy2(ROOT / "assets/MiniGit.icns", resources / "MiniGit.icns")
        with (ROOT / "macos/Info.plist").open("rb") as source:
            plist = plistlib.load(source)
        plist["CFBundleIdentifier"] = "ch.signalwerk.minigit.screenshots"
        plist["CFBundleShortVersionString"] = plist["CFBundleVersion"] = "0.0.0"
        with (bundle / "Info.plist").open("wb") as output:
            plistlib.dump(plist, output)
        run("codesign", "--force", "--sign", "-", str(bundle.parent), capture_output=True)
        tools = ROOT / "target/screenshot-tools"
        tools.mkdir(parents=True, exist_ok=True)
        helper = tools / "window-info"
        source = ROOT / "scripts/screenshot-window.swift"
        if not helper.exists() or helper.stat().st_mtime < source.stat().st_mtime:
            run("swiftc", "-module-cache-path", str(tools / "swift-cache"),
                str(source), "-o", str(helper))
        display = json.loads(run(
            str(helper), "display", args.display, capture_output=True, text=True
        ).stdout)
        if display is None:
            raise RuntimeError(f"The {args.display} display is not available. Open the laptop display and retry.")
        if args.display == "internal" and display["scale"] != 2:
            raise RuntimeError(f"The internal display is not at 2× density: {display}")
        if args.width + 160 > display["width"] or args.height + 188 > display["height"]:
            raise RuntimeError(f"The requested window does not fit on {display['name']} with capture margins.")
        print(f"Using {display['name']} at {display['scale']:g}× density.", flush=True)
        repos = {}
        for mode in ("plain", "conflict"):
            repo = Path(run(
                "sh", str(ROOT / "scripts/demo-repo.sh"), str(temp / mode),
                *(["conflict"] if mode == "conflict" else []),
                capture_output=True, text=True,
            ).stdout.strip())
            # Show a neutral URL instead of the temporary folder of the bare remote.
            run("git", "-C", str(repo), "remote", "set-url", "origin",
                "https://github.com/example/trail-notes.git")
            repos[mode] = str(repo)
        examples = {
            "changes": ([repos["plain"]], {}),
            "history": ([repos["plain"]], {"MINIGIT_VIEW": "history"}),
            "conflict": ([repos["conflict"]], {}),
        }
        dimensions = {}
        for name, (launch, env) in examples.items():
            for attempt in range(3):
                try:
                    dimensions[name] = capture(
                        executable, helper, launch, env, temp / f"{name}.ron", temp / f"{name}.png",
                        args.width, args.height, temp / f"{name}.log", display,
                    )
                    break
                except FrameNotReady:
                    if attempt == 2:
                        raise
                    print(f"Retrying {name}: macOS has not supplied a rendered frame.", flush=True)
            print(f"Captured {name}: {dimensions[name][0]}×{dimensions[name][1]} pixels", flush=True)
        # Publish only after all three captures succeeded; keep intrinsic HTML sizes in sync.
        page = ROOT / "site/index.html"
        html = page.read_text()
        for name, (width, height) in dimensions.items():
            html, count = re.subn(
                rf'(<img src="img/{name}\.png"[^>]*\bwidth=")[0-9]+(" height=")[0-9]+(")',
                lambda m: f'{m[1]}{width}{m[2]}{height}{m[3]}', html,
            )
            if count != 1:
                raise RuntimeError(f"Cannot update the HTML dimensions for {name}.png")
        for name in examples:
            shutil.copyfile(temp / f"{name}.png", ROOT / f"site/img/{name}.png")
        page.write_text(html)
        print("Updated site/img/{changes,history,conflict}.png and their HTML dimensions.")


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, subprocess.CalledProcessError, OSError) as error:
        sys.exit(str(error))
