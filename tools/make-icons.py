"""Рисует значки программы: pip install cairocffi pillow && python3 tools/make-icons.py"""

import io
import math

import cairocffi as cairo
from PIL import Image

ASSETS = "crates/app/assets"
SIZES = [256, 128, 64, 48, 40, 32, 24, 20, 16]

NAVY = [(0.106, 0.227, 0.420), (0.055, 0.129, 0.263)]
GREEN = [(0.129, 0.710, 0.478), (0.055, 0.510, 0.353)]
GRAY = [(0.518, 0.549, 0.596), (0.376, 0.408, 0.455)]


def draw(size, colors):
    """Циферблат, сдвинутый стрелками на другой час: смена пояса вместе с VPN."""
    surface = cairo.ImageSurface(cairo.FORMAT_ARGB32, size, size)
    context = cairo.Context(surface)
    context.scale(size, size)

    radius = 0.23
    context.new_sub_path()
    for x, y, start in [(1 - radius, radius, -90), (1 - radius, 1 - radius, 0), (radius, 1 - radius, 90), (radius, radius, 180)]:
        context.arc(x, y, radius, math.radians(start), math.radians(start + 90))
    context.close_path()
    gradient = cairo.LinearGradient(0, 0, 0, 1)
    gradient.add_color_stop_rgb(0, *colors[0])
    gradient.add_color_stop_rgb(1, *colors[1])
    context.set_source(gradient)
    context.fill()

    small = size <= 24
    context.set_source_rgb(1, 1, 1)
    context.set_line_cap(cairo.LINE_CAP_ROUND)
    context.set_line_join(cairo.LINE_JOIN_ROUND)
    context.set_line_width(0.1 if small else 0.075)
    context.arc(0.5, 0.5, 0.3, 0, 2 * math.pi)
    context.stroke()
    context.move_to(0.5, 0.33)
    context.line_to(0.5, 0.5)
    context.line_to(0.62, 0.57)
    context.stroke()

    buffer = io.BytesIO()
    surface.write_to_png(buffer)
    return Image.open(buffer).convert("RGBA")


def save(name, colors):
    images = [draw(size, colors) for size in SIZES]
    images[0].save(f"{ASSETS}/{name}.ico", sizes=[(size, size) for size in SIZES], append_images=images[1:])


save("app", NAVY)
save("connected", GREEN)
save("disconnected", GRAY)
