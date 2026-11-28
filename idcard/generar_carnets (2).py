#!/usr/bin/env python3
"""
Generador de carnets (ID cards) desde un archivo Excel.
Diseño en blanco y negro (solo tinta negra), 4 carnets por hoja carta (Letter).

Uso:
    python generar_carnets.py participantes.xlsx
    python generar_carnets.py participantes.xlsx salida.pdf
    python generar_carnets.py participantes.xlsx salida.pdf --logos carpeta_logos

Logos: crea una carpeta llamada "logos" junto al script (o indica otra con
--logos) con 4 imágenes (png, jpg...). Se reconocen por el nombre del archivo:
    transformacion / profunda  -> logo vertical de la izquierda
    mmm, juvic, icam           -> caja negra de la derecha (en ese orden)
Ejemplos de nombres válidos:  Transformación Profunda.png, logo_mmm.png,
JUVIC.jpg, icam.png.  Si falta alguno, se dibuja su nombre como texto.

Instalar dependencias:  pip install openpyxl reportlab pillow
"""
import argparse
import re
import sys
import unicodedata
from pathlib import Path

from openpyxl import load_workbook
from PIL import Image
from reportlab.graphics import renderPDF
from reportlab.graphics.barcode import qr
from reportlab.graphics.shapes import Drawing
from reportlab.lib.colors import CMYKColor
from reportlab.lib.pagesizes import letter
from reportlab.lib.units import mm
from reportlab.lib.utils import ImageReader
from reportlab.pdfbase.pdfmetrics import stringWidth
from reportlab.pdfgen import canvas

# ----------------------------------------------------------------------
# CONFIGURACIÓN
# ----------------------------------------------------------------------
# Todo se imprime con tinta negra pura (K=100, sin cian/magenta/amarillo).
NEGRO = CMYKColor(0, 0, 0, 1)
BLANCO = CMYKColor(0, 0, 0, 0)

LOGOS_DIR = "logos"                       # carpeta por defecto
LOGO_DER_NOMBRES = ("mmm", "juvic", "icam")   # orden de arriba hacia abajo
IMG_EXT = {".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif", ".tif", ".tiff"}
LOGOS = {}   # se llena en load_logos(): {"izq": {...}, "mmm": {...}, ...}

# Textos que se dibujan si falta la imagen de algún logo
LOGO_IZQ_TEXTO = ("Transformación", "Profunda")
LOGO_DER_TEXTO = {"mmm": "MMM", "juvic": "JUVIC", "icam": "ICAM"}

# Caja negra de la derecha (ancho, alto) y alto de cada logo dentro de ella
CAJA_W, CAJA_H = 8.3 * mm, 15 * mm
CAJA_SLOTS = (6.1 * mm, 5.1 * mm, 3.8 * mm)   # suman CAJA_H
LOGO_IZQ_LARGO = 30 * mm                      # largo (vertical) del logo izquierdo
LOGO_IZQ_GROSOR_MAX = 8.5 * mm

GROUP_SIZE = 20   # "GRUPO 1-20", "GRUPO 21-40", ...
# Si al final sobran menos de GROUP_MIN_LAST personas, se suman al último grupo
# en vez de formar uno casi vacío. Con 143: ..., 101-120, 121-143 (23 personas).
# Si sobran GROUP_MIN_LAST o más, forman su propio grupo (p. ej. 141-155).
GROUP_MIN_LAST = GROUP_SIZE // 2

# Abreviatura del tipo de documento, siempre en mayúsculas
TIPOS_DOC = {
    "cedula de ciudadania": "CC",
    "tarjeta de identidad": "TI",
    "cedula de extranjeria": "CE",
    "registro civil": "RC",
    "pasaporte": "PAS",
    "ppt": "PPT",
    "contrasena": "CONTRASEÑA",
}

# Nombres de las columnas en el Excel (sin importar mayúsculas)
COL_NUMERO = ("columna 8", "column 8", "número", "numero")
# Texto cifrado del QR, sacado del servidor (ver crates/core/src/chip.rs).
# El teléfono solo acepta este texto; el número de documento no sirve.
COL_QR = "qr"
COL_NOMBRES = "nombres"
COL_APELLIDOS = "apellidos"
COL_TIPO_DOC = "tipo de documento"
COL_NUM_DOC = "número de documento"
COL_SANGRE = "tipo de sangre"
COL_IGLESIA = "iglesia donde se congrega"
COL_PASTOR = "nombre del pastor"

# Página carta: celdas de 108 x 139,7 mm (2 columnas x 2 filas), carnet de 89 x 112 mm
PAGE_W, PAGE_H = letter          # carta: 215,9 x 279,4 mm
CELL_W = PAGE_W / 2
CELL_H = PAGE_H / 2              # 2 filas repartidas en toda la hoja
CARD_W = 89 * mm      # máximo 8,9 cm de ancho, medido por fuera del marco
CARD_H = 112 * mm

BOLD = "Helvetica-Bold"
REG = "Helvetica"


# ----------------------------------------------------------------------
# LECTURA DEL EXCEL
# ----------------------------------------------------------------------
def norm(s):
    return str(s).strip().lower() if s is not None else ""


def strip_accents(s):
    return "".join(ch for ch in unicodedata.normalize("NFD", s)
                   if unicodedata.category(ch) != "Mn")


def clean(v):
    if v is None:
        return ""
    if isinstance(v, float) and v.is_integer():
        v = int(v)
    return str(v).strip()


def read_rows(path):
    wb = load_workbook(path, data_only=True)
    ws = wb.active
    rows = list(ws.iter_rows(values_only=True))
    if not rows:
        return []
    header = [norm(h) for h in rows[0]]

    def idx(name):
        names = (name,) if isinstance(name, str) else name
        return next((header.index(n) for n in names if n in header), None)

    cols = {
        "numero": idx(COL_NUMERO),
        "qr": idx(COL_QR),
        "nombres": idx(COL_NOMBRES),
        "apellidos": idx(COL_APELLIDOS),
        "tipo_doc": idx(COL_TIPO_DOC),
        "num_doc": idx(COL_NUM_DOC),
        "sangre": idx(COL_SANGRE),
        "iglesia": idx(COL_IGLESIA),
        "pastor": idx(COL_PASTOR),
    }
    missing = [k for k, v in cols.items() if v is None and k != "numero"]
    if missing:
        raise SystemExit(
            f"No encontré estas columnas en el Excel: {missing}\n"
            f"Encabezados detectados: {header}"
        )

    people = []
    for r in rows[1:]:
        get = lambda k: clean(r[cols[k]]) if cols[k] is not None else ""
        p = {k: get(k) for k in cols}
        if not (p["nombres"] or p["apellidos"]):
            continue  # fila vacía
        people.append(p)

    # Un carnet sin QR válido no se puede escanear: mejor detenerse.
    sin_qr = [p["numero"] or f'{p["nombres"]} {p["apellidos"]}'
              for p in people if not p["qr"].startswith("UA")]
    if sin_qr:
        raise SystemExit(f"Estos participantes no tienen QR en la columna 'QR': {sin_qr}")

    # Si falta el número en el Excel, se numera automáticamente
    for i, p in enumerate(people, start=1):
        if not p["numero"]:
            p["numero"] = str(i)
    return people


# ----------------------------------------------------------------------
# LOGOS (carpeta de imágenes -> tinta negra pura)
# ----------------------------------------------------------------------
def ink_mask(path):
    """Máscara 'L' (255 = tinta) del logo, sin importar sus colores ni su fondo.

    - PNG con fondo transparente: la forma visible es la tinta.
    - Imagen con fondo sólido (blanco u oscuro): lo que difiere del fondo es tinta.
    Se recorta al contenido para que los márgenes del archivo no importen.
    """
    img = Image.open(path).convert("RGBA")
    alpha = img.getchannel("A")
    if alpha.getextrema()[0] < 250:                 # hay transparencia real
        ink = alpha
    else:
        lum = img.convert("L")
        w, h = lum.size
        pts = ((0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1),
               (w // 2, 0), (w // 2, h - 1), (0, h // 2), (w - 1, h // 2))
        bg = sorted(lum.getpixel(p) for p in pts)[len(pts) // 2]
        if bg >= 128:       # fondo claro, logo oscuro o de color
            ink = lum.point(lambda v: max(0, bg - v) * 255 // max(bg, 1))
        else:               # fondo oscuro, logo claro
            ink = lum.point(lambda v: max(0, v - bg) * 255 // max(255 - bg, 1))
    # Refuerza el contraste: colores claros o grises salen como negro sólido
    ink = ink.point(lambda v: 0 if v < 25 else 255 if v > 140 else (v - 25) * 255 // 115)
    box = ink.point(lambda v: 255 if v > 20 else 0).getbbox()
    return ink.crop(box) if box else ink


def as_logo(ink, white=False):
    """Imagen en escala de grises (solo canal K) con la máscara como transparencia."""
    tone = Image.new("L", ink.size, 255 if white else 0)
    return {"img": ImageReader(Image.merge("LA", (tone, ink))),
            "w": ink.size[0], "h": ink.size[1]}


def load_logos(folder):
    LOGOS.clear()
    folder = Path(folder) if folder else None
    if not folder or not folder.is_dir():
        print(f"(Aviso) No encontré la carpeta de logos '{folder or LOGOS_DIR}'. "
              "Se usarán textos en lugar de logos.")
        return
    for f in sorted(folder.iterdir()):
        if f.suffix.lower() == ".svg":
            print(f"(Aviso) {f.name}: SVG no es compatible, expórtalo a PNG.")
            continue
        if f.suffix.lower() not in IMG_EXT:
            continue
        key = strip_accents(f.stem.lower())
        if "transform" in key or "profunda" in key:
            slot = "izq"
        else:
            slot = next((n for n in LOGO_DER_NOMBRES if n in key), None)
        if slot is None or slot in LOGOS:
            continue
        ink = ink_mask(f)
        if slot == "izq":
            if ink.size[0] >= ink.size[1] * 1.2:    # logo horizontal -> se gira
                ink = ink.rotate(90, expand=True)   # y se lee de abajo hacia arriba
            LOGOS[slot] = as_logo(ink, white=False)
        else:
            LOGOS[slot] = as_logo(ink, white=True)  # blanco sobre la caja negra
    found = [k for k in ("izq",) + LOGO_DER_NOMBRES if k in LOGOS]
    absent = [k for k in ("izq",) + LOGO_DER_NOMBRES if k not in LOGOS]
    nombres = {"izq": "transformación profunda"}
    print("Logos encontrados:", ", ".join(nombres.get(k, k) for k in found) or "ninguno")
    if absent:
        print("Sin imagen (se dibuja texto):", ", ".join(nombres.get(k, k) for k in absent))


# ----------------------------------------------------------------------
# UTILIDADES DE TEXTO
# ----------------------------------------------------------------------
def text_w(text, font, size, scale=100, charspace=0.0):
    return (stringWidth(text, font, size) + charspace * len(text)) * scale / 100.0


def fit_size(text, font, max_size, max_width, min_size=6, scale=100, charspace=0.0):
    """Baja el tamaño de letra hasta que el texto quepa en max_width."""
    size = max_size
    while size > min_size and text_w(text, font, size, scale, charspace) > max_width:
        size -= 0.25
    return size


def draw_text(c, text, x, y, font, size, color=NEGRO, align="left",
              scale=100, stroke=0.0, charspace=0.0):
    """Dibuja texto; 'scale' lo condensa y 'stroke' lo engrosa (look 'black')."""
    w = text_w(text, font, size, scale, charspace)
    if align == "center":
        x -= w / 2
    elif align == "right":
        x -= w
    c.saveState()
    c.setFillColor(color)
    t = c.beginText()
    t.setFont(font, size)
    t.setHorizScale(scale)
    t.setCharSpace(charspace)
    if stroke:
        c.setStrokeColor(color)
        c.setLineWidth(stroke)
        t.setTextRenderMode(2)
    t.setTextOrigin(x, y)
    t.textOut(text)
    c.drawText(t)
    c.restoreState()


def doc_label(tipo):
    key = strip_accents(tipo.strip().lower())
    if key in TIPOS_DOC:
        return TIPOS_DOC[key]
    words = [w for w in key.split() if len(w) > 2]
    return ("".join(w[0] for w in words) or key).upper()


def to_int(s, default):
    digits = re.sub(r"\D", "", s or "")
    return int(digits) if digits else default


def group_count(total):
    full, rest = divmod(total, GROUP_SIZE)
    return full + 1 if rest >= GROUP_MIN_LAST or full == 0 else full


def group_range(n, total):
    """(desde, hasta) del grupo del número n, sabiendo que el último es `total`."""
    last = group_count(total) - 1
    g = min((n - 1) // GROUP_SIZE, last)
    lo = g * GROUP_SIZE + 1
    hi = total if g == last else lo + GROUP_SIZE - 1
    return lo, hi


# ----------------------------------------------------------------------
# DIBUJO
# ----------------------------------------------------------------------
def draw_qr(c, data, x, y, size):
    widget = qr.QrCodeWidget(data, barBorder=0, barLevel="M")
    widget.barFillColor = NEGRO
    b = widget.getBounds()
    w, h = b[2] - b[0], b[3] - b[1]
    d = Drawing(size, size, transform=[size / w, 0, 0, size / h, 0, 0])
    d.add(widget)
    renderPDF.draw(d, c, x, y)


def draw_pill(c, x, yc, w, h, text, font_size=8, scale=90):
    c.setFillColor(NEGRO)
    c.roundRect(x, yc - h / 2, w, h, h / 2, stroke=0, fill=1)
    draw_text(c, text, x + w / 2, yc - 0.36 * font_size, BOLD, font_size,
              color=BLANCO, align="center", scale=scale)


def draw_logo_izq(c, x, y_bottom):
    """Logo vertical (se lee de abajo hacia arriba) a la izquierda."""
    logo = LOGOS.get("izq")
    if logo:
        largo = LOGO_IZQ_LARGO
        grosor = largo * logo["w"] / logo["h"]
        if grosor > LOGO_IZQ_GROSOR_MAX:
            largo *= LOGO_IZQ_GROSOR_MAX / grosor
            grosor = LOGO_IZQ_GROSOR_MAX
        c.drawImage(logo["img"], x + 2.6 * mm, y_bottom, grosor, largo, mask="auto")
        return
    top, bottom = LOGO_IZQ_TEXTO
    c.saveState()
    size = LOGO_IZQ_LARGO / stringWidth(top, "Times-Bold", 1)
    c.translate(x + 6.7 * mm, y_bottom)
    c.rotate(90)
    c.setFillColor(NEGRO)
    c.setFont("Times-Bold", size)
    c.drawString(0, 0, top)
    c.setFont("Times-Roman", 9.5)
    c.drawString(0, -2.7 * mm, bottom)
    c.restoreState()


def draw_logo_der(c, x_right, y_top):
    """Caja negra pegada al borde derecho con los 3 logos en blanco."""
    bx, by = x_right - CAJA_W, y_top - CAJA_H
    c.setFillColor(NEGRO)
    c.roundRect(bx, by, CAJA_W, CAJA_H, 1.3 * mm, stroke=0, fill=1)
    cx = bx + CAJA_W / 2

    slot_top = y_top
    for i, (name, slot_h) in enumerate(zip(LOGO_DER_NOMBRES, CAJA_SLOTS)):
        logo = LOGOS.get(name)
        if logo:
            max_w, max_h = CAJA_W - 1.7 * mm, slot_h - 1.4 * mm
            k = min(max_w / logo["w"], max_h / logo["h"])
            w, h = logo["w"] * k, logo["h"] * k
            c.drawImage(logo["img"], cx - w / 2, slot_top - slot_h / 2 - h / 2,
                        w, h, mask="auto")
        else:                                        # texto de reemplazo
            txt = LOGO_DER_TEXTO[name]
            c.setStrokeColor(BLANCO)
            c.setLineWidth(0.35)
            if name == "mmm":
                gy = slot_top - 3.1 * mm
                c.circle(cx, gy, 1.3 * mm, stroke=1, fill=0)
                c.ellipse(cx - 0.6 * mm, gy - 1.3 * mm, cx + 0.6 * mm, gy + 1.3 * mm,
                          stroke=1, fill=0)
                c.line(cx - 1.3 * mm, gy, cx + 1.3 * mm, gy)
                base, size = slot_top - 6.8 * mm, 5
            else:
                size = 5.5 if name == "juvic" else 6.5
                base = slot_top - slot_h / 2 - 0.36 * size
            draw_text(c, txt, cx, base, BOLD, size, color=BLANCO, align="center")
        slot_top -= slot_h
        if i < len(CAJA_SLOTS) - 1:                  # línea separadora blanca
            c.setStrokeColor(BLANCO)
            c.setLineWidth(0.35)
            c.line(bx + 0.9 * mm, slot_top, bx + CAJA_W - 0.9 * mm, slot_top)


def draw_card(c, x, y, p, index, total):
    top = y + CARD_H
    cx = x + CARD_W / 2
    Y = lambda dy_mm: top - dy_mm * mm      # y medido desde el borde superior

    # Marco
    c.setStrokeColor(NEGRO)
    # El trazo va por dentro del borde, para que el carnet mida exactamente
    # CARD_W x CARD_H por fuera del marco (un trazo centrado sobresale).
    marco = 1.3
    c.setLineWidth(marco)
    c.rect(x + marco / 2, y + marco / 2, CARD_W - marco, CARD_H - marco, stroke=1, fill=0)

    # Número grande
    num = p["numero"]
    size = fit_size(num, BOLD, 50, 60 * mm, 20, charspace=-1.5)
    draw_text(c, num, cx, Y(19.4), BOLD, size, align="center", stroke=1.2, charspace=-1.5)

    # Tipo de sangre (arriba a la derecha)
    draw_text(c, p["sangre"], x + CARD_W - 8 * mm, Y(11), BOLD, 14.5, align="right")

    # Nombre y apellidos
    n1, n2 = p["nombres"].upper(), p["apellidos"].upper()
    size = min(fit_size(n1, BOLD, 17, 78 * mm, 8, scale=92),
               fit_size(n2, BOLD, 17, 78 * mm, 8, scale=92))
    draw_text(c, n1, cx, Y(30.3), BOLD, size, align="center", scale=92, stroke=0.45)
    draw_text(c, n2, cx, Y(37.6), BOLD, size, align="center", scale=92, stroke=0.45)

    # Código QR (el código cifrado del participante, el que lee la app)
    qr_size = 33 * mm
    draw_qr(c, p["qr"], cx - qr_size / 2, Y(44) - qr_size, qr_size)

    # Iglesia, pastor y documento
    ig = f'IGLESIA: {p["iglesia"].upper()}'
    pa = f'PASTOR: {p["pastor"].upper()}'
    doc = f'{doc_label(p["tipo_doc"])} {p["num_doc"]}'
    draw_text(c, ig, cx, Y(86.7), REG, fit_size(ig, REG, 7.5, 62 * mm, 5), align="center")
    draw_text(c, pa, cx, Y(90.2), BOLD, fit_size(pa, BOLD, 7, 62 * mm, 5, scale=90),
              align="center", scale=90)
    draw_text(c, doc, cx, Y(94.8), BOLD, fit_size(doc, BOLD, 12.5, 62 * mm, 8),
              align="center", stroke=0.25)

    # Logos
    draw_logo_izq(c, x, Y(96))
    draw_logo_der(c, x + CARD_W, Y(72.3))

    # Fila inferior: GRUPO + píldoras
    n = to_int(num, index + 1)
    lo, hi = group_range(n, total)
    labels = [f"{lo}-{hi}", f"TERMINAN EN {n % 10}", "PAR" if n % 2 == 0 else "IMPAR"]
    min_w = [15.3 * mm, 0, 14.2 * mm]
    pad = 3 * mm
    widths = [max(text_w(t, BOLD, 8, 90) + 2 * pad, m) for t, m in zip(labels, min_w)]

    row_y = Y(106.6)
    left, right = x + 3.2 * mm, x + CARD_W - 2.6 * mm
    grupo_w = stringWidth("GRUPO", REG, 10)
    gap = max((right - left - grupo_w - sum(widths)) / 3, 1.5 * mm)

    draw_text(c, "GRUPO", left, row_y - 0.36 * 10, REG, 10)
    cursor = left + grupo_w + gap
    for text, w in zip(labels, widths):
        draw_pill(c, cursor, row_y, w, 5.2 * mm, text)
        cursor += w + gap


def draw_cut_lines(c):
    c.saveState()
    c.setStrokeColor(NEGRO)
    c.setLineWidth(0.8)
    c.setDash(9, 5)
    c.line(PAGE_W / 2, 0, PAGE_W / 2, PAGE_H)
    c.line(0, PAGE_H / 2, PAGE_W, PAGE_H / 2)
    c.restoreState()


def build_pdf(people, out_path, total=None):
    c = canvas.Canvas(str(out_path), pagesize=letter)
    c.setTitle("Carnets de participantes")
    per_page = 4
    total = total or participants_total(people)
    for i, p in enumerate(people):
        slot = i % per_page
        if slot == 0:
            if i > 0:
                c.showPage()
            draw_cut_lines(c)
        col, row = slot % 2, slot // 2
        x = col * CELL_W + (CELL_W - CARD_W) / 2
        y = PAGE_H - row * CELL_H - (CELL_H - CARD_H) / 2 - CARD_H
        draw_card(c, x, y, p, i, total)
    c.save()


def participants_total(people):
    """El número más alto impreso: marca dónde termina el último grupo."""
    return max((to_int(p["numero"], i + 1) for i, p in enumerate(people)), default=0)


def find_logos_dir(arg):
    if arg:
        return Path(arg)
    for base in (Path.cwd(), Path(__file__).resolve().parent):
        if (base / LOGOS_DIR).is_dir():
            return base / LOGOS_DIR
    return None


def main():
    ap = argparse.ArgumentParser(description="Genera carnets en PDF desde un Excel.")
    ap.add_argument("excel", help="archivo .xlsx con los participantes")
    ap.add_argument("salida", nargs="?", help="PDF de salida (por defecto carnets.pdf)")
    ap.add_argument("--logos", help=f"carpeta con los logos (por defecto '{LOGOS_DIR}')")
    ap.add_argument("--total", type=int,
                    help="número más alto del evento, para los grupos (por defecto el más alto "
                         "del Excel). Úselo al imprimir solo algunos carnets.")
    args = ap.parse_args()

    src = Path(args.excel)
    out = Path(args.salida) if args.salida else src.with_name("carnets.pdf")
    load_logos(find_logos_dir(args.logos))
    people = read_rows(src)
    build_pdf(people, out, args.total)
    pages = -(-len(people) // 4)
    print(f"Listo: {len(people)} carnets en {pages} páginas -> {out}")
    total = args.total or participants_total(people)
    rangos = [group_range(g * GROUP_SIZE + 1, total) for g in range(group_count(total))]
    print("Grupos: " + ", ".join(f"{lo}-{hi} ({hi - lo + 1})" for lo, hi in rangos))


if __name__ == "__main__":
    main()
