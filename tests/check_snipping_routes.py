"""Сверка готовых PNG, не запуск «Ножниц». Нужны три отдельных локальных файла:
эталон собственной сцены (с пометками и нужной вуалью, без UI), затем два
неизменённых результата одного выделения: камера и клавиатура соответственно.
Эталон должен быть независим от результатов; происхождение файлов проверяет
оператор. Сравнение строгое: одинаковое пространство RGB, без масштабирования.
"""

import argparse
from contextlib import ExitStack
from pathlib import Path
import sys

from PIL import Image, ImageChops
from compare_capture_swatches import load_png


def reference_crop(scene, rect):
    left, top, right, bottom = rect
    if not (0 <= left < right <= scene.width and 0 <= top < bottom <= scene.height):
        raise ValueError('Прямоугольник пуст или выходит за пределы эталона')
    return scene.crop(rect)


def opaque_rgb(image):
    if image.mode == 'RGBA' and image.getchannel('A').getextrema() != (255, 255):
        raise ValueError('Прозрачный пиксель в сравниваемой области')
    return image.convert('RGB')


def mismatch(expected, capture):
    if capture.size != expected.size:
        return f'размер {capture.size}, ожидался {expected.size}'
    difference = ImageChops.difference(expected, opaque_rgb(capture)).getbbox()
    if difference:
        return f'границы отличающихся пикселей внутри снимка: {difference}'
    return None


def self_test():
    # Coordinate-coded neutral background with a small two-tone markup layer.
    def pixel(x, y):
        if 4 <= x < 8 and 4 <= y < 7:
            return (80, 60, 30) if y == 4 else (90, 70, 40)
        return (48 + x, 64 + y, 80)

    scene = Image.new('RGB', (16, 12))
    scene.putdata([pixel(x, y) for y in range(12) for x in range(16)])
    expected = reference_crop(scene, (2, 3, 12, 10))
    capture = Image.new('RGB', (10, 7))
    capture.putdata([pixel(x + 2, y + 3) for y in range(7) for x in range(10)])
    dirty = capture.copy()
    dirty.putpixel((9, 6), (255, 0, 0))
    for image, should_match in ((capture, True), (capture.convert('RGBA'), True),
                                (scene.crop((3, 3, 13, 10)), False),
                                (scene.crop((2, 3, 13, 10)), False), (dirty, False)):
        if (mismatch(expected, image) is None) != should_match:
            raise RuntimeError('Ошибка самопроверки сравнения')
    print('Синтетическая проверка размеров, сдвига и одного изменённого пикселя пройдена. Ножницы не запускались.')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--self-test', action='store_true', help='Только синтетические данные в памяти')
    for key in ('reference', 'camera', 'keyboard'):
        parser.add_argument('--' + key, type=Path)
    parser.add_argument('--rect', type=int, nargs=4, metavar=('LEFT', 'TOP', 'RIGHT', 'BOTTOM'),
                        help='Пиксели эталона с нуля, правая и нижняя границы не включены')
    args = parser.parse_args()
    paths = (args.reference, args.camera, args.keyboard)
    if args.self_test and not any((*paths, args.rect)):
        self_test()
        return 0
    if args.self_test or not all((*paths, args.rect)):
        parser.error('Выберите --self-test или укажите три файла и --rect')
    try:
        if any(path.samefile(old) for i, path in enumerate(paths) for old in paths[:i]):
            raise ValueError('Нужны три разных файла')
        with ExitStack() as stack:
            scene, camera, keyboard = [stack.enter_context(load_png(path)) for path in paths]
            expected = opaque_rgb(reference_crop(scene, args.rect))
            results = [mismatch(expected, route) for route in (camera, keyboard)]
    except (OSError, ValueError, Image.DecompressionBombError) as exc:
        print(f'Проверка не выполнена: {exc}', file=sys.stderr)
        return 2
    for name, result in zip(('Камера', 'Клавиатура'), results):
        print(f'{name}: {result or "PNG совпадает с областью эталона"}')
    return int(any(results))


if __name__ == '__main__':
    sys.stdout.reconfigure(encoding='utf-8', errors='backslashreplace')
    sys.stderr.reconfigure(encoding='utf-8', errors='backslashreplace')
    sys.exit(main())
