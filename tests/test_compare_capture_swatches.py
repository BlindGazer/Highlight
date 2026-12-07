import json
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib
from pathlib import Path

from PIL import Image


class CompareCaptureSwatchesTest(unittest.TestCase):
    def test_shift_requires_exact_direction_and_channel_for_every_pixel(self):
        with tempfile.TemporaryDirectory(prefix="highlight-swatches-") as directory:
            ref, cap = (Path(directory) / name for name in ("reference.png", "capture.png"))
            base = (60, 90, 120)
            Image.new("RGB", (5, 5), base).save(ref)
            script = Path(__file__).with_name("compare_capture_swatches.py")
            argv = [sys.executable, str(script), str(ref), str(cap),
                    "--sample", "2", "2", "2", "2", "--json"]

            def run(status, *options):
                result = subprocess.run([*argv, *options], capture_output=True,
                                        encoding="utf-8", check=False)
                self.assertEqual(result.returncode, status, (result.stdout, result.stderr))
                return json.loads(result.stdout) if result.stdout else None

            for index, channel in enumerate("RGB"):
                for delta in (-3, 3):
                    with self.subTest(channel=channel, delta=delta):
                        offset = [delta if i == index else 0 for i in range(3)]
                        rgb = tuple(value + shift for value, shift in zip(base, offset))
                        image = Image.new("RGB", (5, 5), rgb)
                        image.save(cap)
                        options = ("--mode", "shift", "--channel", channel, "--shift", str(delta))
                        report = run(0, *options)
                        self.assertEqual(report["status"], "matched")
                        self.assertEqual(report["expected_delta_rgb"], offset)
                        self.assertEqual(report["tolerance"], 0)
                        sample, = report["samples"]
                        self.assertEqual(sample["max_abs_error_rgb"], [0, 0, 0])

                        for wrong_index, deviation in [(index, -2 * delta), ((index + 1) % 3, 1)]:
                            wrong = list(rgb)
                            wrong[wrong_index] += deviation
                            image.putpixel((4, 0), tuple(wrong))
                            image.save(cap)
                            report = run(1, *options)
                            self.assertEqual(report["status"], "mismatch")
                            error = [abs(deviation) if i == wrong_index else 0 for i in range(3)]
                            self.assertEqual(report["samples"][0]["max_abs_error_rgb"], error)

            self.assertIsNone(run(2, "--mode", "shift", "--channel", "R"))
            self.assertIsNone(run(2, "--mode", "exact", "--shift", "3"))

    def test_json_records_all_pixels_and_preserves_exit_codes(self):
        with tempfile.TemporaryDirectory(prefix="highlight-swatches-") as directory:
            ref = Path(directory) / "reference.png"
            cap = Path(directory) / "capture.png"
            reference = Image.new("RGB", (7, 7), (30, 60, 90))
            capture = Image.new("RGB", (8, 8), (30, 60, 90))
            reference.save(ref)
            script = Path(__file__).with_name("compare_capture_swatches.py")
            argv = [sys.executable, str(script), str(ref), str(cap), "--mode", "dimmed",
                    "--sample", "3", "3", "4", "4", "--json"]

            def run(status):
                result = subprocess.run(argv, capture_output=True, encoding="utf-8", check=False)
                self.assertEqual(result.returncode, status, (result.stdout, result.stderr))
                return json.loads(result.stdout)

            capture.putpixel((3, 6), (28, 61, 90))
            capture.save(cap)
            report = run(0)
            self.assertEqual((report["status"], report["mode"], report["tolerance"]),
                             ("matched", "dimmed", 2))
            sample, = report["samples"]
            self.assertEqual(sample["reference_center"], [3, 3])
            self.assertEqual(sample["capture_center"], [4, 4])
            self.assertEqual(sample["reference_rgb"], [[30, 60, 90]] * 25)
            expected = [[30, 60, 90]] * 25
            expected[21] = [28, 61, 90]
            self.assertEqual(sample["capture_rgb"], expected)
            self.assertEqual(sample["max_abs_delta_rgb"], [2, 1, 0])
            self.assertTrue(sample["matched"])

            capture.putpixel((3, 6), (27, 61, 90))
            capture.save(cap)
            report = run(1)
            self.assertEqual(report["status"], "mismatch")
            self.assertFalse(report["samples"][0]["matched"])

            Image.new("RGBA", (8, 8), (30, 60, 90, 254)).save(cap)
            self.assertEqual(run(2)["status"], "not_checked")

    def test_cli_reports_tolerances_and_invalid_input(self):
        with tempfile.TemporaryDirectory(prefix="highlight-swatches-") as directory:
            ref = Path(directory) / "reference.png"
            cap = Path(directory) / "capture.png"
            rgb = (100, 120, 140)
            Image.new("RGB", (9, 9), rgb).save(ref)
            script = Path(__file__).with_name("compare_capture_swatches.py")

            def check(status, mode="exact", samples=((4, 4, 5, 5),)):
                args = [sys.executable, str(script), str(ref), str(cap), "--mode", mode]
                for coordinates in samples:
                    args.extend(["--sample", *map(str, coordinates)])
                result = subprocess.run(args, check=False, capture_output=True, encoding="utf-8")
                self.assertEqual(result.returncode, status, (result.stdout, result.stderr))
                return result.stdout

            Image.new("RGB", (11, 11), rgb).save(cap)
            report = check(0, samples=((4, 4, 5, 5), (3, 3, 4, 4)))
            self.assertEqual(report.count("совпало"), 2)
            changed = Image.new("RGB", (11, 11), rgb)
            changed.putpixel((3, 3), (102, 118, 140))
            changed.save(cap)
            check(1)
            self.assertIn("(2, 2, 0)", check(0, "dimmed"))
            changed.putpixel((7, 7), (100, 120, 143))
            changed.save(cap)
            report = check(1, "dimmed")
            self.assertIn("(2, 2, 3)", report)
            self.assertIn("(6, 6) → (7, 7), RGB (100, 120, 140) → (100, 120, 143)", report)
            check(2, samples=((4, 4, 9, 5),))
            Image.new("RGBA", (11, 11), (*rgb, 255)).save(cap)
            check(0)
            Image.new("RGBA", (11, 11), (*rgb, 254)).save(cap)
            check(2)
            Image.new("RGB", (11, 11), rgb).save(cap, transparency=rgb)
            check(2)
            Image.new("RGB", (11, 11), rgb).save(cap, format="BMP")
            check(2)

            def chunk(kind, data):
                return (struct.pack(">I", len(data)) + kind + data
                        + struct.pack(">I", zlib.crc32(kind + data)))

            # This is a valid 16-bit truecolor PNG, not an 8-bit image with a bad header.
            ihdr = struct.pack(">IIBBBBB", 11, 11, 16, 2, 0, 0, 0)
            row = b"\0" + struct.pack(">HHH", *(v * 257 for v in rgb)) * 11
            cap.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr)
                            + chunk(b"IDAT", zlib.compress(row * 11)) + chunk(b"IEND", b""))
            with Image.open(cap) as image:
                self.assertEqual(image.getpixel((5, 5)), rgb)
            check(2)


if __name__ == "__main__":
    unittest.main()
