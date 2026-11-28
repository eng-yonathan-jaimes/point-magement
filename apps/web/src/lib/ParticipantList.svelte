<script lang="ts">
  // The participant list by church and sex, as a printable Letter page:
  // a summary per church, then each church's women and men (and anyone
  // whose sex is not on their form), sorted by name. Optionally with the
  // document type and number. Built here from the server's live data; the
  // browser's print window prints it or saves it as a PDF. Admins only, as
  // the sex and documents come from the sign-up forms.
  import { get, getList } from "./api";
  import { errorText } from "./format";
  import { liveLoad } from "./live";
  import type { Church, Participant, Registration, RegistrationBook } from "./types";

  let { withDocuments, onclose }: { withDocuments: boolean; onclose: () => void } = $props();

  let people = $state<Participant[]>([]);
  let churches = $state<Church[]>([]);
  let forms = $state<Registration[]>([]);
  let loaded = $state(false);
  let error = $state("");

  /**
   * Loads what the list shows.
   * () -> people, churches and forms from the server
   */
  async function load() {
    try {
      const [p, c, book] = await Promise.all([
        getList<Participant>("Participant", "/v1/participants"),
        getList<Church>("Church", "/v1/churches"),
        get<RegistrationBook>("RegistrationBook", "/v1/registrations"),
      ]);
      people = p;
      churches = c;
      forms = book.registrations;
      loaded = true;
    } catch (e) {
      error = errorText(e);
    }
  }
  liveLoad(["participants", "churches", "registrations"], load);

  const DOC_ABBR: Record<string, string> = {
    "cédula de ciudadanía": "CC",
    "tarjeta de identidad": "TI",
    "cédula de extranjería": "CE",
    "registro civil": "RC",
    pasaporte: "PAS",
    ppt: "PPT",
    contraseña: "CONTRASEÑA",
  };

  type Sex = "Femenino" | "Masculino" | "";
  interface Row {
    number: number;
    name: string;
    age: string;
    doc: string;
    docNumber: string;
  }
  interface ChurchBlock {
    name: string;
    bySex: Record<Sex, Row[]>;
    total: number;
  }

  const SEXES: { key: Sex; one: string; many: string }[] = [
    { key: "Femenino", one: "Mujer", many: "Mujeres" },
    { key: "Masculino", one: "Hombre", many: "Hombres" },
    { key: "", one: "Sexo sin registrar", many: "Sexo sin registrar" },
  ];

  /**
   * Active participants grouped by church, then sex, each list by name.
   * 142 participants -> 19 churches with their women and men
   */
  const blocks = $derived.by((): ChurchBlock[] => {
    const formOf = new Map(forms.filter((f) => f.number !== null).map((f) => [f.number, f]));
    const churchName = new Map(churches.map((c) => [c.id, c.name]));
    const by = new Map<string, ChurchBlock>();
    for (const p of people.filter((q) => q.active)) {
      const form = formOf.get(p.number);
      const church = (p.church_id ? churchName.get(p.church_id) : null) ?? form?.church ?? "Sin iglesia";
      const sex: Sex = form?.sex === "Femenino" || form?.sex === "Masculino" ? form.sex : "";
      const block = by.get(church) ?? { name: church, bySex: { Femenino: [], Masculino: [], "": [] }, total: 0 };
      block.bySex[sex].push({
        number: p.number,
        name: `${p.first_name} ${p.last_name}`.replace("no lastname", "").trim(),
        age: String(p.age ?? form?.age ?? "—"),
        doc: form?.doc_type ? (DOC_ABBR[form.doc_type.trim().toLowerCase()] ?? form.doc_type) : "—",
        docNumber: form?.doc_number?.trim() || "—",
      });
      block.total += 1;
      by.set(church, block);
    }
    for (const b of by.values()) {
      for (const s of SEXES) b.bySex[s.key].sort((x, y) => x.name.localeCompare(y.name, "es"));
    }
    return [...by.values()].sort((a, b) => a.name.localeCompare(b.name, "es"));
  });

  const count = (sex: Sex) => blocks.reduce((n, b) => n + b.bySex[sex].length, 0);
  const women = $derived(count("Femenino"));
  const men = $derived(count("Masculino"));
  const unknown = $derived(count(""));
  const total = $derived(women + men + unknown);
  const today = new Date().toLocaleDateString("es-CO", { day: "2-digit", month: "2-digit", year: "numeric" });

  /**
   * One or many.
   * (1, "hombre", "hombres") -> "1 hombre"
   */
  function plural(n: number, one: string, many: string): string {
    return `${n} ${n === 1 ? one : many}`;
  }
</script>

<div class="print-doc">
  <div class="toolbar no-print">
    <button class="primary" onclick={() => window.print()} disabled={!loaded}>Imprimir / Guardar PDF</button>
    <button class="ghost" onclick={onclose}>Cerrar</button>
    <span class="muted small">En la ventana de impresión elija «Guardar como PDF» o una impresora, papel Carta.</span>
  </div>
  {#if error}<p class="error no-print">{error}</p>{/if}

  <article class="paper">
    <h1>Participantes por iglesia y sexo{withDocuments ? ", con documento" : ""}</h1>
    <p class="sub">
      Transformación Profunda · {total} participantes · {plural(women, "mujer", "mujeres")} · {plural(men, "hombre", "hombres")}
      {#if unknown} · {unknown} sin sexo registrado{/if} · {blocks.length} iglesias · datos del servidor al {today}
    </p>

    <h2>Resumen</h2>
    <table class="summary">
      <thead>
        <tr>
          <th>Iglesia</th><th class="c">Mujeres</th><th class="c">Hombres</th>
          {#if unknown}<th class="c">Sin dato</th>{/if}<th class="c">Total</th>
        </tr>
      </thead>
      <tbody>
        {#each blocks as b (b.name)}
          <tr>
            <td>{b.name}</td><td class="c">{b.bySex.Femenino.length}</td><td class="c">{b.bySex.Masculino.length}</td>
            {#if unknown}<td class="c">{b.bySex[""].length}</td>{/if}<td class="c">{b.total}</td>
          </tr>
        {/each}
      </tbody>
      <tfoot>
        <tr>
          <td>Total</td><td class="c">{women}</td><td class="c">{men}</td>
          {#if unknown}<td class="c">{unknown}</td>{/if}<td class="c">{total}</td>
        </tr>
      </tfoot>
    </table>

    {#each blocks as b (b.name)}
      <section class="church">
        <h2>{b.name}</h2>
        <p class="sub">
          {plural(b.total, "participante", "participantes")} · {plural(b.bySex.Femenino.length, "mujer", "mujeres")} ·
          {plural(b.bySex.Masculino.length, "hombre", "hombres")}{#if b.bySex[""].length} · {b.bySex[""].length} sin sexo registrado{/if}
        </p>
        {#each SEXES as s (s.key)}
          {@const rows = b.bySex[s.key]}
          {#if rows.length}
            <div class="group">
              <h3>{rows.length === 1 ? s.one : s.many} ({rows.length})</h3>
              <table>
                <thead>
                  <tr>
                    <th class="r num">#</th><th>Nombre</th><th class="c age">Edad</th>
                    {#if withDocuments}<th class="c doc">Tipo doc.</th><th class="docnum">Número de documento</th>{/if}
                  </tr>
                </thead>
                <tbody>
                  {#each rows as r (r.number)}
                    <tr>
                      <td class="r">{r.number}</td><td>{r.name}</td><td class="c">{r.age}</td>
                      {#if withDocuments}<td class="c">{r.doc}</td><td>{r.docNumber}</td>{/if}
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {/if}
        {/each}
      </section>
    {/each}
    {#if loaded && blocks.length === 0}<p>No hay participantes activos.</p>{/if}
  </article>
</div>

<style>
  .print-doc {
    position: fixed;
    inset: 0;
    z-index: 50;
    overflow: auto;
    background: #6b7180;
    padding: 0 16px 40px;
  }
  .toolbar {
    position: sticky;
    top: 0;
    display: flex;
    gap: 10px;
    align-items: center;
    flex-wrap: wrap;
    padding: 12px 0;
    background: #6b7180;
  }
  .toolbar .muted { color: #eef0f4; }
  /* A sheet of Letter paper on screen: 215.9 mm wide, 18 mm side margins. */
  .paper {
    width: min(215.9mm, 100%);
    margin: 0 auto;
    padding: 16mm 18mm;
    background: white;
    color: black;
    font: 9pt/1.35 Arial, Helvetica, sans-serif;
    box-shadow: 0 2px 12px rgb(0 0 0 / 0.4);
  }
  h1 { font-size: 18pt; margin: 0 0 2pt; color: black; }
  h2 { font-size: 13pt; margin: 14pt 0 1pt; color: black; }
  h3 { font-size: 9.5pt; margin: 8pt 0 3pt; color: #404040; text-transform: none; letter-spacing: 0; }
  .sub { color: #4d4d4d; font-size: 9.5pt; margin: 0 0 6pt; }
  table { border-collapse: collapse; width: auto; margin: 0; }
  th, td { padding: 2.5pt 5pt; border-bottom: 0.3pt solid #999; color: black; text-align: left; font-size: 9pt; }
  th { background: #e0e0e0; font-weight: 700; font-size: 8.5pt; }
  .summary td:first-child, .summary th:first-child { width: 88mm; }
  .summary th.c, .summary td.c { width: 22mm; }
  tfoot td { font-weight: 700; border-top: 1pt solid black; }
  .num { width: 12mm; }
  td:nth-child(2), th:nth-child(2) { width: 86mm; }
  .age { width: 13mm; }
  .doc { width: 20mm; }
  .docnum { width: 38mm; }
  .c { text-align: center; }
  .r { text-align: right; }
  /* Keep a church's heading with its first rows, and small groups whole. */
  .church h2, .church .sub { break-after: avoid; }
  .group { break-inside: avoid; }
  thead { display: table-header-group; }
  tr { break-inside: avoid; }

  @media print {
    @page { size: letter; margin: 16mm 18mm; }
    .print-doc { position: static; overflow: visible; background: white; padding: 0; }
    .paper { width: auto; padding: 0; box-shadow: none; }
  }
</style>
