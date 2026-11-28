#!/usr/bin/env python3
"""
Carnets del staff, según el diseño de referencia: franja negra arriba con el
logo del evento en blanco, la zona («ZONA 6») como marca de agua, los logos
JUVIC e ICAM, el cargo principal sobre una barra gruesa con el nombre grande
debajo, los demás roles en una línea pequeña y una franja negra abajo con
«STAFF». Letra Arial (negrita y normal). Mismo tamaño que los carnets de
participantes: 8,9 x 11,2 cm, 4 por hoja carta, solo tinta negra.

Uso:
    python generar_carnets_staff.py staff-carnets.csv
    python generar_carnets_staff.py staff-carnets.csv carnets_staff.pdf --logos logos

La lista sale de la página web: Inscripciones → Staff → «Descargar lista
para carnets» (staff-carnets.csv), con las columnas «Nombre», «Zona» y
«Roles». También sirve un Excel (.xlsx) con esas columnas; varios roles se
separan con «·» o con comas.

Reutiliza utilidades de «generar_carnets (2).py» (logos, marco, hoja), que
debe estar en la misma carpeta.
"""
import argparse
import csv
import importlib.util
import io
import re
from pathlib import Path

from openpyxl import load_workbook
from reportlab.lib.colors import CMYKColor
from reportlab.lib.units import mm
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.pdfgen import canvas

_BASE = Path(__file__).resolve().parent / "generar_carnets (2).py"
_spec = importlib.util.spec_from_file_location("carnets_base", _BASE)
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

NEGRO, BLANCO = base.NEGRO, base.BLANCO
GRIS_AGUA = CMYKColor(0, 0, 0, 0.055)    # marca de agua: negro al 5,5 %
CARD_W, CARD_H = base.CARD_W, base.CARD_H

# Arial, de Windows; si no está, Helvetica (casi idéntica de medidas).
FUENTES = Path("C:/Windows/Fonts")
try:
    pdfmetrics.registerFont(TTFont("Arial", str(FUENTES / "arial.ttf")))
    pdfmetrics.registerFont(TTFont("Arial-Bold", str(FUENTES / "arialbd.ttf")))
    BOLD, REG = "Arial-Bold", "Arial"
    try:                               # la marca de agua, en la Arial más gruesa
        pdfmetrics.registerFont(TTFont("Arial-Black", str(FUENTES / "ariblk.ttf")))
        HEAVY = "Arial-Black"
    except Exception:                                 # noqa: BLE001
        HEAVY = BOLD
except Exception:                                     # noqa: BLE001
    BOLD, REG, HEAVY = "Helvetica-Bold", "Helvetica", "Helvetica-Bold"
    print("(Aviso) No encontré Arial; uso Helvetica.")

# El cargo principal va sobre la barra; el resto, en la línea de abajo.
PRIORIDAD = ["Pastor", "Junta de zona", "Líder de zona", "Líder",
             "Departamento TI", "Ingeniería de Sonido", "Primeros Auxilios", "Acomodación"]
# No se imprimen: «Staff» es la franja de abajo; «Hermano(a)» se retiró.
OMITIR = {"staff", "hermano(a)", "hermano", "hermana"}

BANDA_SUP = 24.5 * mm          # franja negra con el logo
BANDA_INF = 23.5 * mm          # franja negra con «STAFF»
ANCHO_NOMBRE = 77 * mm        # el nombre va en una sola línea: se achica si no cabe
BLOQUE_MIN = 54 * mm           # ancho mínimo de cargo + barra, aunque el nombre sea corto

LOGOS = {}                     # "evento" (blanco), "juvic" y "icam" (negros)


# ----------------------------------------------------------------------
# LECTURA
# ----------------------------------------------------------------------
def split_roles(text):
    return [r.strip() for r in re.split(r"[·,;]", text or "") if r.strip()]


def read_staff(path):
    """[(nombre, zona o None, [roles])] desde el CSV de la página o un Excel."""
    path = Path(path)
    if path.suffix.lower() == ".xlsx":
        ws = load_workbook(path, data_only=True).active
        rows = [[("" if v is None else str(v)) for v in r] for r in ws.iter_rows(values_only=True)]
    else:
        text = path.read_bytes().decode("utf-8-sig")
        first = text.splitlines()[0] if text else ""
        delim = ";" if first.count(";") >= first.count(",") else ","
        rows = list(csv.reader(io.StringIO(text), delimiter=delim))
    if not rows:
        return []
    header = [base.norm(h) for h in rows[0]]
    if "nombre" not in header:
        raise SystemExit(f"Falta la columna «Nombre». Encabezados: {rows[0]}")
    col = lambda *names: next((header.index(h) for h in names if h in header), None)
    i_name, i_zone, i_roles = header.index("nombre"), col("zona"), col("roles", "rol")
    get = lambda r, i: (r[i].strip() if i is not None and i < len(r) else "")
    staff = []
    for r in rows[1:]:
        name = get(r, i_name)
        if not name:
            continue
        zone = get(r, i_zone)
        zone = int(float(zone)) if re.fullmatch(r"\d+(\.0)?", zone) else None
        staff.append((name, zone, split_roles(get(r, i_roles))))
    return staff


def ordered_roles(roles):
    """Los roles a imprimir, del más importante al menos."""
    keys = {base.strip_accents(r.lower()) for r in roles if r.lower() not in OMITIR}
    return [n for n in PRIORIDAD if base.strip_accents(n.lower()) in keys]


# ----------------------------------------------------------------------
# LOGOS
# ----------------------------------------------------------------------
def load_logos(folder):
    if not folder or not Path(folder).is_dir():
        print("(Aviso) Sin carpeta de logos; se dibuja el nombre del evento en texto.")
        return
    for f in sorted(Path(folder).iterdir()):
        if f.suffix.lower() not in base.IMG_EXT:
            continue
        key = base.strip_accents(f.stem.lower())
        ink = base.ink_mask(f)
        if ("transform" in key or "profunda" in key) and "evento" not in LOGOS:
            if ink.size[1] > ink.size[0] * 1.2:          # viene vertical
                ink = ink.rotate(-90, expand=True)
            LOGOS["evento"] = base.as_logo(ink, white=True)
        for name in ("juvic", "icam"):
            if name in key and name not in LOGOS:
                LOGOS[name] = base.as_logo(ink, white=False)


def draw_fit(c, logo, x, cy, max_w, max_h, align="center"):
    k = min(max_w / logo["w"], max_h / logo["h"])
    w, h = logo["w"] * k, logo["h"] * k
    left = x - w / 2 if align == "center" else x
    c.drawImage(logo["img"], left, cy - h / 2, w, h, mask="auto")
    return w


# ----------------------------------------------------------------------
# DIBUJO
# ----------------------------------------------------------------------
def width(text, font, size, charspace=0.0):
    return pdfmetrics.stringWidth(text, font, size) + charspace * len(text)


def text(c, s, x, y, font, size, color=NEGRO, align="left", charspace=0.0, stroke=0.0):
    """Escribe texto; `stroke` le pone un contorno del mismo color, que lo engruesa."""
    w = width(s, font, size, charspace)
    if align == "center":
        x -= w / 2
    elif align == "right":
        x -= w
    t = c.beginText()
    t.setFont(font, size)
    t.setCharSpace(charspace)
    t.setTextOrigin(x, y)
    if stroke:
        t.setTextRenderMode(2)                 # relleno y contorno
        c.setStrokeColor(color)
        c.setLineWidth(stroke)
    t.textOut(s)
    c.setFillColor(color)
    c.drawText(t)




def draw_card(c, x, y, name, zone, roles):
    top = y + CARD_H
    cx = x + CARD_W / 2
    Y = lambda d: top - d * mm
    roles = ordered_roles(roles)
    principal, resto = (roles[0], roles[1:]) if roles else (None, [])

    # --- Marca de agua «ZONA N», recortada al área blanca -----------------
    if zone:
        c.saveState()
        p = c.beginPath()
        p.rect(x, y + BANDA_INF, CARD_W, CARD_H - BANDA_SUP - BANDA_INF)
        c.clipPath(p, stroke=0, fill=0)
        agua = f"ZONA {zone}"
        # Del ancho exacto del carnet, letras juntas y líneas apretadas:
        # casi un bloque de textura que toca los dos bordes.
        espacio = -2.5
        letras = pdfmetrics.stringWidth(agua, HEAVY, 1)
        asize = (CARD_W - espacio * len(agua)) / letras
        alto = asize * 0.716                       # altura de las mayúsculas de Arial Black
        paso = alto + 1.6 * mm
        d = (BANDA_SUP + alto + 1.2 * mm) / mm
        while d * mm < CARD_H - BANDA_INF + alto:
            text(c, agua, x, Y(d), HEAVY, asize, color=GRIS_AGUA,
                 charspace=espacio, stroke=1.6)
            d += paso / mm
        c.restoreState()

    # --- Franja de arriba con el logo del evento en blanco ---------------
    c.setFillColor(NEGRO)
    c.rect(x, top - BANDA_SUP, CARD_W, BANDA_SUP, stroke=0, fill=1)
    if "evento" in LOGOS:
        draw_fit(c, LOGOS["evento"], cx, top - BANDA_SUP / 2, 68 * mm, 15.5 * mm)
    else:
        text(c, "TRANSFORMACIÓN PROFUNDA", cx, top - BANDA_SUP / 2 - 4, BOLD, 13, BLANCO, "center")

    # --- Nombre, siempre en una línea y centrado -------------------------
    nombre = name.upper()
    size = base.fit_size(nombre, BOLD, 21, ANCHO_NOMBRE, 9)
    block_w = max(width(nombre, BOLD, size), BLOQUE_MIN)
    base_nombre = Y(61)

    # --- Cargo principal, centrado entre dos tramos de barra gruesa -------
    bar_h = 1.7 * mm
    bar_y = base_nombre + size * 0.75 + 2.2 * mm         # sobre las mayúsculas
    c.setFillColor(NEGRO)
    if principal:
        etiqueta = principal.upper()
        esize, espace = 7.5, 0.6
        ew = width(etiqueta, BOLD, esize, espace)
        text(c, etiqueta, cx, bar_y + bar_h / 2 - esize * 0.36, BOLD, esize,
             align="center", charspace=espace)
        hueco = ew / 2 + 2 * mm
        tramo = block_w / 2 - hueco
        if tramo > 0:
            c.rect(cx - block_w / 2, bar_y, tramo, bar_h, stroke=0, fill=1)
            c.rect(cx + hueco, bar_y, tramo, bar_h, stroke=0, fill=1)
    else:
        c.rect(cx - block_w / 2, bar_y, block_w, bar_h, stroke=0, fill=1)

    text(c, nombre, cx, base_nombre, BOLD, size, align="center")

    # --- Logos aliados: JUVIC e ICAM, en negro ---------------------------
    # El mismo ancho para los dos, para que se vean del mismo tamaño (JUVIC
    # es alto y angosto, ICAM ancho y bajo), alineados por abajo para que
    # sus letras queden en la misma línea, y centrados en el blanco entre la
    # franja negra de arriba y la barra del cargo.
    # Ajuste fino a ojo: ICAM un poco más arriba, para que se vea alineado.
    subir = {"juvic": 0, "icam": 1.2 * mm}
    aliados = [(n, LOGOS[n]) for n in ("juvic", "icam") if n in LOGOS]
    if aliados:
        w_logo, gap = 14 * mm, 3 * mm
        hs = [l["h"] * w_logo / l["w"] for _, l in aliados]
        arriba, abajo = top - BANDA_SUP, bar_y + bar_h
        base_logos = (arriba + abajo) / 2 - max(hs) / 2
        lx = cx - (w_logo * len(aliados) + gap * (len(aliados) - 1)) / 2
        for (n, logo), h in zip(aliados, hs):
            c.drawImage(logo["img"], lx, base_logos + subir[n], w_logo, h, mask="auto")
            lx += w_logo + gap

    # --- Un solo rol más, el siguiente en importancia, bajo el nombre ----
    if resto:
        segundo = resto[0].upper()
        rsize = base.fit_size(segundo, BOLD, 8, CARD_W - 14 * mm, 6)
        text(c, segundo, cx, base_nombre - 8 * mm, BOLD, rsize, align="center", charspace=0.5)

    # --- Franja de abajo con «STAFF» --------------------------------------
    c.setFillColor(NEGRO)
    c.rect(x, y, CARD_W, BANDA_INF, stroke=0, fill=1)
    ssize = base.fit_size("STAFF", HEAVY, 50, CARD_W - 12 * mm, 30)
    text(c, "STAFF", cx, y + BANDA_INF / 2 - ssize * 0.36, HEAVY, ssize, BLANCO, "center")

    # --- Marco, por dentro del borde: mide 8,9 x 11,2 cm exactos ----------
    marco = 0.9
    c.setStrokeColor(NEGRO)
    c.setLineWidth(marco)
    c.rect(x + marco / 2, y + marco / 2, CARD_W - marco, CARD_H - marco, stroke=1, fill=0)


def build_pdf(staff, out_path):
    c = canvas.Canvas(str(out_path), pagesize=base.letter)
    c.setTitle("Carnets del staff")
    for i, (name, zone, roles) in enumerate(staff):
        slot = i % 4
        if slot == 0:
            if i > 0:
                c.showPage()
            base.draw_cut_lines(c)
        col, row = slot % 2, slot // 2
        x = col * base.CELL_W + (base.CELL_W - CARD_W) / 2
        y = base.PAGE_H - row * base.CELL_H - (base.CELL_H - CARD_H) / 2 - CARD_H
        draw_card(c, x, y, name, zone, roles)
    c.save()


def main():
    ap = argparse.ArgumentParser(description="Genera carnets del staff en PDF.")
    ap.add_argument("lista", help="staff-carnets.csv (de la página) o un .xlsx con Nombre, Zona y Roles")
    ap.add_argument("salida", nargs="?", help="PDF de salida (por defecto carnets_staff.pdf)")
    ap.add_argument("--logos", help="carpeta con los logos (por defecto 'logos')")
    args = ap.parse_args()

    src = Path(args.lista)
    out = Path(args.salida) if args.salida else src.with_name("carnets_staff.pdf")
    load_logos(base.find_logos_dir(args.logos))
    staff = read_staff(src)
    if not staff:
        raise SystemExit("La lista no tiene nombres.")
    build_pdf(staff, out)
    print(f"Listo: {len(staff)} carnets de staff en {-(-len(staff) // 4)} páginas -> {out}")
    sin_zona = [n for n, z, _ in staff if not z]
    if sin_zona:
        print("Sin zona (sin marca de agua):", ", ".join(sin_zona))


if __name__ == "__main__":
    main()
