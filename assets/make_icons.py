# Makes the icons in every size from logo.webp. Run it in this folder. Needs Pillow.
# Small ones are a closer look with a larger drop, or the drop can't be seen next to the clock.
import math
from PIL import Image, ImageDraw, ImageFilter

logo = Image.open("logo.webp").convert("RGB")  # 1254 x 1254, with black corners
DROP = (627, 606)


def rounded(picture, radius):
    size, corners = picture.width, Image.new("L", (picture.width * 4,) * 2)
    ImageDraw.Draw(corners).rounded_rectangle((0, 0, size * 4 - 1, size * 4 - 1), radius * 4, fill=255)
    picture = picture.convert("RGBA")
    picture.putalpha(corners.resize((size, size), Image.LANCZOS))
    return picture


def closer(side, larger):
    picture, outline = logo.copy(), []
    for step in range(200):
        turn = 2 * math.pi * step / 200
        across = math.sin(turn) * math.sin(min(turn, 2 * math.pi - turn) / 2) ** 1.5
        outline.append((DROP[0] + across * 66 * larger, DROP[1] - math.cos(turn) * 92 * larger))
    glow = Image.new("L", logo.size)
    ImageDraw.Draw(glow).polygon(outline, fill=190)
    picture.paste((214, 232, 176), (0, 0), glow.filter(ImageFilter.GaussianBlur(26 * larger)))
    drop = Image.new("L", (logo.width * 2, logo.height * 2))
    ImageDraw.Draw(drop).polygon([(x * 2, y * 2) for x, y in outline], fill=255)
    picture.paste((255, 250, 236), (0, 0), drop.resize(logo.size, Image.LANCZOS))
    left, top = DROP[0] - side // 2, DROP[1] - side // 2
    return rounded(picture.crop((left, top, left + side, top + side)).resize((1024, 1024), Image.LANCZOS), 250)


whole = rounded(logo.crop((3, 3, 1251, 1251)), 303)
small, medium = closer(720, 2), closer(900, 1.5)
sizes = {size: small for size in (16, 20, 24, 32)} | {40: medium, 48: medium, 64: whole, 256: whole}
icons = {size: picture.resize((size, size), Image.LANCZOS) for size, picture in sizes.items()}
icons[32].save("icon_32.png", optimize=True)
icons[256].save("icon_256.png", optimize=True)
icons[256].save("icon.ico", sizes=[(size, size) for size in icons], append_images=[icons[size] for size in icons if size != 256])
