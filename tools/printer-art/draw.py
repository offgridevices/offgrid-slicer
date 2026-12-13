#!/usr/bin/env python3
"""Our own drawings of the resin printers, written as SVG.

Each drawing is placed by hand, shape by shape, from each printer's
published proportions and the look of its parts (lid colour, base, screen
position, build plate). Nothing is traced, filtered or vectorised from any
photo, and no maker's logo is drawn: model names appear only as plain text.

One style for all (semi-realistic): a see-through tinted lid with the
machine inside, soft glare, brushed or matte bases, a lit screen and a soft
shadow. Nothing in a drawing depends on the app's theme: the rim is a mid
grey that reads on light and dark cards alike, the shadow is black at low
opacity, so one set of pictures serves both themes.

    python3 tools/printer-art/draw.py        # writes assets/printers/drawn/*.svg
    python3 tools/printer-art/render.py      # renders them to PNG at 1x, 2x, 3x

Standard library only.
"""

import pathlib

OUT = pathlib.Path(__file__).resolve().parents[2] / "assets" / "printers" / "drawn"

# The rim round each printer and its shadow: the same in both themes.
RIM = "rgba(128,128,128,0.55)"
SHADOW = "rgba(0,0,0,0.34)"
FONT = "Helvetica Neue, Helvetica, Arial, sans-serif"


def attrs(**kw):
    return " ".join(f'{k.rstrip("_").replace("_", "-")}="{v}"' for k, v in kw.items())


class Page:
    """A 240 x 240 drawing in a printer's own units (y down), the printer
    standing on y = `bottom`, scaled to fit and centred."""

    def __init__(self, x0, x1, top, bottom):
        self.x0, self.top = x0, top
        self.k = min(224.0 / (bottom - top), 226.0 / (x1 - x0))
        self.ox = 120.0 - (x1 - x0) * self.k / 2
        self.oy = 232.0 - (bottom - top) * self.k
        self.body, self.defs = [], []

    def X(self, x):
        return self.ox + (x - self.x0) * self.k

    def Y(self, y):
        return self.oy + (y - self.top) * self.k

    def pts(self, ps):
        return " ".join(f"{self.X(x):.2f},{self.Y(y):.2f}" for x, y in ps)

    def add(self, s):
        self.body.append(s)

    def poly(self, ps, **kw):
        self.add(f'<polygon points="{self.pts(ps)}" {attrs(**kw)}/>')

    def rect(self, x0, y0, x1, y1, r=0.0, **kw):
        self.add(
            f'<rect x="{self.X(x0):.2f}" y="{self.Y(y0):.2f}" width="{(x1 - x0) * self.k:.2f}" '
            f'height="{(y1 - y0) * self.k:.2f}" rx="{r * self.k:.2f}" {attrs(**kw)}/>'
        )

    def line(self, x0, y0, x1, y1, w=0.6, **kw):
        kw.setdefault("stroke", "#000")
        self.add(
            f'<line x1="{self.X(x0):.2f}" y1="{self.Y(y0):.2f}" x2="{self.X(x1):.2f}" '
            f'y2="{self.Y(y1):.2f}" stroke-width="{w}" {attrs(**kw)}/>'
        )

    def circle(self, x, y, r, **kw):
        self.add(f'<circle cx="{self.X(x):.2f}" cy="{self.Y(y):.2f}" r="{r * self.k:.2f}" {attrs(**kw)}/>')

    def text(self, x, y, s, size, **kw):
        self.add(
            f'<text x="{self.X(x):.2f}" y="{self.Y(y):.2f}" font-size="{size * self.k:.2f}" '
            f'font-family="{FONT}" text-anchor="middle" {attrs(**kw)}>{s}</text>'
        )

    def grad(self, gid, stops, x2=0, y2=1, x1=0, y1=0):
        s = "".join(
            f'<stop offset="{o}" stop-color="{c}" stop-opacity="{a}"/>' for o, c, a in stops
        )
        self.defs.append(
            f'<linearGradient id="{gid}" x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}">{s}</linearGradient>'
        )
        return f"url(#{gid})"

    def clip(self, cid, ps):
        self.defs.append(f'<clipPath id="{cid}"><polygon points="{self.pts(ps)}"/></clipPath>')

    def group(self, inner, **kw):
        self.add(f"<g {attrs(**kw)}>{''.join(inner)}</g>")

    def svg(self, title):
        return (
            '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 240 240" width="240" height="240">'
            f"<title>{title}</title><defs>{''.join(self.defs)}</defs>{''.join(self.body)}</svg>\n"
        )


# ----- parts every printer shares ---------------------------------------------


def shadow(p, x0, x1, y):
    """A soft shadow under the printer and a darker one where it stands."""
    p.defs.append(
        '<filter id="blur" x="-30%" y="-300%" width="160%" height="700%">'
        '<feGaussianBlur stdDeviation="3.2"/></filter>'
    )
    cx, rx = (p.X(x0) + p.X(x1)) / 2, (p.X(x1) - p.X(x0)) / 2
    p.add(f'<ellipse cx="{cx:.2f}" cy="{p.Y(y) - 1:.2f}" rx="{rx * 1.08:.2f}" ry="5.5" '
          f'fill="{SHADOW}" filter="url(#blur)"/>')
    p.add(f'<ellipse cx="{cx:.2f}" cy="{p.Y(y) - 0.6:.2f}" rx="{rx * 0.92:.2f}" ry="1.6" fill="{SHADOW}"/>')


def glare(p, lid, bands):
    """Soft diagonal reflections on the lid, clipped to it: each band
    (top-left x, top-right x, bottom-left x, bottom-right x, top y,
    bottom y, strength)."""
    g = p.grad("glare", [(0, "#fff", 0.32), (0.6, "#fff", 0.07), (1, "#fff", 0)], x1=1, y1=0, x2=0, y2=1)
    p.clip("lidclip", lid)
    inner = []
    for a, b, c, d, y0, y1, s in bands:
        inner.append(f'<polygon points="{p.pts([(a, y0), (b, y0), (d, y1), (c, y1)])}" '
                     f'fill="{g}" opacity="{s}"/>')
    p.group(inner, clip_path="url(#lidclip)")


def screen(p, bezel, display, tiles=True, r=3.0):
    """A touch screen: black glass, a lit display with soft tiles, a glare."""
    bx0, by0, bx1, by1 = bezel
    x0, y0, x1, y1 = display
    p.rect(bx0, by0, bx1, by1, r=r, fill="#0D0E10")
    p.rect(bx0, by0, bx1, by1, r=r, fill="none", stroke="rgba(255,255,255,0.14)", stroke_width=0.5)
    scr = p.grad("scr", [(0, "#2B3B50", 1), (1, "#0E1319", 1)], x2=1, y2=1)
    p.rect(x0, y0, x1, y1, r=r * 0.4, fill=scr)
    if tiles:
        gap = (x1 - x0) * 0.06
        tw, th = (x1 - x0 - 3 * gap) / 2, (y1 - y0 - 3 * gap) / 2
        marks = ["#E3E8EE", "#FF9A3D", "#E3E8EE", "#7FB58A"]
        for i in range(4):
            tx = x0 + gap + (i % 2) * (tw + gap)
            ty = y0 + gap + (i // 2) * (th + gap)
            p.rect(tx, ty, tx + tw, ty + th, r=r * 0.3, fill="#2D3A4B")
            cx, cy, m = tx + tw / 2, ty + th / 2, min(tw, th) * 0.22
            if i == 0:
                p.rect(cx - m, cy - m * 0.4, cx + m, cy, fill=marks[i])
                p.rect(cx - m * 0.18, cy - m * 1.2, cx + m * 0.18, cy - m * 0.4, fill=marks[i])
            elif i == 1:
                p.line(cx - m, cy - m, cx + m, cy + m, w=1.0, stroke=marks[i])
                p.line(cx - m, cy + m, cx + m, cy - m, w=1.0, stroke=marks[i])
            elif i == 2:
                p.circle(cx, cy, m * 0.7, fill="none", stroke=marks[i], stroke_width=0.9)
            else:
                p.line(cx - m, cy, cx + m, cy, w=0.9, stroke=marks[i])
                p.circle(cx - m, cy, m * 0.25, fill=marks[i])
    w = x1 - x0
    p.poly([(x0 + w * 0.35, y0), (x0 + w * 0.6, y0), (x0 + w * 0.3, y1), (x0 + w * 0.05, y1)],
           fill="rgba(255,255,255,0.06)")


def grille(p, x0, y0, x1, y1, step=4.0):
    """A dark speaker or vent grille: crossed fine lines on black."""
    p.rect(x0, y0, x1, y1, r=1.0, fill="#141416")
    cid = f"g{len(p.defs)}"
    p.clip(cid, [(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
    inner = []
    span = (x1 - x0) + (y1 - y0)
    t = -span
    while t < span:
        for dx in (1, -1):
            a = (x0 + t, y0) if dx == 1 else (x1 - t, y0)
            b = (a[0] + dx * (y1 - y0), y1)
            inner.append(f'<line x1="{p.X(a[0]):.2f}" y1="{p.Y(a[1]):.2f}" x2="{p.X(b[0]):.2f}" '
                         f'y2="{p.Y(b[1]):.2f}" stroke="#2C2C30" stroke-width="0.45"/>')
        t += step
    p.group(inner, clip_path=f"url(#{cid})")


def phrozen_lid_glass(p, lid, tint, strength):
    """An amber UV lid seen against light: bright where empty, the parts
    inside showing through it in deep orange."""
    g = p.grad("amber", [(0, tint, strength - 0.06), (1, tint, strength + 0.04)])
    p.poly(lid, fill=g)


# ----- Elegoo Saturn 4 Ultra (also the Saturn 4 Ultra 16K) -------------------
def saturn_4_ultra():
    """Front width 293 mm, height 487 mm. Smoky grey lid with a faceted top
    and a crease up its front; a silver base whose front folds into a
    chevron, with the touch screen on its right."""
    W, ZB, MID = 293.0, 160.0, 146.5
    p = Page(-6, W + 6, -487, 0)  # y = -z: z up in mm

    def q(ps):
        return [(x, -z) for x, z in ps]

    def poly(ps, **kw):
        p.poly(q(ps), **kw)

    def rect(x0, z0, x1, z1, r=0.0, **kw):
        p.rect(x0, -z1, x1, -z0, r=r, **kw)

    def line(x0, z0, x1, z1, w=0.6, **kw):
        p.line(x0, -z0, x1, -z1, w=w, **kw)

    lid = [(2, ZB), (2, 465), (22, 487), (271, 487), (291, 465), (291, ZB)]
    top_facet = [(22, 487), (271, 487), (291, 465), (MID, 422), (2, 465)]
    base_out = [(0, ZB), (293, ZB), (293, 16), (290, 13), (3, 13), (0, 16)]
    shadow(p, 0, W, 0)
    for x0 in (12, 251):
        rect(x0, 0, x0 + 30, 14, r=1.2, fill="#18191A")
    # the base: brushed silver in four facets round a chevron
    poly([(0, ZB), (MID, ZB), (MID, 46), (0, 101)],
         fill=p.grad("mL", [(0, "#D3D6D9", 1), (1, "#A4A7AB", 1)], x2=1, y2=1))
    poly([(MID, ZB), (293, ZB), (293, 101), (MID, 46)],
         fill=p.grad("mR", [(0, "#ABAEB2", 1), (1, "#85888C", 1)], x2=1, y2=1))
    poly([(0, 101), (MID, 46), (MID, 13), (3, 13), (0, 16)],
         fill=p.grad("lL", [(0, "#83868A", 1), (1, "#6A6D71", 1)], x2=1, y2=0))
    poly([(MID, 46), (293, 101), (293, 16), (290, 13), (MID, 13)],
         fill=p.grad("lR", [(0, "#5F6266", 1), (1, "#4C4F53", 1)], x2=1, y2=0))
    z = 24.0
    while z < ZB - 2:
        line(0, z, 293, z, w=0.3,
             stroke="rgba(255,255,255,0.07)" if int(z) % 2 else "rgba(0,0,0,0.06)")
        z += 2.6
    spec = p.grad("spec", [(0, "#fff", 0), (0.5, "#fff", 0.38), (1, "#fff", 0)], x2=1, y2=0)
    poly([(30, ZB), (78, ZB), (78, 72), (30, 90)], fill=spec, opacity="0.55")
    poly([(195, ZB), (225, ZB), (225, 83), (195, 72)], fill=spec, opacity="0.25")
    rect(0, 13, 293, 21, fill="#333538")
    poly([(142, ZB), (151, ZB), (151, 86), (MID, 76), (142, 86)], fill="#232528")
    line(151, ZB, 151, 86, w=0.5, stroke="rgba(255,255,255,0.25)")
    line(0, 101, MID, 46, stroke="rgba(255,255,255,0.35)")
    line(MID, 46, 293, 101, stroke="rgba(255,255,255,0.18)")
    line(0, ZB - 1.2, 293, ZB - 1.2, w=0.9, stroke="#F1F3F5")
    screen(p, (218, -147, 277, -50), (221.5, -142, 273.5, -55), r=3.5)
    poly(base_out, fill="none", stroke=RIM, stroke_width=0.9)
    # inside the lid: wall, decals, Z column, arm, plate, vat, camera
    poly(lid, fill=p.grad("wall", [(0, "#2C3034", 1), (1, "#15171A", 1)]))
    for x0, x1 in ((18, 126), (167, 275)):
        rect(x0, 176, x1, 452, r=1.5, fill="#32363A")
    for x0, z0, x1, z1 in ((71, 319, 88, 403), (151, 180, 168, 273)):
        p.clip(f"d{x0}", q([(x0, z0), (x1, z0), (x1, z1), (x0, z1)]))
        inner = []
        zz = z0 - (x1 - x0)
        while zz < z1:
            inner.append(f'<line x1="{p.X(x0):.2f}" y1="{p.Y(-zz):.2f}" x2="{p.X(x1):.2f}" '
                         f'y2="{p.Y(-(zz + x1 - x0)):.2f}" stroke="rgba(240,240,240,0.8)" stroke-width="1"/>')
            zz += 7
        p.group(inner, clip_path=f"url(#d{x0})")
    rect(131, 168, 141, 472, fill=p.grad("col", [(0, "#8E9296", 1), (0.45, "#EEF0F2", 1), (1, "#9A9EA2", 1)], x2=1, y2=0))
    rect(144.5, 168, 149.5, 472, fill="#7E8286")
    z = 172.0
    while z < 470:
        line(144.5, z, 149.5, z + 3, w=0.5, stroke="#5C6064")
        z += 6
    rect(116, 366, 178, 381, r=1, fill="#1C1E20")
    rect(70, 300, 228, 305, fill="#53575B")
    for px in (82, 104, 196, 218):
        rect(px - 2.5, 305, px + 2.5, 340, fill="#8A8E92")
    rect(52, 338, 241, 351, r=1.2, fill=p.grad("plate", [(0, "#D9DCDF", 1), (1, "#868A8E", 1)]))
    line(52, 350.5, 241, 350.5, stroke="rgba(255,255,255,0.5)")
    rect(12, ZB, 281, 212, r=1, fill=p.grad("vat", [(0, "#4A4E53", 1), (1, "#2C2F32", 1)]))
    line(12, 211, 281, 211, w=0.8, stroke="#6A6E72")
    for x0 in (6, 273):
        rect(x0, 203, x0 + 14, 222, r=1.2, fill="#141516")
    rect(239, 214, 261, 244, r=1.5, fill="#17181A")
    p.circle(250, -230, 5.6, fill="#3B4250")
    p.circle(250, -230, 2.4, fill="#0B0C0E")
    # the smoky lid over it all
    poly(lid, fill=p.grad("glass", [(0, "rgb(88,93,99)", 0.34), (1, "rgb(40,43,47)", 0.5)]))
    poly([(2, ZB), (2, 465), (MID, 422), (MID, ZB)], fill="rgba(255,255,255,0.05)")
    poly(top_facet, fill=p.grad("topf", [(0, "#3A3D41", 0.9), (1, "#16171A", 0.75)]))
    rect(8, ZB, 24, 465, fill=p.grad("edgeL", [(0, "#fff", 0.16), (1, "#fff", 0)], x2=1, y2=0))
    rect(2, ZB, 291, ZB + 14, fill=p.grad("ao", [(0, "#000", 0), (1, "#000", 0.55)]))
    glare(p, q(lid), [(175, 214, 27, 66, -487, -ZB, 1.0), (226, 236, 82, 92, -487, -ZB, 0.7)])
    line(MID, 422, MID, ZB, w=0.7, stroke="rgba(255,255,255,0.30)")
    poly([(2, 465), (MID, 422), (291, 465)], fill="none", stroke="rgba(255,255,255,0.30)", stroke_width=0.7)
    line(24, 486, 269, 486, stroke="rgba(255,255,255,0.35)")
    for x0, x1, hl in ((2, 8, 0.45), (285, 291, 0.2)):
        rect(x0, ZB, x1, 465, fill="#2A2C2F")
        line(x0 + 1, ZB, x0 + 1, 465, stroke=f"rgba(255,255,255,{hl})")
    for x0, x1 in ((-5, 2), (291, 298)):
        rect(x0, 349, x1, 382, r=1.2, fill="#141516")
    poly(lid, fill="none", stroke=RIM, stroke_width=0.9)
    return p.svg("Saturn 4 Ultra (our drawing)")


# ----- Phrozen Sonic Mighty Revo 16K and 14K ---------------------------------
def mighty_revo(model, tint):
    """The Revo body: an amber lid with chamfered top corners and angled
    side facets over a black base with a raised screen panel, side vents
    and a gold model badge. 16K and 14K differ in the lid's shade."""
    p = Page(226, 574, 50, 548)
    lid = [(265, 50), (535, 50), (564, 75), (564, 405), (236, 405), (236, 75)]
    shadow(p, 230, 570, 548)
    for x0 in (238, 544):
        p.rect(x0, 538, x0 + 18, 548, r=1.5, fill="#121214")
    # inside, seen against the light through the lid
    p.poly(lid, fill="#F3ECE2")
    p.poly([(262, 82), (538, 82), (538, 398), (262, 398)], fill="#CBBCA8")
    p.line(262, 82, 262, 398, w=0.5, stroke="#B9A88F")
    p.line(538, 82, 538, 398, w=0.5, stroke="#B9A88F")
    p.line(262, 82, 538, 82, w=0.5, stroke="#B9A88F")
    p.rect(348, 105, 452, 362, fill="#3F3A36")
    rail = p.grad("rail", [(0, "#9C968E", 1), (0.5, "#F2EEE8", 1), (1, "#A8A29A", 1)], x2=1, y2=0)
    for x0 in (355, 428):
        p.rect(x0, 110, x0 + 17, 360, fill=rail)
        for y in range(135, 350, 45):
            p.circle(x0 + 8.5, y, 2.2, fill="#4A4540")
    p.rect(395, 110, 402, 360, fill="#8D877F")
    p.rect(358, 108, 442, 198, r=3, fill="#221F1D")
    p.rect(374, 116, 426, 152, r=2, fill="#4A4643")
    for x0 in (346, 440):
        p.rect(x0, 158, x0 + 14, 188, r=2, fill="#3A3734")
        p.circle(x0 + 7, 166, 2.4, fill="#7A746C")
        p.circle(x0 + 7, 180, 2.4, fill="#7A746C")
    p.rect(262, 204, 538, 213, r=1, fill="#8F887F")
    p.line(262, 204.5, 538, 204.5, w=0.6, stroke="rgba(255,255,255,0.6)")
    p.rect(322, 290, 357, 360, r=2, fill="#D9CFC2", stroke="#9E9284", stroke_width=0.5)
    p.rect(462, 344, 505, 358, r=1, fill="#B03A28")
    p.rect(262, 366, 538, 402, r=2, fill="#2E2A27")
    p.line(262, 367, 538, 367, w=0.7, stroke="#7B746B")
    # the amber lid
    phrozen_lid_glass(p, lid, tint, 0.74)
    p.poly([(265, 50), (535, 50), (500, 85), (300, 85)], fill="rgba(255,255,255,0.18)")
    p.poly([(236, 75), (265, 50), (300, 85), (268, 405), (236, 405)], fill="rgba(90,30,0,0.20)")
    p.poly([(564, 75), (535, 50), (500, 85), (532, 405), (564, 405)], fill="rgba(90,30,0,0.30)")
    for a, b in (((300, 85), (268, 405)), ((500, 85), (532, 405)), ((300, 85), (500, 85))):
        p.line(*a, *b, w=0.6, stroke="rgba(255,240,220,0.55)")
    p.rect(236, 390, 564, 405, fill=p.grad("ao", [(0, "#000", 0), (1, "#000", 0.35)]))
    glare(p, lid, [(420, 470, 255, 305, 50, 405, 0.8), (488, 500, 300, 312, 50, 405, 0.6)])
    p.line(266, 51, 534, 51, w=0.7, stroke="rgba(255,255,255,0.6)")
    p.poly(lid, fill="none", stroke=RIM, stroke_width=0.9)
    # the black base
    base = [(228, 405), (572, 405), (572, 532), (564, 540), (236, 540), (228, 532)]
    p.poly(base, fill=p.grad("base", [(0, "#2E2E31", 1), (1, "#18181A", 1)]))
    p.line(229, 406, 571, 406, w=0.7, stroke="rgba(255,255,255,0.22)")
    grille(p, 233, 440, 250, 530)
    grille(p, 550, 440, 567, 530)
    p.poly([(312, 408), (488, 408), (482, 522), (318, 522)],
           fill=p.grad("panel", [(0, "#38383C", 1), (1, "#222225", 1)]))
    p.line(312, 408.5, 488, 408.5, w=0.6, stroke="rgba(255,255,255,0.3)")
    screen(p, (326, 420, 474, 514), (334, 427, 466, 507), r=3)
    p.rect(297, 488, 303, 500, r=1, fill="#3D8BFF")
    p.text(524, 470, "SONIC", 7.5, fill="#E9E6E0", font_weight="700")
    p.text(524, 479, "MIGHTY", 7.5, fill="#E9E6E0", font_weight="700")
    p.rect(512, 484, 536, 502, r=2, fill="#C9A35A")
    p.text(524, 497.5, model, 10, fill="#1A1A1A", font_weight="800")
    p.text(524, 512, "REVO", 7, fill="#E9E6E0", font_weight="700", letter_spacing="1")
    p.poly(base, fill="none", stroke=RIM, stroke_width=0.9)
    return p.svg(f"Sonic Mighty Revo {model} (our drawing)")


# ----- Phrozen Sonic Mighty Revo 16K MAX -------------------------------------
def mighty_revo_16k_max():
    """A wide machine: a faceted amber hood over a dark base with an
    angled front, orange accents, corner grilles and a nameplate."""
    p = Page(80, 720, 10, 570)
    lid = [(195, 10), (605, 10), (700, 58), (645, 405), (155, 405), (100, 58)]
    shadow(p, 90, 710, 570)
    for x0 in (135, 640):
        p.poly([(x0, 553), (x0 + 25, 553), (x0 + 22, 570), (x0 + 3, 570)], fill="#111113")
    # inside
    p.poly(lid, fill="#F3ECE2")
    p.poly([(212, 60), (588, 60), (585, 398), (215, 398)], fill="#CBBCA8")
    p.rect(320, 95, 480, 335, fill="#3F3A36")
    rail = p.grad("rail", [(0, "#9C968E", 1), (0.5, "#F2EEE8", 1), (1, "#A8A29A", 1)], x2=1, y2=0)
    for x0 in (335, 450):
        p.rect(x0, 112, x0 + 15, 332, fill=rail)
    p.rect(396, 112, 404, 332, fill="#8D877F")
    p.rect(345, 88, 455, 140, r=3, fill="#221F1D")
    for x0 in (310, 482):
        p.rect(x0, 118, x0 + 8, 162, fill="#3A3734")
    p.rect(258, 158, 542, 171, r=1.5, fill="#8F887F")
    p.line(258, 158.5, 542, 158.5, w=0.6, stroke="rgba(255,255,255,0.6)")
    p.rect(278, 296, 306, 362, r=2, fill="#D9CFC2", stroke="#9E9284", stroke_width=0.5)
    p.rect(544, 205, 556, 292, r=3, fill="#E2470E")
    p.rect(224, 330, 576, 398, r=3, fill="#2E2A27")
    p.line(224, 331, 576, 331, w=0.7, stroke="#7B746B")
    for x0 in (232, 556):
        p.rect(x0, 318, x0 + 14, 336, r=2, fill="#1E1C1A")
    # the faceted amber hood
    phrozen_lid_glass(p, lid, "#F39318", 0.74)
    p.poly([(195, 10), (605, 10), (595, 55), (205, 55)], fill="rgba(255,255,255,0.16)")
    p.poly([(205, 55), (400, 103), (595, 55)], fill="rgba(255,255,255,0.08)")
    p.poly([(100, 58), (195, 10), (205, 55), (212, 405), (150, 405)], fill="rgba(90,30,0,0.20)")
    p.poly([(700, 58), (605, 10), (595, 55), (588, 405), (650, 405)], fill="rgba(90,30,0,0.30)")
    for a, b in (((205, 55), (212, 405)), ((595, 55), (588, 405)), ((205, 55), (595, 55)),
                 ((205, 55), (400, 103)), ((400, 103), (595, 55))):
        p.line(*a, *b, w=0.6, stroke="rgba(255,240,220,0.55)")
    p.rect(150, 388, 650, 405, fill=p.grad("ao", [(0, "#000", 0), (1, "#000", 0.35)]))
    glare(p, lid, [(470, 540, 230, 300, 10, 405, 0.8), (560, 575, 320, 335, 10, 405, 0.6)])
    p.line(196, 11, 604, 11, w=0.7, stroke="rgba(255,255,255,0.6)")
    # the nameplate, in plain words
    p.rect(356, 30, 444, 66, r=4, fill="#1B1B1D", stroke="#D8D8D8", stroke_width=0.6)
    p.text(400, 44, "SONIC MIGHTY REVO", 7.5, fill="#E9E6E0", font_weight="700")
    p.text(400, 60, "16K MAX", 13, fill="#FFFFFF", font_weight="800")
    p.poly(lid, fill="none", stroke=RIM, stroke_width=0.9)
    # the base: an angled dark front, its panel, grilles and orange accents
    base = [(85, 412), (715, 412), (715, 522), (700, 555), (100, 555), (85, 522)]
    p.poly(base, fill=p.grad("base", [(0, "#34343A", 1), (1, "#1C1C1F", 1)]))
    p.poly([(85, 412), (715, 412), (700, 440), (100, 440)], fill="rgba(255,255,255,0.05)")
    p.line(86, 413, 714, 413, w=0.7, stroke="rgba(255,255,255,0.22)")
    p.poly([(305, 418), (495, 418), (476, 553), (324, 553)],
           fill=p.grad("panel", [(0, "#3A3A3F", 1), (1, "#242427", 1)]))
    p.line(305, 418, 324, 553, w=0.5, stroke="rgba(255,255,255,0.18)")
    p.line(495, 418, 476, 553, w=0.5, stroke="rgba(0,0,0,0.4)")
    for side in (1, -1):
        def m(x):
            return x if side == 1 else 800 - x
        cid = f"gr{side}"
        p.clip(cid, [(m(92), 478), (m(152), 470), (m(170), 548), (m(104), 548)])
        g0 = len(p.body)
        grille(p, min(m(92), m(170)), 468, max(m(92), m(170)), 550)
        inner = p.body[g0:]
        del p.body[g0:]
        p.group(inner, clip_path=f"url(#{cid})")
        p.poly([(m(98), 470), (m(160), 461), (m(184), 536), (m(178), 538), (m(156), 468), (m(98), 476)],
               fill="#F07A12")
    # the bar over the screen (it reads Have a nice print; left without words)
    p.poly([(296, 391), (504, 391), (514, 410), (286, 410)], fill="#1A1A1C")
    p.line(310, 400, 352, 400, w=1.1, stroke="#F07A12")
    p.line(448, 400, 490, 400, w=1.1, stroke="#F07A12")
    screen(p, (320, 430, 480, 536), (338, 446, 462, 520), r=4)
    p.rect(272, 452, 278, 466, r=1, fill="#3D8BFF")
    p.poly(base, fill="none", stroke=RIM, stroke_width=0.9)
    return p.svg("Sonic Mighty Revo 16K MAX (our drawing)")


# ----- Phrozen Sonic Mighty 8K -------------------------------------------------
def mighty_8k():
    """A plain upright box: a red-orange lid with soft top corners over a
    matte charcoal base; inside, a dark Z column, a thin plate, the vat
    with its two knobs and a camera on a stand."""
    p = Page(228, 572, 38, 560)
    lid = [(238, 405), (238, 46), (246, 38), (554, 38), (562, 46), (562, 405)]
    shadow(p, 232, 568, 560)
    for x0 in (232, 538):
        p.rect(x0, 548, x0 + 30, 560, r=3, fill="#151517")
        p.line(x0 + 2, 549, x0 + 28, 549, w=0.5, stroke="rgba(255,255,255,0.2)")
    # inside
    p.poly(lid, fill="#F3ECE2")
    p.poly([(256, 58), (544, 58), (544, 396), (256, 396)], fill="#CBBCA8")
    for a, b in (((256, 58), (256, 396)), ((544, 58), (544, 396)), ((256, 58), (544, 58))):
        p.line(*a, *b, w=0.5, stroke="#B9A88F")
    p.rect(355, 100, 445, 362, fill="#2F2C29")
    rail = p.grad("rail", [(0, "#9C968E", 1), (0.5, "#F2EEE8", 1), (1, "#A8A29A", 1)], x2=1, y2=0)
    for x0 in (358, 428):
        p.rect(x0, 112, x0 + 14, 358, fill=rail)
        for y in range(140, 350, 50):
            p.circle(x0 + 7, y, 2.0, fill="#4A4540")
    p.rect(396, 112, 404, 358, fill="#77716A")
    p.rect(350, 98, 450, 112, r=2, fill="#2A2826")
    p.rect(345, 140, 455, 195, r=4, fill="#2A2826")
    for x0 in (334, 452):
        p.rect(x0, 150, x0 + 14, 176, r=3, fill="#1E1C1A")
    p.poly([(290, 195), (510, 195), (516, 204), (284, 204)], fill="#6A645D")
    p.poly([(284, 204), (516, 204), (516, 211), (284, 211)], fill="#35322E")
    p.rect(262, 352, 538, 398, r=2, fill="#2E2A27")
    p.rect(262, 352, 538, 358, r=1, fill="#6E675F")
    for x in (268, 532):
        p.rect(x - 2.5, 340, x + 2.5, 354, fill="#2A2826")
        p.circle(x, 338, 8, fill="#1E1C1A")
    p.rect(478, 340, 492, 352, fill="#2A2826")
    p.rect(465, 350, 505, 355, r=1, fill="#2A2826")
    p.rect(455, 311, 521, 341, r=9, fill="#1E1C1A")
    p.circle(484, 326, 7, fill="#5A5F68")
    p.circle(484, 326, 3, fill="#0B0B0C")
    # the red-orange lid
    phrozen_lid_glass(p, lid, "#EC651C", 0.80)
    p.poly([(238, 46), (256, 58), (256, 405), (238, 405)], fill="rgba(90,30,0,0.18)")
    p.poly([(562, 46), (544, 58), (544, 405), (562, 405)], fill="rgba(90,30,0,0.28)")
    p.poly([(246, 38), (554, 38), (544, 58), (256, 58)], fill="rgba(255,255,255,0.16)")
    p.rect(238, 390, 562, 405, fill=p.grad("ao", [(0, "#000", 0), (1, "#000", 0.35)]))
    glare(p, lid, [(420, 470, 260, 310, 38, 405, 0.8), (488, 500, 305, 317, 38, 405, 0.6)])
    p.line(247, 39, 553, 39, w=0.7, stroke="rgba(255,255,255,0.6)")
    p.poly(lid, fill="none", stroke=RIM, stroke_width=0.9)
    # the matte charcoal base
    base = [(230, 405), (570, 405), (570, 542), (562, 550), (238, 550), (230, 542)]
    p.poly(base, fill=p.grad("base", [(0, "#3C3C40", 1), (1, "#242427", 1)]))
    p.line(231, 406, 569, 406, w=0.7, stroke="rgba(255,255,255,0.25)")
    screen(p, (320, 428, 480, 530), (338, 445, 462, 515), r=4)
    p.rect(266, 510, 271, 522, r=1, fill="#3D8BFF")
    p.text(532, 486, "SONIC", 7, fill="#E9E6E0", font_weight="700")
    p.text(532, 494, "MIGHTY", 7, fill="#E9E6E0", font_weight="700")
    p.rect(519, 499, 545, 521, r=2.5, fill="none", stroke="#E9E6E0", stroke_width=0.8)
    p.text(532, 515, "8K", 11, fill="#FFFFFF", font_weight="800")
    p.poly(base, fill="none", stroke=RIM, stroke_width=0.9)
    return p.svg("Sonic Mighty 8K (our drawing)")


# ----- any other printer ---------------------------------------------------------
def generic():
    """A resin printer of no make in particular: an amber lid with rounded
    corners, the Z column at the back right, a graphite base with its
    screen to the left. No badge."""
    p = Page(-4, 304, 0, 470)
    lid = [(10, 330), (10, 14), (24, 0), (276, 0), (290, 14), (290, 330)]
    shadow(p, 0, 300, 470)
    for x0 in (14, 258):
        p.rect(x0, 460, x0 + 28, 470, r=2, fill="#151517")
    p.poly(lid, fill="#F3ECE2")
    p.poly([(26, 18), (274, 18), (274, 322), (26, 322)], fill="#CBBCA8")
    p.rect(200, 30, 228, 300, fill="#3A3633")
    rail = p.grad("rail", [(0, "#9C968E", 1), (0.5, "#F2EEE8", 1), (1, "#A8A29A", 1)], x2=1, y2=0)
    p.rect(204, 34, 214, 298, fill=rail)
    p.rect(217, 34, 222, 298, fill="#8D877F")
    p.rect(150, 118, 234, 140, r=3, fill="#221F1D")
    p.rect(64, 140, 220, 150, r=1.5, fill="#8F887F")
    p.line(64, 140.5, 220, 140.5, w=0.6, stroke="rgba(255,255,255,0.6)")
    p.rect(40, 290, 260, 326, r=2, fill="#2E2A27")
    p.line(40, 291, 260, 291, w=0.7, stroke="#7B746B")
    phrozen_lid_glass(p, lid, "#F2A033", 0.72)
    p.poly([(10, 14), (26, 18), (26, 330), (10, 330)], fill="rgba(90,30,0,0.16)")
    p.poly([(290, 14), (274, 18), (274, 330), (290, 330)], fill="rgba(90,30,0,0.24)")
    p.poly([(24, 0), (276, 0), (274, 18), (26, 18)], fill="rgba(255,255,255,0.16)")
    p.rect(10, 316, 290, 330, fill=p.grad("ao", [(0, "#000", 0), (1, "#000", 0.35)]))
    glare(p, lid, [(170, 215, 30, 75, 0, 330, 0.8), (230, 240, 70, 80, 0, 330, 0.6)])
    p.line(25, 1, 275, 1, w=0.7, stroke="rgba(255,255,255,0.6)")
    p.poly(lid, fill="none", stroke=RIM, stroke_width=0.9)
    base = [(0, 330), (300, 330), (300, 452), (292, 460), (8, 460), (0, 452)]
    p.poly(base, fill=p.grad("base", [(0, "#4A4B4F", 1), (1, "#2C2D30", 1)]))
    p.line(1, 331, 299, 331, w=0.7, stroke="rgba(255,255,255,0.25)")
    screen(p, (34, 352, 134, 438), (42, 359, 126, 431), r=3)
    for y in range(360, 440, 9):
        p.line(214, y, 270, y, w=0.9, stroke="#26272A")
    p.poly(base, fill="none", stroke=RIM, stroke_width=0.9)
    return p.svg("A resin printer (our drawing)")


DRAWINGS = {
    "saturn-4-ultra": saturn_4_ultra,
    "mighty-revo-16k-max": mighty_revo_16k_max,
    "mighty-revo-16k": lambda: mighty_revo("16K", "#F39A1E"),
    "mighty-revo-14k": lambda: mighty_revo("14K", "#EE7418"),
    "mighty-8k": mighty_8k,
    "generic": generic,
}


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    for key, draw in DRAWINGS.items():
        (OUT / f"{key}.svg").write_text(draw())
        print(f"wrote {key}.svg")
