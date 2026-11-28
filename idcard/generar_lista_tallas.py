#!/usr/bin/env python3
"""
Lista de tallas de camisa de los participantes, en PDF carta, blanco y negro:
un resumen de cuántas camisas de cada talla (mujer / hombre), las personas
sin talla registrada, y la lista completa por número de camisa.

Uso:
    python generar_lista_tallas.py tallas.txt
    python generar_lista_tallas.py tallas.txt lista_tallas.pdf

tallas.txt: una línea por participante, campos separados por «|»:
    número|nombres|apellidos|sexo|talla|iglesia|edad
Se saca del servidor con una consulta a la base de datos.
"""
import argparse
import collections
import datetime
import sys

from reportlab.lib import colors
from reportlab.lib.pagesizes import letter
from reportlab.lib.styles import ParagraphStyle
from reportlab.lib.units import mm
from reportlab.platypus import Paragraph, SimpleDocTemplate, Spacer, Table, TableStyle

TALLAS = ["XS", "S", "M", "L", "XL", "XXL"]
GRIS, LINEA = colors.Color(0.88, 0.88, 0.88), colors.Color(0.6, 0.6, 0.6)
H1 = ParagraphStyle("h1", fontName="Helvetica-Bold", fontSize=18, leading=22)
SUB = ParagraphStyle("sub", fontName="Helvetica", fontSize=9.5, leading=13, textColor=colors.Color(0.3, 0.3, 0.3))
H2 = ParagraphStyle("h2", fontName="Helvetica-Bold", fontSize=13, leading=16, spaceBefore=4)
CELDA = ParagraphStyle("cell", fontName="Helvetica", fontSize=9, leading=11)


def leer(path):
    gente = []
    for line in open(path, encoding="utf-8"):
        r = line.rstrip("\n").split("|")
        if len(r) < 7 or not r[0].strip().isdigit():
            continue
        talla = r[4].strip().upper()
        gente.append(dict(num=int(r[0]), nombre=f"{r[1].strip()} {r[2].strip()}".replace("no lastname", "").strip(),
                          sexo=r[3].strip(), talla=talla if talla in TALLAS else "", iglesia=r[5].strip(),
                          edad=r[6].strip()))
    return gente


def tabla(data, anchos, total=False, centrar_desde=1):
    t = Table(data, colWidths=anchos, repeatRows=1, hAlign="LEFT")
    st = [("FONT", (0, 0), (-1, -1), "Helvetica", 9), ("VALIGN", (0, 0), (-1, -1), "MIDDLE"),
          ("LINEBELOW", (0, 0), (-1, -1), 0.3, LINEA), ("TOPPADDING", (0, 0), (-1, -1), 2.5),
          ("BOTTOMPADDING", (0, 0), (-1, -1), 2.5), ("FONT", (0, 0), (-1, 0), "Helvetica-Bold", 8.5),
          ("BACKGROUND", (0, 0), (-1, 0), GRIS)]
    if centrar_desde is not None:
        st.append(("ALIGN", (centrar_desde, 0), (-1, -1), "CENTER"))
    if total:
        st += [("FONT", (0, -1), (-1, -1), "Helvetica-Bold", 9), ("LINEABOVE", (0, -1), (-1, -1), 1, colors.black)]
    t.setStyle(TableStyle(st))
    return t


def construir(gente, salida):
    cuenta = collections.Counter((p["talla"], p["sexo"]) for p in gente)
    filas = TALLAS + ([""] if any(not p["talla"] for p in gente) else [])
    F = sum(1 for p in gente if p["sexo"] == "Femenino")
    M = sum(1 for p in gente if p["sexo"] == "Masculino")
    otros = len(gente) - F - M

    titulo = "Tallas de camisa de los participantes"
    story = [Paragraph(titulo, H1),
             Paragraph(f"Transformación Profunda · {len(gente)} participantes · {F} mujeres · {M} hombres · "
                       f"datos del servidor al {datetime.date.today():%d/%m/%Y}", SUB),
             Spacer(1, 6 * mm), Paragraph("Resumen por talla", H2), Spacer(1, 2 * mm)]
    cab = ["Talla", "Mujer", "Hombre"] + (["Sin dato de sexo"] if otros else []) + ["Total"]
    res = [cab]
    for t in filas:
        f, m = cuenta[(t, "Femenino")], cuenta[(t, "Masculino")]
        o = sum(n for (tt, s), n in cuenta.items() if tt == t and s not in ("Femenino", "Masculino"))
        res.append([t or "Sin talla", f, m] + ([o] if otros else []) + [f + m + o])
    res.append(["Total", F, M] + ([otros] if otros else []) + [len(gente)])
    story.append(tabla(res, [40 * mm] + [28 * mm] * (len(cab) - 1), total=True))

    sin = [p for p in gente if not p["talla"]]
    if sin:
        story += [Spacer(1, 6 * mm), Paragraph(f"Sin talla registrada ({len(sin)})", H2), Spacer(1, 2 * mm)]
        story.append(tabla([["#", "Nombre", "Sexo", "Iglesia"]] +
                           [[str(p["num"]), Paragraph(p["nombre"], CELDA), p["sexo"] or "—", p["iglesia"]] for p in sin],
                           [14 * mm, 80 * mm, 26 * mm, 60 * mm], centrar_desde=None))

    story += [Spacer(1, 8 * mm), Paragraph("Lista por número de camisa", H2), Spacer(1, 2 * mm)]
    lista = [["#", "Nombre", "Sexo", "Talla", "Iglesia"]] + [
        [str(p["num"]), Paragraph(p["nombre"], CELDA), {"Femenino": "Mujer", "Masculino": "Hombre"}.get(p["sexo"], "—"),
         p["talla"] or "—", Paragraph(p["iglesia"], CELDA)] for p in sorted(gente, key=lambda p: p["num"])]
    t = tabla(lista, [14 * mm, 78 * mm, 20 * mm, 16 * mm, 52 * mm], centrar_desde=None)
    t.setStyle(TableStyle([("ALIGN", (0, 0), (0, -1), "RIGHT"), ("ALIGN", (2, 0), (3, -1), "CENTER"),
                           ("FONT", (3, 1), (3, -1), "Helvetica-Bold", 9.5)]))
    story.append(t)

    def pie(canv, doc):
        canv.saveState()
        canv.setFont("Helvetica", 8)
        canv.setFillColor(colors.Color(0.4, 0.4, 0.4))
        canv.drawString(18 * mm, 10 * mm, f"{titulo} · Transformación Profunda")
        canv.drawRightString(letter[0] - 18 * mm, 10 * mm, f"Página {doc.page}")
        canv.restoreState()

    SimpleDocTemplate(salida, pagesize=letter, leftMargin=18 * mm, rightMargin=18 * mm, topMargin=16 * mm,
                      bottomMargin=18 * mm, title=titulo).build(story, onFirstPage=pie, onLaterPages=pie)
    print(f"Listo: {len(gente)} participantes, {len(sin)} sin talla -> {salida}")
    for t in filas:
        print(f"  {t or 'Sin talla':9} mujer {cuenta[(t, 'Femenino')]:3}  hombre {cuenta[(t, 'Masculino')]:3}")


def main():
    ap = argparse.ArgumentParser(description="Lista de tallas de camisa en PDF.")
    ap.add_argument("tallas", help="archivo con una línea por participante (ver arriba)")
    ap.add_argument("salida", nargs="?", default="lista_tallas_camisas.pdf", help="PDF de salida")
    a = ap.parse_args()
    gente = leer(a.tallas)
    if not gente:
        sys.exit("El archivo no tiene participantes.")
    construir(gente, a.salida)


if __name__ == "__main__":
    main()
