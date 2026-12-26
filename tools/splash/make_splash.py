"""Makes splash.webp (the update window) and splash.gif (the installer) from scene.html.

    python tools/splash/make_splash.py      (needs node, playwright and Pillow)
"""
import glob
import os
import subprocess
import tempfile

from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.join(HERE, "..", "..", "crates", "fw-app", "assets")

with tempfile.TemporaryDirectory() as work:
    subprocess.run(["node", os.path.join(HERE, "render.js"), work, "108"], check=True)
    frames = [Image.open(f).convert("RGB") for f in sorted(glob.glob(os.path.join(work, "f*.png")))]
    frames[0].save(os.path.join(ASSETS, "splash.webp"), save_all=True, append_images=frames[1:], duration=33, loop=0, quality=82, method=6)
    small = [f.resize((520, 300), Image.LANCZOS) for f in frames[::2]]
    palette = small[0].quantize(colors=128, method=Image.Quantize.MEDIANCUT)
    small = [f.quantize(palette=palette, dither=Image.Dither.NONE) for f in small]
    small[0].save(os.path.join(ASSETS, "splash.gif"), save_all=True, append_images=small[1:], duration=70, loop=0, optimize=False)
