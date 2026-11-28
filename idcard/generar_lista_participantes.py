#!/usr/bin/env python3
"""
Lista de participantes por iglesia y sexo, en PDF carta, en blanco y negro:
un resumen por iglesia y, para cada iglesia, Mujeres y Hombres (y «Sexo sin
registrar» si falta el dato) con número, nombre y edad; con --documento,
también el tipo y el número de documento.

Uso:
    python generar_lista_participantes.py personas.txt
    python generar_lista_participantes.py personas.txt --documento

personas.txt: una línea por participante, campos separados por «|»:
    número|nombres|apellidos|edad|iglesia|sexo|tipo de documento|número de documento
Se saca del servidor (ver la conversación de soporte) con una consulta a la
base de datos.
"""
import argparse
import collections
import datetime
import sys

from reportlab.lib import colors
from reportlab.lib.pagesizes import letter
from reportlab.lib.styles import ParagraphStyle
from reportlab.lib.units import mm
from reportlab.platypus import (CondPageBreak, KeepTogether, Paragraph, SimpleDocTemplate, Spacer,
                                Table, TableStyle)

ABREVIATURA = {"cédula de ciudadanía": "CC", "tarjeta de identidad": "TI", "cédula de extranjería": "CE",
               "registro civil": "RC", "pasaporte": "PAS", "ppt": "PPT", "contraseña": "CONTRASEÑA"}
SEXOS = [("Femenino", "Mujer", "Mujeres"), ("Masculino", "Hombre", "Hombres"),
         ("", "Sexo sin registrar", "Sexo sin registrar")]
GRIS, LINEA = colors.Color(0.88, 0.88, 0.88), colors.Color(0.6, 0.6, 0.6)
H1 = ParagraphStyle("h1", fontName="Helvetica-Bold", fontSize=18, leading=22)
SUB = ParagraphStyle("sub", fontName="Helvetica", fontSize=9.5, leading=13, textColor=colors.Color(0.3, 0.3, 0.3))
H2 = ParagraphStyle("h2", fontName="Helvetica-Bold", fontSize=13, leading=16, spaceBefore=4)
H3 = ParagraphStyle("h3", fontName="Helvetica-Bold", fontSize=9.5, leading=12, textColor=colors.Color(0.25, 0.25, 0.25))
CELDA = ParagraphStyle("cell", fontName="Helvetica", fontSize=9, leading=11)


def leer(path):
    gente = []
    for line in open(path, encoding="utf-8"):
        r = line.rstrip("\n").split("|")
        if len(r) < 8 or not r[0].strip().isdigit():
            continue
        gente.append(dict(num=int(r[0]), nombre=f"{r[1].strip()} {r[2].strip()}".replace("no lastname", "").strip(),
                          edad=r[3].strip(), iglesia=r[4].strip() or "Sin iglesia",
                          sexo=r[5] if r[5] in ("Femenino", "Masculino") else "",
                          doc=ABREVIATURA.get(r[6].strip().lower(), r[6].strip()), docnum=r[7].strip()))
    return gente


def plural(n, uno, varios):
    return f"{n} {uno if n == 1 else varios}"


def tabla(data, anchos, total=False):
    t = Table(data, colWidths=anchos, repeatRows=1, hAlign="LEFT")
    st = [("FONT", (0, 0), (-1, -1), "Helvetica", 9), ("VALIGN", (0, 0), (-1, -1), "MIDDLE"),
          ("LINEBELOW", (0, 0), (-1, -1), 0.3, LINEA), ("TOPPADDING", (0, 0), (-1, -1), 2.5),
          ("BOTTOMPADDING", (0, 0), (-1, -1), 2.5), ("FONT", (0, 0), (-1, 0), "Helvetica-Bold", 8.5),
          ("BACKGROUND", (0, 0), (-1, 0), GRIS)]
    if total:
        st += [("FONT", (0, -1), (-1, -1), "Helvetica-Bold", 9), ("LINEABOVE", (0, -1), (-1, -1), 1, colors.black)]
    t.setStyle(TableStyle(st))
    return t


def tabla_personas(lista, documento):
    lista = sorted(lista, key=lambda p: p["nombre"].lower())
    if documento:
        data = [["#", "Nombre", "Edad", "Tipo doc.", "Número de documento"]] + [
            [str(p["num"]), Paragraph(p["nombre"], CELDA), p["edad"] or "—", p["doc"] or "—", p["docnum"] or "—"]
            for p in lista]
        t = tabla(data, [12 * mm, 86 * mm, 13 * mm, 20 * mm, 38 * mm])
        t.setStyle(TableStyle([("ALIGN", (0, 0), (0, -1), "RIGHT"), ("ALIGN", (2, 0), (3, -1), "CENTER")]))
    else:
        data = [["#", "Nombre", "Edad"]] + [[str(p["num"]), Paragraph(p["nombre"], CELDA), p["edad"] or "—"]
                                            for p in lista]
        t = tabla(data, [14 * mm, 110 * mm, 16 * mm])
        t.setStyle(TableStyle([("ALIGN", (0, 0), (0, -1), "RIGHT"), ("ALIGN", (2, 0), (2, -1), "CENTER")]))
    return t


def construir(gente, salida, documento):
    por = collections.defaultdict(lambda: {"Femenino": [], "Masculino": [], "": []})
    for p in gente:
        por[p["iglesia"]][p["sexo"]].append(p)
    iglesias = sorted(por, key=str.lower)
    F, M, U = (sum(len(por[c][k]) for c in iglesias) for k in ("Femenino", "Masculino", ""))
    titulo = "Participantes por iglesia y sexo" + (", con documento" if documento else "")

    story = [Paragraph(titulo, H1),
             Paragraph(f"Transformación Profunda · {len(gente)} participantes · {F} mujeres · {M} hombres"
                       + (f" · {U} sin sexo registrado" if U else "") + f" · {len(iglesias)} iglesias · "
                       f"datos del servidor al {datetime.date.today():%d/%m/%Y}", SUB),
             Spacer(1, 6 * mm), Paragraph("Resumen", H2), Spacer(1, 2 * mm)]
    cab = ["Iglesia", "Mujeres", "Hombres"] + (["Sin dato"] if U else []) + ["Total"]
    res = [cab]
    for c in iglesias:
        f, m, u = (len(por[c][k]) for k in ("Femenino", "Masculino", ""))
        res.append([c, f, m] + ([u] if U else []) + [f + m + u])
    res.append(["Total", F, M] + ([U] if U else []) + [F + M + U])
    t = tabla(res, [88 * mm] + [22 * mm] * (len(cab) - 1), total=True)
    t.setStyle(TableStyle([("ALIGN", (1, 0), (-1, -1), "CENTER")]))
    story.append(t)

    for c in iglesias:
        story += [CondPageBreak(45 * mm), Spacer(1, 7 * mm)]
        n = [len(por[c][k]) for k, _, _ in SEXOS]
        linea = (f"{plural(sum(n), 'participante', 'participantes')} · {plural(n[0], 'mujer', 'mujeres')} · "
                 f"{plural(n[1], 'hombre', 'hombres')}" + (f" · {n[2]} sin sexo registrado" if n[2] else ""))
        cabecera = [Paragraph(c, H2), Paragraph(linea, SUB), Spacer(1, 2.5 * mm)]
        bloques = [[Paragraph(f"{varios if len(por[c][k]) != 1 else uno} ({len(por[c][k])})", H3),
                    Spacer(1, 1.5 * mm), tabla_personas(por[c][k], documento), Spacer(1, 4 * mm)]
                   for k, uno, varios in SEXOS if por[c][k]]
        story += [KeepTogether(cabecera + bloques[0][:3]), bloques[0][3]]
        for b in bloques[1:]:
            story += [KeepTogether(b[:3]), b[3]]

    def pie(canv, doc):
        canv.saveState()
        canv.setFont("Helvetica", 8)
        canv.setFillColor(colors.Color(0.4, 0.4, 0.4))
        canv.drawString(18 * mm, 10 * mm, f"{titulo} · Transformación Profunda")
        canv.drawRightString(letter[0] - 18 * mm, 10 * mm, f"Página {doc.page}")
        canv.restoreState()

    SimpleDocTemplate(salida, pagesize=letter, leftMargin=18 * mm, rightMargin=18 * mm, topMargin=16 * mm,
                      bottomMargin=18 * mm, title=titulo).build(story, onFirstPage=pie, onLaterPages=pie)
    print(f"Listo: {len(gente)} participantes ({F} mujeres, {M} hombres"
          + (f", {U} sin sexo" if U else "") + f") -> {salida}")


def main():
    ap = argparse.ArgumentParser(description="Lista de participantes por iglesia y sexo, en PDF.")
    ap.add_argument("personas", help="archivo con una línea por participante (ver arriba)")
    ap.add_argument("salida", nargs="?", help="PDF de salida")
    ap.add_argument("--documento", action="store_true", help="incluir tipo y número de documento")
    a = ap.parse_args()
    salida = a.salida or ("participantes_por_iglesia_y_sexo_con_documento.pdf" if a.documento
                          else "participantes_por_iglesia_y_sexo.pdf")
    gente = leer(a.personas)
    if not gente:
        sys.exit("El archivo no tiene participantes.")
    construir(gente, salida, a.documento)


if __name__ == "__main__":
    main()
