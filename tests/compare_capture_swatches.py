"""Compare manually identified 5x5 samples in two unscaled PNG captures."""

import argparse
import json
import sys

from PIL import Image


def load_png(path):
    with open(path, "rb") as source:
        # Pillow can silently reduce a 16-bit truecolor PNG to 8-bit RGB.
        # Verify the bit depth and color type directly in the mandatory IHDR.
        header = source.read(26)
        if (len(header) != 26
                or header[:16] != b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"
                or header[24] != 8 or header[25] not in (2, 6)):
            raise ValueError(f"Требуется 8-битный PNG в RGB/RGBA: {path}")
        source.seek(0)
        with Image.open(source) as image:
            if image.format != "PNG" or getattr(image, "n_frames", 1) != 1:
                raise ValueError(f"Требуется одно изображение PNG: {path}")
            return image.convert("RGBA") if "transparency" in image.info else image.copy()


def sample(image, x, y):
    if not (2 <= x < image.width - 2 and 2 <= y < image.height - 2):
        raise ValueError(f"Область 5×5 с центром ({x}, {y}) выходит за границы PNG")
    pixels = [image.getpixel((col, row))
              for row in range(y - 2, y + 3) for col in range(x - 2, x + 3)]
    if image.mode == "RGBA" and any(pixel[3] != 255 for pixel in pixels):
        raise ValueError(f"Область 5×5 с центром ({x}, {y}) содержит прозрачность")
    return [pixel[:3] for pixel in pixels]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", help="Контрольный PNG")
    parser.add_argument("capture", help="Проверяемый PNG")
    parser.add_argument("--mode", choices=("exact", "dimmed", "shift"), required=True,
                        help="exact: совпадение; dimmed: допуск 2; shift: точный сдвиг канала")
    parser.add_argument("--channel", choices=("R", "G", "B"), help="Канал для режима shift")
    parser.add_argument("--shift", type=int, choices=(-3, 3), help="Ожидаемый сдвиг RGB")
    parser.add_argument("--sample", action="append", nargs=4, type=int, required=True,
                        metavar=("REF_X", "REF_Y", "PNG_X", "PNG_Y"),
                        help="Центры соответствующих участков, координаты с нуля")
    parser.add_argument("--json", action="store_true",
                        help="Вывести отчёт JSON вместо текстового")
    args = parser.parse_args(argv)
    if args.mode == "shift":
        if args.channel is None or args.shift is None:
            parser.error("режим shift требует --channel и --shift")
        offset = tuple(args.shift if channel == args.channel else 0 for channel in "RGB")
    else:
        if args.channel is not None or args.shift is not None:
            parser.error("--channel и --shift допустимы только в режиме shift")
        offset = (0, 0, 0)
    tolerance = 2 if args.mode == "dimmed" else 0
    try:
        with load_png(args.reference) as reference, load_png(args.capture) as capture:
            comparisons = [
                (coords, sample(reference, rx, ry), sample(capture, x, y))
                for coords in args.sample for rx, ry, x, y in [coords]
            ]
    except (OSError, ValueError, Image.DecompressionBombError) as error:
        if args.json:
            print(json.dumps({"status": "not_checked", "error": str(error)}, ensure_ascii=False))
        else:
            print(f"Проверка не выполнена: {error}", file=sys.stderr)
        return 2

    passed = True
    samples = []
    for (rx, ry, x, y), expected, actual in comparisons:
        shifts = [tuple(b - a for a, b in zip(ref, png))
                  for ref, png in zip(expected, actual)]
        errors = [tuple(abs(value - target) for value, target in zip(shift, offset))
                  for shift in shifts]
        deltas = tuple(max(map(abs, values)) for values in zip(*shifts))
        residuals = tuple(map(max, zip(*errors)))
        ok = max(residuals) <= tolerance
        passed &= ok
        if args.json:
            samples.append({
                "reference_center": [rx, ry],
                "capture_center": [x, y],
                "reference_rgb": expected,
                "capture_rgb": actual,
                "max_abs_delta_rgb": deltas,
                "max_abs_error_rgb": residuals,
                "matched": ok,
            })
            continue
        print(f"({rx}, {ry}) → ({x}, {y}): центр RGB {expected[12]} → {actual[12]}, "
              f"макс. |ΔRGB| {deltas}, допуск {tolerance}: {'совпало' if ok else 'расхождение'}")
        if args.mode == "shift":
            print(f"  Ожидаемый ΔRGB {offset}; макс. ошибка относительно сдвига {residuals}")
        if not ok:
            worst = max(range(len(errors)), key=lambda i: max(errors[i]))
            dy, dx = divmod(worst, 5)
            print(f"  Наибольшее отклонение: ({rx + dx - 2}, {ry + dy - 2}) → "
                  f"({x + dx - 2}, {y + dy - 2}), RGB {expected[worst]} → {actual[worst]}")
    if args.json:
        print(json.dumps({
            "status": "matched" if passed else "mismatch",
            "mode": args.mode,
            "expected_delta_rgb": offset,
            "tolerance": tolerance,
            "samples": samples,
        }, ensure_ascii=False))
    return 0 if passed else 1


if __name__ == "__main__":
    # An interactive Windows console handles Unicode; redirected streams may
    # otherwise use an ANSI code page that cannot encode this report.
    sys.stdout.reconfigure(encoding="utf-8", errors="backslashreplace")
    sys.stderr.reconfigure(encoding="utf-8", errors="backslashreplace")
    sys.exit(main())
