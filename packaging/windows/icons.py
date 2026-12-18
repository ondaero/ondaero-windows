#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 zickrian
"""Ondaero's icon (ondaero.svg: the Ondaero mark, white on its dark rounded square; ondaero-small.svg, the mark larger,
for 48 px and less) as Windows wants it: ondaero.ico, the program's icon at every size Explorer, the taskbar and
Settings ask for (each drawn at its own size, not scaled down from one); the notification area's mark alone, white for
a dark taskbar and dark for a light one (tray-dark.svg, tray-light.svg: tray-dark.ico, tray-light.ico); the identity
package's pictures (identity/Assets), and the setup's (wizard/); and the picture at the top of the GNOME extension's
About page (gnome-extension/isle-logo.png). The SVGs come from the brand's master (ondaero-mark.svg). Run again when
the icon changes: python3 icons.py

Needs GdkPixbuf with its SVG loader (librsvg) through PyGObject; on GNOME they are there already."""

import pathlib
import struct

import gi

gi.require_version('GdkPixbuf', '2.0')
from gi.repository import GdkPixbuf  # noqa: E402

HERE = pathlib.Path(__file__).resolve().parent
# The sizes Windows draws a program's icon at, 100% to 400% (16 to 64), the larger views' (96, 128) and the large one
# (256).
ICON_SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
# Up to this size the mark is drawn larger on its square (ondaero-small.svg), so it still reads.
SMALL = 48
# The notification area's, 100% to 400%.
TRAY_SIZES = [16, 20, 24, 32, 40, 48, 64]
# The identity package's: its logo (StoreLogo), and the tile and list pictures its manifest names.
ASSETS = {'StoreLogo.png': 50, 'Square150x150Logo.png': 150, 'Square44x44Logo.png': 44}
# The GNOME extension's About page shows it 56 px square: drawn larger, sharp at a 200% scale.
GNOME_LOGO = (HERE.parent.parent / 'gnome-extension' / 'isle-logo.png', 128)
# The setup's (ondaero.iss), at each scale its wizard is drawn at, 100% to 250% (Inno Setup's own sizes): the small
# picture at the top of each page, square, and the large one beside its last page, 164:314 (the icon in its middle,
# on nothing: the wizard's own light or dark shows around it; its dark square shows on either).
WIZARD_SMALL = [58, 77, 97, 116, 124, 143, 159]
WIZARD_LARGE = [(202, 386), (269, 515), (336, 643), (403, 772), (430, 824), (498, 953), (534, 1022)]


def render(size, name=None):
    """The icon (or the SVG `name`) drawn `size` pixels square (RGBA, straight alpha)."""
    name = name or ('ondaero-small.svg' if size <= SMALL else 'ondaero.svg')
    return GdkPixbuf.Pixbuf.new_from_file_at_size(str(HERE / name), size, size)


def png(pixbuf):
    ok, data = pixbuf.save_to_bufferv('png', [], [])
    if not ok:
        raise RuntimeError('PNG not written')
    return bytes(data)


def bitmap(pixbuf):
    """A 32-bit DIB as an icon holds it: BGRA rows from the bottom up, then a 1-bit AND mask (all clear: the
    alpha says it all)."""
    size = pixbuf.get_width()
    stride = pixbuf.get_rowstride()
    data = pixbuf.get_pixels()
    rows = []
    for y in reversed(range(size)):
        row = bytearray()
        for x in range(size):
            r, g, b, a = data[y * stride + 4 * x:y * stride + 4 * x + 4]
            row += bytes((b, g, r, a))
        rows.append(bytes(row))
    mask_stride = ((size + 31) // 32) * 4
    header = struct.pack('<IiiHHIIiiII', 40, size, size * 2, 1, 32, 0, size * size * 4 + mask_stride * size,
                         0, 0, 0, 0)
    return header + b''.join(rows) + bytes(mask_stride * size)


def ico(path, sizes=ICON_SIZES, name=None):
    """An .ico of `name` (the icon when None): each size as a bitmap, the 256 one as a PNG (as Windows' own icons
    are)."""
    images = [(size, png(render(size, name)) if size >= 256 else bitmap(render(size, name))) for size in sizes]
    offset = 6 + 16 * len(images)
    directory = struct.pack('<HHH', 0, 1, len(images))
    blobs = b''
    for size, blob in images:
        side = 0 if size >= 256 else size
        directory += struct.pack('<BBBBHHII', side, side, 0, 0, 1, 32, len(blob), offset + len(blobs))
        blobs += blob
    path.write_bytes(directory + blobs)


def main():
    ico(HERE / 'ondaero.ico')
    for look in ('dark', 'light'):
        ico(HERE / f'tray-{look}.ico', TRAY_SIZES, f'tray-{look}.svg')
    path, size = GNOME_LOGO
    path.write_bytes(png(render(size)))
    assets = HERE / 'identity' / 'Assets'
    assets.mkdir(parents=True, exist_ok=True)
    for name, size in ASSETS.items():
        (assets / name).write_bytes(png(render(size)))
    wizard = HERE / 'wizard'
    wizard.mkdir(exist_ok=True)
    for size in WIZARD_SMALL:
        (wizard / f'small-{size}.png').write_bytes(png(render(size)))
    for width, height in WIZARD_LARGE:
        (wizard / f'large-{width}.png').write_bytes(png(centred(width, height)))


def centred(width, height):
    """The icon, half as wide as the picture, in the middle of a clear `width` by `height` picture."""
    canvas = GdkPixbuf.Pixbuf.new(GdkPixbuf.Colorspace.RGB, True, 8, width, height)
    canvas.fill(0)
    side = width // 2
    render(side).copy_area(0, 0, side, side, canvas, (width - side) // 2, (height - side) // 2)
    return canvas


if __name__ == '__main__':
    main()
