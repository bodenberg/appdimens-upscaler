"""Measures enlargement quality against Pillow on photos with known originals.

Each photo is reduced with four different filters, enlarged back, and compared with the
original. Needs: pip install scikit-image pillow numpy. Run from the repository root after
`cargo build --release`. Usage: python tools/quality/measure.py [factor]
"""

import pathlib
import subprocess
import sys
import tempfile

import numpy as np
import skimage.data
from PIL import Image
from skimage.metrics import structural_similarity

PROGRAM = pathlib.Path("target/release/appdimens-upscaler")
PHOTOS = ["astronaut", "coffee", "chelsea", "rocket", "hubble_deep_field", "immunohistochemistry"]
SAMPLING = Image.Resampling
REDUCTIONS = {"box": SAMPLING.BOX, "bicubic": SAMPLING.BICUBIC, "lanczos": SAMPLING.LANCZOS}


def ours(source, target, size, *options):
    subprocess.run(
        [PROGRAM, "image", source, target, "--overwrite", "--fit", "stretch",
         "-W", str(size[0]), "-H", str(size[1]), *options],
        check=True, stdout=subprocess.DEVNULL,
    )


def main():
    factor = int(sys.argv[1]) if len(sys.argv) > 1 else 2
    scores = {}
    with tempfile.TemporaryDirectory() as folder:
        original, small, large = (pathlib.Path(folder, f"{n}.png") for n in "osl")
        for name in PHOTOS:
            pixels = getattr(skimage.data, name)()
            h, w = (n // factor * factor for n in pixels.shape[:2])
            pixels = pixels[:h, :w]
            photo = Image.fromarray(pixels)
            photo.save(original, compress_level=1)
            reduced = (w // factor, h // factor)
            for reduction in [*REDUCTIONS, "linear light"]:
                if reduction in REDUCTIONS:
                    photo.resize(reduced, REDUCTIONS[reduction]).save(small)
                else:
                    ours(original, small, reduced)

                def judge(method, result):
                    error = np.mean((pixels.astype(float) - result) ** 2)
                    psnr = 10 * np.log10(255**2 / error)
                    ssim = structural_similarity(pixels, result, channel_axis=2)
                    scores.setdefault(method, []).append((psnr, ssim))

                source = Image.open(small)
                judge("Pillow bilinear", np.array(source.resize((w, h), SAMPLING.BILINEAR)))
                judge("Pillow bicubic", np.array(source.resize((w, h), SAMPLING.BICUBIC)))
                judge("Pillow Lanczos", np.array(source.resize((w, h), SAMPLING.LANCZOS)))
                ours(small, large, (w, h), "--refine", "0", "--antiring", "0")
                judge("ours, plain Lanczos", np.array(Image.open(large)))
                ours(small, large, (w, h))
                judge("ours, default", np.array(Image.open(large)))
    print(f"{factor}x, {len(PHOTOS)} photos, 4 reductions each: mean PSNR (dB) and SSIM")
    for method, values in scores.items():
        psnr, ssim = np.mean(values, axis=0)
        print(f"{method:20} {psnr:6.2f} {ssim:.4f}")


main()
