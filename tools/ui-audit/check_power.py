"""Reject the removed three-dot indicator in actual client frames."""
from pathlib import Path
from PIL import Image

OUT = Path(__file__).resolve().parents[2] / "target/ui-review/power"


def marks(pixels, color):
    # Work in the original three-dot strip plus a margin to see the whole
    # shape. The continuous reflection on the bevel can cross all three
    # sample boxes. A compact foreground dot has both height and width.
    points = {(x, y) for y in range(310, 337) for x in range(200, 247)
              if max(abs(c-r) for c, r in zip(color, pixels[x, y][:3])) < 48}
    counts = [0, 0, 0]
    while points:
        todo = [points.pop()]
        cluster = []
        while todo:
            x, y = todo.pop()
            cluster.append((x, y))
            for u in range(x-1, x+2):
                for v in range(y-1, y+2):
                    if (u, v) in points:
                        points.remove((u, v))
                        todo.append((u, v))
        xs, ys = zip(*cluster)
        width, height = max(xs)-min(xs)+1, max(ys)-min(ys)+1
        if width > 10 or height < 2 or width > 3*height:
            continue
        for i, x0 in enumerate((215, 223, 231)):
            counts[i] += sum(abs(x-x0) <= 3 and 316 <= y <= 332 for x, y in cluster)
    return counts


def verify():
    # Keep the detector honest against both a glint and the removed dots.
    reference = Image.new("RGB", (250, 340))
    probe = reference.load()
    white = (255, 255, 255)
    for x in range(207, 240):
        probe[x, 326] = white
    assert marks(probe, white) == [0, 0, 0]
    for x0 in (215, 223, 231):
        for x in range(x0-1, x0+2):
            for y in range(321, 324):
                probe[x, y] = white
    assert marks(probe, white) == [9, 9, 9]
    states = {"idle": (255,255,255), "hold": (255,255,255),
              "starting": (255,138,22), "online": (178,255,0),
              "stop": (255,138,22), "fault": (255,72,81)}
    for name,color in states.items():
        with Image.open(OUT/(name+".png")) as im:
            assert im.size == (448,926), (name, im.size)
            # The area below the sign may contain translucent motes, never
            # high-contrast foreground marks. The rim must still be visible.
            assert sum(max(abs(c-r) for c,r in zip(color,im.getpixel((x,y))[:3]))<66
                for y in range(150,382) for x in range(107,339)
                if 82**2<(x-223)**2+(y-266)**2<110**2)>75,name
            counts = marks(im.load(), color)
            assert max(counts)<3, (name,counts)
            print(name,counts)


if __name__ == '__main__':
    verify()
