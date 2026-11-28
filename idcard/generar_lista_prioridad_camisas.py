#!/usr/bin/env python3
"""
Prioridad de camisas por fecha de inscripción, en PDF carta, blanco y negro.

Los participantes activos, en el orden en que se inscribieron:
  PRIORIDAD     inscritos antes de la fecha de corte: su camisa está asegurada
  POSIBLEMENTE  los siguientes N (las camisas sobrantes): pueden recibir una
  MUY TARDE     el resto (incluye a quien no tiene fecha): no reciben camisa

Uso:
    python generar_lista_prioridad_camisas.py datos.txt
    python generar_lista_prioridad_camisas.py datos.txt salida.pdf --corte 2026-11-16 --sobrantes 10

datos.txt: una línea por participante activo, ya ordenada por fecha de
inscripción (sin fecha al final), campos separados por «|»:
    número|nombres|apellidos|sexo|talla|iglesia|fecha (AAAA-MM-DD HH:MM o vacía)
"""
import argparse
import collections
import datetime

from reportlab.lib import colors
from reportlab.lib.pagesizes import letter
from reportlab.lib.styles import ParagraphStyle
from reportlab.lib.units import mm
from reportlab.platypus import (CondPageBreak, KeepTogether, Paragraph, SimpleDocTemplate, Spacer, Table,
                                TableStyle)

TALLAS = ["XS", "S", "M", "L", "XL", "XXL", ""]
ESTADOS = [("prioridad", "PRIORIDAD"), ("posible", "POSIBLEMENTE"), ("tarde", "MUY TARDE")]
GRIS, LINEA = colors.Color(0.88, 0.88, 0.88), colors.Color(0.6, 0.6, 0.6)
H1 = ParagraphStyle("h1", fontName="Helvetica-Bold", fontSize=18, leading=22)
SUB = ParagraphStyle("sub", fontName="Helvetica", fontSize=9.5, leading=13, textColor=colors.Color(0.3, 0.3, 0.3))
H2 = ParagraphStyle("h2", fontName="Helvetica-Bold", fontSize=13, leading=16, spaceBefore=4)
TXT = ParagraphStyle("txt", fontName="Helvetica", fontSize=9, leading=12)
CELDA = ParagraphStyle("cell", fontName="Helvetica", fontSize=8.5, leading=10.5)


def leer(path):
    gente = []
    for line in open(path, encoding="utf-8"):
        r = line.rstrip("\n").split("|")
        if len(r) < 7 or not r[0].strip().isdigit():
            continue
        talla = r[4].strip().upper()
        gente.append(dict(num=int(r[0]), nombre=f"{r[1].strip()} {r[2].strip()}".replace("no lastname", "").strip(),
                          sexo={"Femenino": "Mujer", "Masculino": "Hombre"}.get(r[3].strip(), "—"),
                          talla=talla if talla in TALLAS else "", iglesia=r[5].strip() or "Sin iglesia",
                          fecha=r[6].strip()))
    return gente


def clasificar(gente, corte, sobrantes):
    """Pone orden y estado a cada uno, en el orden del archivo."""
    posibles = 0
    for i, p in enumerate(gente, start=1):
        p["orden"] = i
        if p["fecha"] and p["fecha"] < corte:
            p["estado"] = "prioridad"
        elif posibles < sobrantes and p["fecha"]:
            p["estado"] = "posible"
            posibles += 1
        else:
            p["estado"] = "tarde"


def tabla(data, anchos, total=False):
    t = Table(data, colWidths=anchos, repeatRows=1, hAlign="LEFT")
    st = [("FONT", (0, 0), (-1, -1), "Helvetica", 8.5), ("VALIGN", (0, 0), (-1, -1), "MIDDLE"),
          ("LINEBELOW", (0, 0), (-1, -1), 0.3, LINEA), ("TOPPADDING", (0, 0), (-1, -1), 2.2),
          ("BOTTOMPADDING", (0, 0), (-1, -1), 2.2), ("FONT", (0, 0), (-1, 0), "Helvetica-Bold", 8),
          ("BACKGROUND", (0, 0), (-1, 0), GRIS)]
    if total:
        st += [("FONT", (0, -1), (-1, -1), "Helvetica-Bold", 8.5), ("LINEABOVE", (0, -1), (-1, -1), 1, colors.black)]
    t.setStyle(TableStyle(st))
    return t


def marcar_estados(t, filas, col):
    """PRIORIDAD en negrita; POSIBLEMENTE sombreado; MUY TARDE en gris."""
    st = []
    for i, p in enumerate(filas, start=1):
        if p["estado"] == "prioridad":
            st.append(("FONT", (col, i), (col, i), "Helvetica-Bold", 8.5))
        elif p["estado"] == "posible":
            st += [("BACKGROUND", (0, i), (-1, i), colors.Color(0.93, 0.93, 0.93)),
                   ("FONT", (col, i), (col, i), "Helvetica-BoldOblique", 8.5)]
        else:
            st.append(("TEXTCOLOR", (0, i), (-1, i), colors.Color(0.45, 0.45, 0.45)))
    t.setStyle(TableStyle(st))


def fecha_corta(f):
    if not f:
        return "sin fecha"
    d = datetime.datetime.strptime(f, "%Y-%m-%d %H:%M")
    return d.strftime("%d/%m/%Y %H:%M")


def construir(gente, salida, corte, sobrantes):
    clasificar(gente, corte, sobrantes)
    etiqueta = dict(ESTADOS)
    n = collections.Counter(p["estado"] for p in gente)
    corte_txt = datetime.date.fromisoformat(corte).strftime("%d/%m/%Y")
    titulo = "Camisas: prioridad por fecha de inscripción"

    story = [Paragraph(titulo, H1),
             Paragraph(f"Transformación Profunda · {len(gente)} participantes activos, en el orden en que se "
                       f"inscribieron · datos del servidor al {datetime.date.today():%d/%m/%Y}", SUB),
             Spacer(1, 4 * mm),
             Paragraph(f"<b>PRIORIDAD ({n['prioridad']})</b>: inscritos antes del {corte_txt}; su camisa está "
                       f"asegurada. <b><i>POSIBLEMENTE ({n['posible']})</i></b>: los siguientes {sobrantes} por fecha; "
                       f"pueden recibir una de las {sobrantes} camisas sobrantes. <b>MUY TARDE ({n['tarde']})</b>: "
                       f"el resto, incluidos quienes no tienen fecha de inscripción; no reciben camisa.", TXT),
             Spacer(1, 5 * mm), Paragraph("Resumen por talla", H2), Spacer(1, 2 * mm)]

    cuenta = collections.Counter((p["talla"], p["estado"]) for p in gente)
    tallas = [t for t in TALLAS if any(p["talla"] == t for p in gente)]
    res = [["Talla"] + [e for _, e in ESTADOS] + ["Total"]]
    for t in tallas:
        fila = [cuenta[(t, k)] for k, _ in ESTADOS]
        res.append([t or "Sin talla"] + fila + [sum(fila)])
    res.append(["Total"] + [n[k] for k, _ in ESTADOS] + [len(gente)])
    t = tabla(res, [34 * mm, 32 * mm, 34 * mm, 32 * mm, 24 * mm], total=True)
    t.setStyle(TableStyle([("ALIGN", (1, 0), (-1, -1), "CENTER")]))
    story.append(t)

    for clave, titulo_lista in (("posible", "POSIBLEMENTE: los siguientes en el orden de inscripción"),
                                ("tarde", "MUY TARDE: sin camisa")):
        lista = [p for p in gente if p["estado"] == clave]
        if not lista:
            continue
        story += [Spacer(1, 6 * mm),
                  KeepTogether([Paragraph(f"{titulo_lista} ({len(lista)})", H2), Spacer(1, 2 * mm),
                                tabla([["Orden", "#", "Nombre", "Talla", "Iglesia", "Inscripción"]] +
                                      [[str(p["orden"]), str(p["num"]), Paragraph(p["nombre"], CELDA), p["talla"] or "—",
                                        Paragraph(p["iglesia"], CELDA), fecha_corta(p["fecha"])] for p in lista],
                                      [13 * mm, 11 * mm, 62 * mm, 13 * mm, 47 * mm, 30 * mm])])]

    story += [Spacer(1, 6 * mm), Paragraph("Por iglesia y talla", H2)]
    por_iglesia = collections.defaultdict(list)
    for p in gente:
        por_iglesia[p["iglesia"]].append(p)
    for iglesia in sorted(por_iglesia, key=str.lower):
        lista = sorted(por_iglesia[iglesia], key=lambda p: (TALLAS.index(p["talla"]), p["nombre"].lower()))
        c = collections.Counter(p["estado"] for p in lista)
        resumen = " · ".join(f"{c[k]} {e.lower()}" for k, e in ESTADOS if c[k])
        data = [["#", "Nombre", "Sexo", "Talla", "Inscripción", "Camisa"]] + [
            [str(p["num"]), Paragraph(p["nombre"], CELDA), p["sexo"], p["talla"] or "—", fecha_corta(p["fecha"]),
             etiqueta[p["estado"]]] for p in lista]
        t = tabla(data, [11 * mm, 66 * mm, 16 * mm, 13 * mm, 30 * mm, 30 * mm])
        t.setStyle(TableStyle([("ALIGN", (0, 0), (0, -1), "RIGHT"), ("ALIGN", (3, 0), (3, -1), "CENTER")]))
        marcar_estados(t, lista, 5)
        story += [CondPageBreak(40 * mm), Spacer(1, 5 * mm),
                  KeepTogether([Paragraph(iglesia, ParagraphStyle("h3", parent=H2, fontSize=11.5, leading=14)),
                                Paragraph(f"{len(lista)} {'participante' if len(lista) == 1 else 'participantes'} · {resumen}", SUB), Spacer(1, 1.5 * mm)]
                               + ([t] if len(lista) <= 12 else [])),
                  ]
        if len(lista) > 12:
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
    print(f"Listo: {len(gente)} participantes · prioridad {n['prioridad']} · posiblemente {n['posible']} · "
          f"muy tarde {n['tarde']} -> {salida}")
    return gente


def main():
    ap = argparse.ArgumentParser(description="Prioridad de camisas por fecha de inscripción, en PDF.")
    ap.add_argument("datos", help="archivo con una línea por participante activo, en orden de inscripción")
    ap.add_argument("salida", nargs="?", default="camisas_prioridad_por_inscripcion.pdf")
    ap.add_argument("--corte", default="2026-11-16", help="fecha de corte, AAAA-MM-DD (antes de ella: prioridad)")
    ap.add_argument("--sobrantes", type=int, default=10, help="camisas sobrantes para los siguientes")
    a = ap.parse_args()
    construir(leer(a.datos), a.salida, a.corte, a.sobrantes)


if __name__ == "__main__":
    main()
