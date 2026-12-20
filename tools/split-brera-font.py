import subprocess
import sys
import tempfile
from pathlib import Path

from fontTools.ttLib import TTFont

root = Path(__file__).resolve().parents[1]
source = root / "runtime/fonts/brera-era-mono.woff2"
out = root / "runtime/fonts"


def bucket(c):
    if 0xAC00 <= c <= 0xD7A3 or 0x1100 <= c <= 0x11FF or 0x3130 <= c <= 0x318F:
        return "ko"
    try:
        encoded = chr(c).encode("euc_jp")
        if len(encoded) == 2 and 0xB0 <= encoded[0] <= 0xCF:
            return "common"
    except UnicodeEncodeError:
        pass
    if 0x4E00 <= c <= 0x9FFF:
        return "han" + str((c - 0x4E00) // 4096)
    if 0x3400 <= c <= 0x4DBF or c >= 0x10000 or 0xF900 <= c < 0xFB00:
        return "extra"
    return "core"


with tempfile.TemporaryDirectory(prefix="brera-font-") as temp:
    tmp = Path(temp)
    original = tmp / "original.woff2"
    original.write_bytes(source.read_bytes())
    subprocess.run(["woff2_decompress", str(original)], check=True)
    font = TTFont(tmp / "original.ttf")
    groups = {}
    for c in sorted(font.getBestCmap()):
        groups.setdefault(bucket(c), []).append(c)
    css = []
    for name, points in groups.items():
        inp = tmp / (name + ".txt")
        inp.write_text(",".join(f"U+{c:X}" for c in points))
        otf = tmp / (name + ".otf")
        subprocess.run(
            [
                sys.executable,
                "-m",
                "fontTools.subset",
                str(tmp / "original.ttf"),
                "--unicodes-file=" + str(inp),
                "--output-file=" + str(otf),
                "--layout-features=*",
                "--no-recalc-timestamp",
            ],
            check=True,
        )
        subprocess.run(["woff2_compress", str(otf)], check=True)
        (out / ("brera-era-mono-" + name + ".woff2")).write_bytes(
            otf.with_suffix(".woff2").read_bytes()
        )
        ranges = []
        for c in points:
            if ranges and ranges[-1][1] + 1 == c:
                ranges[-1][1] = c
            else:
                ranges.append([c, c])
        codepoints = ", ".join(
            f"U+{a:X}" + (f"-{b:X}" if a != b else "") for a, b in ranges
        )
        css.append(
            '@font-face {\n  font-family: "Brera Era Mono";\n  src: url("./fonts/brera-era-mono-'
            + name
            + '.woff2") format("woff2");\n  font-style: normal;\n  font-weight: 400;\n  font-display: block;\n  unicode-range: '
            + codepoints
            + ";\n}"
        )
    style = root / "runtime/style.css"
    text = style.read_text()
    end = text.index(":root {")
    style.write_text("\n\n".join(css) + "\n\n" + text[end:])
