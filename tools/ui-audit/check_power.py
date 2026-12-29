"""Reject the removed three-dot indicator in actual client frames."""
from pathlib import Path
from PIL import Image

OUT = Path(__file__).resolve().parents[2] / "target/ui-review/power"


def verify():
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
            pixels=im.load()
            counts=[]
            for x0 in (215,223,231):
                counts.append(sum(
                    max(abs(c-r) for c,r in zip(color,pixels[x,y][:3]))<48
                    for y in range(316,333) for x in range(x0-3,x0+4)
                ))
            assert max(counts)<3, (name,counts)
            print(name,counts)


if __name__ == '__main__':
    verify()
