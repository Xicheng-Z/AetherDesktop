"""Create silent, synthetic media in a fresh, guarded Aether QA copy only.

Usage: py tests/make_media.py <test directory> <ffmpeg.exe>
       py tests/make_media.py <test directory> --read
The second form emits only the local fixture identity and playback state.
"""
import json
import sqlite3
import subprocess
import sys
from pathlib import Path


def check(value, message):
    if not value:
        raise RuntimeError(message)


def root_folder(raw):
    root = Path(raw).resolve(strict=True)
    for name in ("probe-only.flag", "portable.flag", "aether-desktop.exe", "data/aether.sqlite3"):
        check((root / name).is_file(), "not a guarded test copy")
    for child in (root / "data", root / "data/Wallpapers"):
        check(not child.is_symlink() and not child.is_junction(), "unexpected redirection")
        check(child.resolve().is_relative_to(root), "invalid media location")
    return root


def current(root):
    uri = (root / "data/aether.sqlite3").as_uri() + "?mode=ro"
    with sqlite3.connect(uri, uri=True, timeout=2) as db:
        row = db.execute("SELECT value FROM state WHERE key='wallpaper'").fetchone()
    item = json.loads(row[0]) if row else None
    if item is None:
        return {"builtin": True}
    file = Path(item["path"]).resolve(strict=True)
    folder = (root / "data/Wallpapers").resolve(strict=True)
    check(file.is_relative_to(folder), "wallpaper outside QA fixtures")
    return {"builtin": False, "file": file.relative_to(folder).as_posix(),
            "paused": item["paused"], "source": item["source"]}


def build(root, binary):
    ffmpeg = Path(binary).resolve(strict=True)
    check(ffmpeg.is_file() and ffmpeg.suffix.lower() == ".exe", "missing test ffmpeg")
    folder = root / "data/Wallpapers"
    folder.mkdir(exist_ok=True)
    check(not any(folder.iterdir()), "test library must be empty")

    def generate(name, colors, motion="still"):
        path = folder / name
        path.parent.mkdir(parents=True, exist_ok=True)
        moving = motion != "still"
        size = "640x360" if motion == "gif" else "960x540"
        rate = 12 if motion == "gif" else 24
        source = f"color=c=0x{colors[0]}:s={size}:r={rate}:d={4 if moving else 1}"
        # Full-height bands, a contrasting corner square, and a timed hue
        # change make a stale frame and a hidden renderer easy to distinguish.
        filters = [
            f"drawbox=x=iw/3:y=0:w=iw/3:h=ih:c=0x{colors[1]}:t=fill",
            f"drawbox=x=2*iw/3:y=0:w=iw/3:h=ih:c=0x{colors[2]}:t=fill",
            "drawbox=x=iw/16:y=ih/8:w=ih/8:h=ih/8:c=white:t=fill",
        ]
        if moving:
            filters.append("hue=H=2*PI*t/4")
        if motion == "gif":
            codec = ["-c:v", "gif", "-pix_fmt", "rgb8", "-loop", "0"]
        elif motion == "video":
            codec = ["-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p",
                     "-movflags", "+faststart", "-crf", "20"]
        else:
            codec = ["-c:v", "png", "-frames:v", "1", "-update", "1", "-threads", "1"]
        subprocess.run(
            [str(ffmpeg), "-hide_banner", "-loglevel", "error", "-nostdin", "-n",
             "-f", "lavfi", "-i", source, "-vf", ",".join(filters), "-an", "-sn", "-dn",
             *codec, str(path)],
            cwd=root, check=True, timeout=45, creationflags=subprocess.CREATE_NO_WINDOW,
        )
        check(path.stat().st_size > 50, "empty fixture")

    def project(name, kind, title, media, preview):
        base = folder / "EngineFixtures" / name
        base.mkdir(parents=True, exist_ok=True)
        data = {"type": kind, "title": title, "file": media, "preview": preview}
        with (base / "project.json").open("x", encoding="utf8") as f:
            json.dump(data, f, ensure_ascii=False)

    generate("QA-Photo.png", ("E53776", "FFB529", "224ACC"))
    generate("QA-Loop.gif", ("009782", "5E42E8", "F6B52D"), "gif")
    generate("QA-Movie.mp4", ("1B65EE", "FF7111", "1DDAB2"), "video")
    with (folder / "QA-Broken.mp4").open("xb") as f:
        f.write(b"Aether QA: deliberately invalid media, no executable content")
    generate("EngineFixtures/clip/movie.mp4", ("FFDC20", "177EF8", "DA3047"), "video")
    generate("EngineFixtures/clip/poster.png", ("FFDC20", "177EF8", "DA3047"))
    project("clip", "video", "QA-Engine", "movie.mp4", "poster.png")
    generate("EngineFixtures/scene/cover.png", ("8826C0", "FB5243", "1AAF5C"))
    project("scene", "scene", "QA-Scene", "scene.pkg", "cover.png")
    # No HTML or scene code is created. A path escaping the project must
    # remain disabled even though the referenced test file actually exists.
    project("web", "web", "QA-NoPreview", "index.html", "../../QA-Photo.png")
    return {"local": 4, "engine": 3, "audio": False}


if __name__ == "__main__":
    target = root_folder(sys.argv[1])
    result = current(target) if sys.argv[2] == "--read" else build(target, sys.argv[2])
    print(json.dumps(result, ensure_ascii=False))
