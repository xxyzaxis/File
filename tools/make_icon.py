"""Builds foldwick.ico, foldwick.png, directlook.ico and the Store's logo pictures from the SVG logos.

Every icon size is rendered from vector (no downscaling): foldwick.svg for 32 px and up,
foldwick-small.svg (no paper, larger flame) for 16–24 px, which is what the
taskbar and Explorer show. Rendering uses headless Chrome or Edge (transparent background);
packing uses Pillow. Usage: python tools/make_icon.py
"""
import os
import shutil
import subprocess
import tempfile

from PIL import Image

ASSETS = os.path.join(os.path.dirname(__file__), "..", "crates", "fw-app", "assets")
STORE = os.path.join(os.path.dirname(__file__), "..", "packaging", "msix", "Assets")
BIG = os.path.join(ASSETS, "foldwick.svg")
SMALL = os.path.join(ASSETS, "foldwick-small.svg")
SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
SMALL_MAX = 24


def browser():
    for p in (
        "/opt/pw-browsers/chromium",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    ):
        if os.path.exists(p):
            return p
    raise SystemExit("Chrome or Edge is needed to render the SVG")


def render(svg_path, size, work, exe):
    """One size, rendered by the browser at exactly size x size, transparent."""
    page = os.path.join(work, f"icon-{size}.html")
    with open(svg_path, encoding="utf-8") as f:
        svg = f.read()
    svg = svg.replace("<svg ", f'<svg width="{size}" height="{size}" ', 1)
    with open(page, "w", encoding="utf-8") as f:
        f.write(f"<!doctype html><html><body style='margin:0;background:transparent'>{svg}</body></html>")
    out = os.path.join(work, f"icon-{size}.png")
    subprocess.run(
        [
            exe,
            "--headless=new",
            "--no-sandbox",
            "--disable-gpu",
            "--hide-scrollbars",
            "--force-device-scale-factor=1",
            f"--user-data-dir={os.path.join(work, 'profile')}",
            "--default-background-color=00000000",
            f"--window-size={size},{size}",
            f"--screenshot={out}",
            "file:///" + page.replace("\\", "/"),
        ],
        check=True,
        capture_output=True,
    )
    return Image.open(out).convert("RGBA").crop((0, 0, size, size))


def store(images, work, exe):
    """The Store package's pictures: the logo alone, on nothing."""
    for file in sorted(os.listdir(STORE)):
        path = os.path.join(STORE, file)
        w, h = Image.open(path).size
        side = round(min(w, h) * 0.64) if h == 150 else min(w, h)
        logo = images.get(side) or render(SMALL if side <= SMALL_MAX else BIG, side, work, exe)
        out = Image.new("RGBA", (w, h), (0, 0, 0, 0))
        out.paste(logo, ((w - side) // 2, (h - side) // 2))
        out.save(path)


def main():
    exe = browser()
    work = tempfile.mkdtemp(prefix="fw-icon-")
    try:
        for name in ("foldwick", "directlook"):
            big, small = os.path.join(ASSETS, f"{name}.svg"), os.path.join(ASSETS, f"{name}-small.svg")
            images = {s: render(small if s <= SMALL_MAX else big, s, work, exe) for s in SIZES}
            # plain BMP frames: every Windows API and tool reads them (some choke on PNG frames)
            images[256].save(os.path.join(ASSETS, f"{name}.ico"), sizes=[(s, s) for s in SIZES], append_images=[images[s] for s in SIZES[:-1]], bitmap_format="bmp")
            if name == "foldwick":
                images[256].save(os.path.join(ASSETS, "foldwick.png"))
                store(images, work, exe)
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
