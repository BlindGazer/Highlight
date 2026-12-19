"""Сверка готовых изображений без запуска приложения или «Ножниц».
Нужны три отдельных локальных файла: эталон всего монитора (с пометками и
вуалью, без UI), PNG от камеры и PNG выделенной сочетанием клавиш области.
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


def compare_routes(scene, camera, keyboard, rect):
    scene = opaque_rgb(scene)
    return [mismatch(scene, camera), mismatch(reference_crop(scene, rect), keyboard)]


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
    from io import BytesIO
    file = BytesIO()
    scene.save(file, 'PNG')
    file.seek(0)
    rect = (2, 3, 12, 10)
    with Image.open(file, formats=['PNG']) as camera:
        if any(compare_routes(scene, camera, capture, rect)):
            raise RuntimeError('Полный PNG и выделение должны совпасть с разными областями')
        if not all(compare_routes(scene, capture, camera, rect)):
            raise RuntimeError('Подмена камеры выделением или выделения полным кадром не обнаружена')
    transparent = scene.convert('RGBA')
    transparent.putpixel((0, 0), (*pixel(0, 0), 0))
    try:
        compare_routes(scene, transparent, capture, rect)
    except ValueError:
        pass
    else:
        raise RuntimeError('Незаметная при сравнении RGB прозрачность не обнаружена')
    print('Сверка полного PNG и выделенной области прошла в памяти. Ножницы не запускались.')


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
            scene = stack.enter_context(load_png(args.reference))
            camera = stack.enter_context(load_png(args.camera))
            keyboard = stack.enter_context(load_png(args.keyboard))
            results = compare_routes(scene, camera, keyboard, args.rect)
    except (OSError, ValueError, Image.DecompressionBombError) as exc:
        print(f'Проверка не выполнена: {exc}', file=sys.stderr)
        return 2
    for name, success, result in zip(('Камера', 'Клавиатура'),
            ('PNG совпадает со всем монитором эталона', 'PNG совпадает с выделенной областью эталона'), results):
        print(f'{name}: {result or success}')
    return int(any(results))


if __name__ == '__main__':
    sys.stdout.reconfigure(encoding='utf-8', errors='backslashreplace')
    sys.stderr.reconfigure(encoding='utf-8', errors='backslashreplace')
    sys.exit(main())
