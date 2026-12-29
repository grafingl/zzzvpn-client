"""Check the reflection itself, away from labels, hover fills and glyphs."""
from PIL import Image


def verify(stem, folder, state, controls):
    def image(key):
        return Image.open(folder / f"{key}.png").convert("RGB")

    def edge(key, x, *ys, scale=1, on=True):
        frame = image(key)
        # A white reflection raises all three channels, unlike a yellow fill.
        # Centred hovers may legitimately choose either long side.
        peak = max(
            min(frame.getpixel((i, j)))
            for y in ys
            for i in range((x - 6) * scale, (x + 6) * scale)
            for j in range((y - 4) * scale, (y + 4) * scale)
        )
        assert (peak > 100 if on else peak < 80), (key, x, ys, peak)

    if stem == "profile-hover":
        state("rest", "viewport=[902.0 602.0]", "section=Some(Connection)", "protection=Unknown")
        for key in ("near", "far", "bottom", "selected", "diagnostics", "toggle", "returned",
                    "reduced", "reduced-out", "no-physics", "light-off", "light-on"):
            state(key, "mode=Tun", "toggles=0")
            assert controls(key) == controls("rest"), key
        for key, x, away in (("near", 710, 796), ("far", 796, 710)):
            edge(key, x, 189)
            edge(key, away, 189, on=False)
        edge("bottom", 764, 229)
        edge("bottom", 764, 189, on=False)
        edge("selected", 571, 192)
        edge("diagnostics", 782, 277)
        edge("toggle", 816, 343)
        for key in ("rest", "returned", "reduced-out"):
            edge(key, 773, 189, on=False)
        for key in ("reduced", "no-physics"):
            edge(key, 773, 189)
        # Light colours are bright everywhere except on the black border.
        # Look for a local bright spot within that border at the cursor.
        for key, on in (("light-off", False), ("light-on", True)):
            state(key, "light=true")
            frame = image(key)
            contrast = max(
                min(frame.getpixel((773, y))) - max(min(frame.getpixel((x, y))) for x in (745, 801))
                for y in range(185, 194)
            )
            assert (contrast > 80 if on else contrast < 10), (key, contrast)
        return

    for key in ("rest", "ordinary", "double", "nav"):
        state(key, "double=false", "mode=Tun")
        assert controls(key) == controls("rest"), key
    edge("ordinary", 113, 457)
    edge("double", 352, 457)
    edge("nav", 158, 844)
    edge("quick-proxy", 207, 729, 764)
    edge("quick-kill", 242, 729, 764)
    assert controls("list") == controls("row") == controls("star")
    edge("row", 219, 358)
    edge("list", 219, 358, on=False)
    edge("star", 359, 307)
    for key in ("proxy", "tun", "tun-200", "proxy-200"):
        state(key, "mode=Proxy", "section=Some(Connection)")
    assert controls("proxy") == controls("tun")
    edge("proxy", 131, 212, 257, on=False)
    edge("tun", 131, 212, 257)
    state("tun-200", "ppp=2.00")
    edge("tun-200", 131, 212, 257, scale=2)
    edge("proxy-200", 315, 216, 253, scale=2)
