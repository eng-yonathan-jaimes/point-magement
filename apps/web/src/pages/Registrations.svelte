<script lang="ts">
  // The sign-up workbook, for admins only: registration forms, guardian
  // permits, who withdrew, the staff list and the shirt size replies. Loaded
  // once from the Excel file, then kept here row by row.
  import { liveLoad } from "../lib/live";
  import { setSub, subOr } from "../lib/router.svelte";
  import { get, getList, post, saveBlob } from "../lib/api";
  import { errorText, intOrNull } from "../lib/format";
  import Modal from "../lib/Modal.svelte";
  import { STAFF_ROLES } from "../lib/types";
  import type {
    Church,
    GuardianPermit,
    Participant,
    Registration,
    RegistrationBook,
    RegistrationImportResponse,
    Saved,
    SizeItem,
    SizeReply,
    StaffMember,
  } from "../lib/types";

  type Tab = "forms" | "permits" | "withdrawn" | "staff" | "sizes";

  let book = $state<RegistrationBook>({
    registrations: [],
    permits: [],
    withdrawn: [],
    staff: [],
    size_replies: [],
  });
  const TAB_IDS = ["forms", "permits", "withdrawn", "staff", "sizes"] as const;
  // Kept in the address, so a reload stays on the same tab.
  let tab = $state<Tab>(subOr(TAB_IDS, "forms"));
  let search = $state("");
  let church = $state("");
  let error = $state("");
  let message = $state("");
  let notes = $state<string[]>([]);
  let busy = $state(false);

  /**
   * Loads everything.
   * GET /v1/registrations -> book = { registrations: [143], .. }
   */
  async function load() {
    try {
      [book, churchList, people] = await Promise.all([
        get<RegistrationBook>("RegistrationBook", "/v1/registrations"),
        getList<Church>("Church", "/v1/churches"),
        getList<Participant>("Participant", "/v1/participants"),
      ]);
    } catch (e) {
      error = errorText(e);
    }
  }
  // Participant numbers shown here change with the participant list, and
  // the church choices with the churches page.
  liveLoad(["registrations", "participants", "churches"], load);

  /** The churches registered on the server, for the church dropdown. */
  let churchList = $state<Church[]>([]);
  /** Every participant, to find the minors whose permits are needed. */
  let people = $state<Participant[]>([]);

  /**
   * Runs an action with the busy flag and the error line.
   * (save) -> busy while it runs, error text if it fails
   */
  async function run(action: () => Promise<unknown>) {
    busy = true;
    error = "";
    message = "";
    try {
      await action();
      await load();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  // ------------------------------------------------------------- searching

  /**
   * Lower case, no accents.
   * " José " -> "jose"
   */
  function plain(text: string | null | undefined): string {
    return (text ?? "").normalize("NFD").replace(/\p{Diacritic}/gu, "").toLowerCase().trim();
  }

  /**
   * Matches the search box against some fields.
   * ("ana", ["Ana Gómez", "La Sabana"]) -> true
   */
  function matches(...fields: (string | number | null | undefined)[]): boolean {
    const q = plain(search);
    return !q || fields.some((f) => plain(f === null || f === undefined ? "" : String(f)).includes(q));
  }

  const churches = $derived(
    [...new Set(book.registrations.map((r) => r.church ?? "").filter((c) => c))].sort((a, b) =>
      a.localeCompare(b),
    ),
  );

  const forms = $derived(
    book.registrations.filter(
      (r) =>
        (!church || r.church === church) &&
        matches(r.number, r.first_name, r.last_name, r.doc_number, r.church, r.phone, r.email, r.youth_leader),
    ),
  );
  // ---------------------------------------------------------- permits

  /** Under this age a participant needs their legal representative's permit. */
  const ADULT_AGE = 18;

  type PermitState = "done" | "asked" | "waiting";

  /** A minor and what is known about their representative's permit. */
  interface MinorRow {
    participant: Participant;
    name: string;
    age: number | null;
    church: string;
    form: Registration | null;
    permit: GuardianPermit | null;
    guardian: string;
    guardianDoc: string;
    photo: string;
    missing: string[];
    state: PermitState;
  }

  /**
   * Every active participant under 18, or of unknown age, with the
   * representative's name, document and photo link from their form, or
   * from the «doc» sheet when the form lacks them. Complete is «Listo»;
   * otherwise «Solicitado» once someone marked it asked, else «En espera».
   * participant #12, 15, form with all three -> { state: "done" }
   */
  const minors = $derived.by((): MinorRow[] => {
    const formOf = new Map(book.registrations.filter((r) => r.number !== null).map((r) => [r.number, r]));
    const permitOf = new Map(book.permits.filter((p) => p.number !== null).map((p) => [p.number, p]));
    const churchName = new Map(churchList.map((c) => [c.id, c.name]));
    return people
      .filter((p) => p.active)
      .map((p): MinorRow => {
        const form = formOf.get(p.number) ?? null;
        const permit = permitOf.get(p.number) ?? null;
        const age = p.age ?? form?.age ?? permit?.age ?? null;
        const guardian = (form?.guardian_name || permit?.guardian_name || "").trim();
        const docType = form?.guardian_doc_number ? form.guardian_doc_type : permit?.guardian_doc_type;
        const docNumber = (form?.guardian_doc_number || permit?.guardian_doc_number || "").trim();
        const photo = (form?.guardian_doc_photo ?? "").trim();
        const missing = [
          !guardian && "nombre del representante",
          !docNumber && "documento",
          !photo && "foto",
        ].filter((m): m is string => !!m);
        return {
          participant: p,
          name: `${p.first_name} ${p.last_name}`.trim(),
          age,
          church: (p.church_id ? churchName.get(p.church_id) : null) ?? form?.church ?? permit?.church ?? "",
          form,
          permit,
          guardian,
          guardianDoc: [docNumber && docType, docNumber].filter((x) => x).join(" "),
          photo,
          missing,
          state: missing.length === 0 ? "done" : permit?.status === "asked" ? "asked" : "waiting",
        };
      })
      .filter((m) => m.age === null || m.age < ADULT_AGE);
  });

  const PERMIT_STATE: Record<PermitState, string> = { done: "Listo", asked: "Solicitado", waiting: "En espera" };
  let permitState = $state<"" | PermitState>("");

  const shownMinors = $derived(
    minors.filter(
      (m) =>
        (!church || m.church === church) &&
        (!permitState || m.state === permitState) &&
        matches(m.participant.number, m.name, m.church, m.guardian, m.guardianDoc),
    ),
  );
  const minorCount = $derived({
    done: minors.filter((m) => m.state === "done").length,
    asked: minors.filter((m) => m.state === "asked").length,
    waiting: minors.filter((m) => m.state === "waiting").length,
  });

  /** «doc» sheet rows for no one on the list above: adults, or unlinked. */
  const otherPermits = $derived(
    book.permits.filter((p) => !minors.some((m) => m.permit?.id === p.id)),
  );

  /**
   * Opens the minor's form at the representative's fields; a minor with no
   * form gets a new one, linked and filled with what is known.
   * minor #12 without a form -> new form for #12
   */
  function completeGuardian(m: MinorRow) {
    if (m.form) {
      open("forms", m.form);
      return;
    }
    open("forms", {
      id: 0,
      number: m.participant.number,
      first_name: m.participant.first_name,
      last_name: m.participant.last_name,
      age: m.age,
      church: m.church || null,
      guardian_name: m.permit?.guardian_name ?? null,
      guardian_doc_type: m.permit?.guardian_doc_type ?? null,
      guardian_doc_number: m.permit?.guardian_doc_number ?? null,
    } as Registration);
  }

  /**
   * Marks a permit as asked for, or takes the mark back. The mark lives on
   * the minor's «doc» row, made if there is none.
   * (minor #12, true) -> status "asked"
   */
  async function markAsked(m: MinorRow, asked: boolean) {
    const status = asked ? "asked" : "waiting";
    const body: GuardianPermit = m.permit
      ? { ...m.permit, number: m.participant.number, status }
      : {
          id: 0,
          participant_id: null,
          number: m.participant.number,
          first_name: m.participant.first_name,
          last_name: m.participant.last_name,
          age: m.age,
          church: m.church || null,
          pastor: m.form?.pastor ?? null,
          leader: m.form?.youth_leader ?? null,
          conditions: null,
          guardian_name: null,
          guardian_doc_type: null,
          guardian_doc_number: null,
          authorizes: null,
          status,
        };
    await run(async () => {
      await post<Saved>(`/v1/registrations/permits${m.permit ? `/${m.permit.id}` : ""}`, "GuardianPermit", body, "Saved");
      message = asked ? `${m.name}: marcado como solicitado` : `${m.name}: en espera`;
    });
  }
  const withdrawn = $derived(book.withdrawn.filter((n) => matches(n.name)));
  const staff = $derived(book.staff.filter((n) => matches(n.name, n.roles.join(" "))));
  const sizes = $derived(book.size_replies.filter((s) => matches(s.email, s.filled_by)));

  /** Who registered with each e-mail, to put names to the size replies. */
  const namesByEmail = $derived.by(() => {
    const map = new Map<string, string[]>();
    for (const r of book.registrations) {
      const key = plain(r.email);
      if (!key) continue;
      map.set(key, [...(map.get(key) ?? []), fullName(r)]);
    }
    return map;
  });

  /**
   * Joins a name.
   * { first_name: "Ana", last_name: "Gómez" } -> "Ana Gómez"
   */
  function fullName(r: { first_name: string; last_name: string | null }): string {
    return [r.first_name, r.last_name].filter((p) => p).join(" ");
  }

  /**
   * Health notes worth a look: anything but "No".
   * { allergies: "Penicilina", medication: "No" } -> "Alergia: Penicilina"
   */
  function health(r: Registration): string {
    const real = (t: string | null) => (t && !["no", "ninguno", "ninguna", "n/a", "na"].includes(plain(t)) ? t : "");
    return [real(r.allergies) && `Alergia: ${real(r.allergies)}`, real(r.medication) && `Medicamento: ${real(r.medication)}`]
      .filter((p) => p)
      .join(" · ");
  }

  /** Spanish words for the permit states the workbook uses. */
  const STATUS_LABEL: Record<string, string> = {
    done: "Listo",
    asked: "Solicitado",
    waiting: "En espera",
    "no need": "No necesita",
  };

  // --------------------------------------------------------------- upload

  /**
   * Uploads the workbook, replacing everything.
   * LAST V ….xlsx -> "143 formularios (143 vinculados) …"
   */
  async function upload(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = "";
    if (!file) return;
    const replace =
      book.registrations.length + book.permits.length + book.withdrawn.length + book.staff.length + book.size_replies.length >
      0;
    if (
      replace &&
      !confirm(
        "Cargar el Excel reemplaza TODO lo que hay en Inscripciones, incluidos los cambios hechos aquí. ¿Continuar?",
      )
    ) {
      return;
    }
    notes = [];
    await run(async () => {
      const r = await post<RegistrationImportResponse>(
        "/v1/registrations/import",
        "ImportRequest",
        { file_name: file.name, bytes: new Uint8Array(await file.arrayBuffer()) },
        "RegistrationImportResponse",
      );
      message =
        `Cargado: ${r.registrations} formularios (${r.linked} vinculados a participantes), ` +
        `${r.permits} permisos, ${r.withdrawn} retirados, ${r.staff} staff, ${r.size_replies} respuestas de tallas.`;
      notes = r.notes;
    });
  }

  // ---------------------------------------------------- forms and permits

  interface Field {
    key: string;
    label: string;
    kind?: "number" | "date" | "long" | "required";
    placeholder?: string;
    /** A dropdown: these choices, or the churches, or ages. */
    choices?: readonly string[] | "churches" | "ages";
  }

  // The answers the sign-up form offers, so a typo cannot add a new one.
  const SEXES = ["Femenino", "Masculino"] as const;
  const DOC_TYPES = [
    "Tarjeta de identidad",
    "Cédula de ciudadanía",
    "PPT",
    "Cédula de extranjería",
    "Contraseña",
    "Registro civil",
    "Pasaporte",
  ] as const;
  const SIZES = ["XS", "S", "M", "L", "XL", "XXL"] as const;
  const HEALTH = ["EPS", "ARS", "No tengo"] as const;
  const BLOOD = ["O+", "O-", "A+", "A-", "B+", "B-", "AB+", "AB-"] as const;
  const FILLED_BY = [
    "El asistente al campamento",
    "El padre o madre del asistente",
    "El líder de jóvenes",
    "El pastor de la iglesia",
    "Un hermano de la iglesia",
    "Miembro staff",
    "LIDER ICAM",
    "Maestra de adolescentes",
  ] as const;
  const AGES = Array.from({ length: 76 }, (_, i) => String(i + 5));

  /**
   * The dropdown's choices, keeping a value already saved that is not one
   * of them, so editing an old row never loses it.
   * (Field Talla, "XS") -> ["XS", "S", ..]; (Field Talla, "xs ") -> ["xs ", "XS", ..]
   */
  function choicesFor(f: Field, current: string): string[] {
    const list =
      f.choices === "churches"
        ? churchList.map((c) => c.name)
        : f.choices === "ages"
          ? AGES
          : [...(f.choices ?? [])];
    return current && !list.includes(current) ? [current, ...list] : list;
  }

  const FORM_FIELDS: Field[] = [
    { key: "number", label: "N.º de participante (vincula)", kind: "number", placeholder: "Sin vincular" },
    { key: "first_name", label: "Nombres", kind: "required" },
    { key: "last_name", label: "Apellidos" },
    { key: "sex", label: "Sexo", choices: SEXES },
    { key: "doc_type", label: "Tipo de documento", choices: DOC_TYPES },
    { key: "doc_number", label: "Número de documento" },
    { key: "birth_date", label: "Fecha de nacimiento", kind: "date" },
    { key: "age", label: "Edad", kind: "number", choices: "ages" },
    { key: "birthplace", label: "Lugar de nacimiento" },
    { key: "address", label: "Dirección" },
    { key: "phone", label: "Teléfono" },
    { key: "email", label: "Correo" },
    { key: "shirt_size", label: "Talla de camisa", choices: SIZES },
    { key: "health_insurance", label: "EPS o ARS", choices: HEALTH },
    { key: "blood_type", label: "Tipo de sangre", choices: BLOOD },
    { key: "allergies", label: "Alergias", kind: "long" },
    { key: "medication", label: "Medicamentos", kind: "long" },
    { key: "church", label: "Iglesia", choices: "churches" },
    { key: "pastor", label: "Pastor" },
    { key: "youth_leader", label: "Líder de jóvenes" },
    { key: "accepts_rules", label: "Acepta las normas", choices: ["Acepto"] },
    { key: "guardian_name", label: "Representante legal" },
    { key: "guardian_doc_type", label: "Tipo de doc. del representante", choices: DOC_TYPES },
    { key: "guardian_doc_number", label: "Doc. del representante" },
    { key: "guardian_authorizes", label: "Autoriza", choices: ["Autorizo"] },
    { key: "guardian_doc_photo", label: "Foto del documento (enlace)" },
    { key: "filled_by", label: "Quién llenó el formulario", choices: FILLED_BY },
    { key: "submitted_at", label: "Fecha del formulario", placeholder: "AAAA-MM-DD HH:MM" },
  ];

  const PERMIT_FIELDS: Field[] = [
    { key: "number", label: "N.º de participante (vincula)", kind: "number", placeholder: "Sin vincular" },
    { key: "first_name", label: "Nombre", kind: "required" },
    { key: "last_name", label: "Apellido" },
    { key: "age", label: "Edad", kind: "number", choices: "ages" },
    { key: "church", label: "Iglesia", choices: "churches" },
    { key: "pastor", label: "Pastor" },
    { key: "leader", label: "Líder" },
    { key: "conditions", label: "Condiciones", choices: ["Acepto"] },
    { key: "guardian_name", label: "Acudiente" },
    { key: "guardian_doc_type", label: "Tipo de documento", choices: DOC_TYPES },
    { key: "guardian_doc_number", label: "Documento" },
    { key: "authorizes", label: "¿Autoriza?", choices: ["Autorizo"] },
    { key: "status", label: "Estado" },
  ];

  let editing = $state<{ kind: "forms" | "permits"; id: number | null; draft: Record<string, string> } | null>(
    null,
  );

  /**
   * Opens the editor, empty or with a row.
   * ("forms", form #17) -> modal with its fields
   */
  function open(kind: "forms" | "permits", row?: Registration | GuardianPermit) {
    const fields = kind === "forms" ? FORM_FIELDS : PERMIT_FIELDS;
    const values = (row ?? {}) as Record<string, unknown>;
    const draft: Record<string, string> = {};
    for (const f of fields) {
      const v = values[f.key];
      draft[f.key] = v === null || v === undefined ? "" : String(v);
    }
    editing = { kind, id: row?.id ?? null, draft };
    formError = "";
  }

  /**
   * Saves the editor.
   * draft { first_name: "Ana", number: "17" } -> POST /v1/registrations/forms
   */
  async function save(event: SubmitEvent) {
    event.preventDefault();
    const e = editing;
    if (!e) return;
    formError = "";
    if (blocking) {
      formError = "No se guardó: corrija lo que está marcado en rojo.";
      return;
    }
    const fields = e.kind === "forms" ? FORM_FIELDS : PERMIT_FIELDS;
    const body: Record<string, unknown> = { id: e.id ?? 0, participant_id: null };
    for (const f of fields) {
      // A number box hands back a number, not text.
      const text = draftText(e.draft, f.key);
      body[f.key] = f.kind === "number" ? intOrNull(text) : f.kind === "required" ? text : text || null;
    }
    const path = `/v1/registrations/${e.kind}${e.id ? `/${e.id}` : ""}`;
    const type = e.kind === "forms" ? "Registration" : "GuardianPermit";
    busy = true;
    try {
      await post<Saved>(path, type, body, "Saved");
      editing = null;
      message = "Guardado";
      await load();
    } catch (err) {
      // Shown inside the open form, where it is seen.
      formError = `No se guardó: ${errorText(err)}`;
    } finally {
      busy = false;
    }
  }

  /** Why the last save of the open form failed, shown above its buttons. */
  let formError = $state("");

  /**
   * A draft field as trimmed text, whatever the input handed back.
   * ({ number: 142 }, "number") -> "142"
   */
  function draftText(draft: Record<string, unknown>, key: string): string {
    const v = draft[key];
    return v === null || v === undefined ? "" : String(v).trim();
  }

  interface Hint {
    text: string;
    bad: boolean;
  }

  /**
   * What to say under each field of the open form, as it is typed: who a
   * participant number belongs to, or why it cannot be used, and what is
   * missing or badly written.
   * { number: "142" } with no #142 -> { number: { text: "No existe…", bad: true } }
   */
  const hints = $derived.by((): Record<string, Hint> => {
    const e = editing;
    const out: Record<string, Hint> = {};
    if (!e) return out;
    const raw = draftText(e.draft, "number");
    if (!raw) {
      out["number"] = { text: "Sin vincular a un participante", bad: false };
    } else {
      const n = intOrNull(raw);
      const p = n === null ? undefined : people.find((q) => q.number === n);
      const next = Math.max(0, ...people.map((q) => q.number)) + 1;
      if (n === null || n <= 0) {
        out["number"] = { text: "Escriba solo el número del participante", bad: true };
      } else if (!p) {
        out["number"] = {
          text: `No existe el participante #${n}. Agréguelo primero en Participantes (el siguiente número es #${next}) o deje este campo vacío.`,
          bad: true,
        };
      } else if (e.kind === "forms" && book.registrations.some((r) => r.number === n && r.id !== e.id)) {
        out["number"] = { text: `#${n} ${p.first_name} ${p.last_name} ya tiene un formulario`, bad: true };
      } else {
        out["number"] = { text: `#${n} ${p.first_name} ${p.last_name}`, bad: false };
      }
    }
    if (!draftText(e.draft, "first_name")) out["first_name"] = { text: "Obligatorio", bad: true };
    const born = ageFrom(draftText(e.draft, "birth_date"));
    if (born !== null && draftText(e.draft, "age") === String(born)) {
      out["age"] = { text: "Calculada de la fecha de nacimiento", bad: false };
    } else if (born !== null && draftText(e.draft, "age")) {
      out["age"] = { text: `Según la fecha de nacimiento tiene ${born}`, bad: false };
    }
    const church = draftText(e.draft, "church");
    const known = pastorOf.get(church);
    if (known && draftText(e.draft, "pastor") === known) {
      out["pastor"] = { text: `Pastor de ${church}`, bad: false };
    } else if (known) {
      out["pastor"] = { text: `El pastor registrado de ${church} es ${known}`, bad: false };
    }
    const stamp = draftText(e.draft, "submitted_at");
    if (stamp && !/^\d{4}-\d{2}-\d{2}( \d{2}:\d{2})?$/.test(stamp)) {
      out["submitted_at"] = { text: "Use el formato AAAA-MM-DD HH:MM, o déjelo vacío", bad: true };
    }
    return out;
  });
  const blocking = $derived(Object.values(hints).some((h) => h.bad));

  /**
   * Each church's pastor: the one most of its forms and permits name.
   * La Sabana -> "Luz Mary Floriano"
   */
  const pastorOf = $derived.by(() => {
    const counts = new Map<string, Map<string, number>>();
    for (const r of [...book.registrations, ...book.permits]) {
      const church = (r.church ?? "").trim();
      const pastor = (r.pastor ?? "").trim();
      if (!church || !pastor) continue;
      const m = counts.get(church) ?? new Map<string, number>();
      m.set(pastor, (m.get(pastor) ?? 0) + 1);
      counts.set(church, m);
    }
    const out = new Map<string, string>();
    for (const [church, m] of counts) out.set(church, [...m].sort((a, b) => b[1] - a[1])[0]![0]);
    return out;
  });

  /** Every pastor named so far, for suggestions while typing. */
  const knownPastors = $derived([...new Set(pastorOf.values())].sort((a, b) => a.localeCompare(b)));

  /**
   * Age today from a "YYYY-MM-DD" birth date.
   * "2006-01-10" on 2026-11-27 -> 20
   */
  function ageFrom(birth: string): number | null {
    const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(birth);
    if (!m) return null;
    const today = new Date();
    const [y, mo, d] = [Number(m[1]), Number(m[2]), Number(m[3])];
    let age = today.getFullYear() - y;
    if (today.getMonth() + 1 < mo || (today.getMonth() + 1 === mo && today.getDate() < d)) age -= 1;
    return age >= 0 && age < 130 ? age : null;
  }

  /**
   * Fills what follows from a field just changed: the age from the birth
   * date, the pastor from the church. Both can still be changed by hand.
   * church "La Sabana" -> pastor "Luz Mary Floriano"
   */
  function fieldChanged(key: string) {
    const e = editing;
    if (!e) return;
    if (key === "birth_date") {
      const age = ageFrom(draftText(e.draft, "birth_date"));
      if (age !== null) e.draft["age"] = String(age);
    }
    if (key === "church") {
      const pastor = pastorOf.get(draftText(e.draft, "church"));
      if (pastor) e.draft["pastor"] = pastor;
    }
  }

  /**
   * Deletes a row after asking.
   * ("staff", 4, "Mario") -> POST /v1/registrations/staff/4/delete
   */
  async function remove(kind: Tab, id: number, what: string) {
    if (!confirm(`¿Eliminar ${what}? No se puede deshacer.`)) return;
    await run(async () => {
      await post<Saved>(`/v1/registrations/${kind}/${id}/delete`, null, null, "Saved");
      if (editing?.id === id) editing = null;
      message = "Eliminado";
    });
  }

  // ------------------------------------------------------------ name lists

  let newName = $state("");
  let renaming = $state<{ kind: "withdrawn"; id: number; name: string } | null>(null);

  /**
   * Adds a name to a list.
   * ("staff", "Mario") -> POST /v1/registrations/staff
   */
  async function addName(event: SubmitEvent, kind: "withdrawn") {
    event.preventDefault();
    const name = newName.trim();
    if (!name) return;
    await run(async () => {
      await post<Saved>(`/v1/registrations/${kind}`, "NamedRow", { id: 0, name }, "Saved");
      newName = "";
    });
  }

  /**
   * Saves a renamed list entry.
   * { id: 4, name: "Mario R." } -> POST /v1/registrations/staff/4
   */
  async function saveName(event: SubmitEvent) {
    event.preventDefault();
    const r = renaming;
    if (!r) return;
    await run(async () => {
      await post<Saved>(`/v1/registrations/${r.kind}/${r.id}`, "NamedRow", { id: r.id, name: r.name }, "Saved");
      renaming = null;
    });
  }

  // ---------------------------------------------------------------- staff

  let newRoles = $state<string[]>([]);
  let newZone = $state("");
  let staffEdit = $state<StaffMember | null>(null);

  /**
   * Ticks or unticks a role.
   * (["Pastor"], "Líder") -> ["Pastor", "Líder"]
   */
  function toggle(roles: string[], role: string): string[] {
    return roles.includes(role) ? roles.filter((r) => r !== role) : [...roles, role];
  }

  /**
   * Adds a staff member with their roles.
   * ("Mario", ["Pastor"]) -> POST /v1/registrations/staff
   */
  async function addStaff(event: SubmitEvent) {
    event.preventDefault();
    const name = newName.trim();
    if (!name) return;
    await run(async () => {
      await post<Saved>(
        "/v1/registrations/staff",
        "StaffMember",
        { id: 0, name, roles: newRoles, zone: intOrNull(newZone) },
        "Saved",
      );
      newName = "";
      newRoles = [];
      newZone = "";
    });
  }

  /**
   * Saves an edited staff member.
   * { id: 4, name: "Mario R.", roles: ["Líder de zona"] } -> POST /v1/registrations/staff/4
   */
  async function saveStaff(event: SubmitEvent) {
    event.preventDefault();
    const e = staffEdit;
    if (!e) return;
    await run(async () => {
      await post<Saved>(`/v1/registrations/staff/${e.id}`, "StaffMember", { ...e, zone: intOrNull(e.zone) }, "Saved");
      staffEdit = null;
    });
  }

  /**
   * Downloads the staff list for the staff carnet script, as CSV that
   * Excel opens: name and roles.
   * click -> staff-carnets.csv
   */
  function downloadStaff() {
    const cell = (t: string) => `"${t.replaceAll('"', '""')}"`;
    const lines = [
      "Nombre;Zona;Roles",
      ...book.staff.map((m) => `${cell(m.name)};${m.zone ?? ""};${cell(m.roles.join(" · "))}`),
    ];
    saveBlob(new Blob(["\uFEFF" + lines.join("\r\n") + "\r\n"], { type: "text/csv;charset=utf-8" }), "staff-carnets.csv");
  }

  // ---------------------------------------------------------------- sizes

  let sizing = $state<{
    id: number | null;
    email: string;
    filled_by: string;
    submitted_at: string;
    items: { sex: string; size: string }[];
  } | null>(null);

  /**
   * Opens the size editor.
   * reply #9 -> modal with its pairs
   */
  function openSizes(s?: SizeReply) {
    sizing = {
      id: s?.id ?? null,
      email: s?.email ?? "",
      filled_by: s?.filled_by ?? "",
      submitted_at: s?.submitted_at ?? "",
      items: (s?.items ?? []).map((i) => ({ sex: i.sex ?? "", size: i.size ?? "" })),
    };
    if (sizing.items.length === 0) sizing.items.push({ sex: "", size: "" });
  }

  /**
   * Saves the size editor.
   * { items: [F XS] } -> POST /v1/registrations/sizes
   */
  async function saveSizes(event: SubmitEvent) {
    event.preventDefault();
    const s = sizing;
    if (!s) return;
    const items: SizeItem[] = s.items.map((i) => ({ sex: i.sex.trim() || null, size: i.size.trim() || null }));
    const body: SizeReply = {
      id: s.id ?? 0,
      email: s.email.trim() || null,
      filled_by: s.filled_by.trim() || null,
      submitted_at: s.submitted_at.trim() || null,
      items,
    };
    await run(async () => {
      await post<Saved>(`/v1/registrations/sizes${s.id ? `/${s.id}` : ""}`, "SizeReply", body, "Saved");
      sizing = null;
      message = "Guardado";
    });
  }

  /**
   * Pairs in words.
   * [F XS, M S] -> "Femenino XS · Masculino S"
   */
  function pairs(items: SizeItem[]): string {
    return items.map((i) => [i.sex, i.size].filter((p) => p).join(" ")).join(" · ");
  }

  const TABS: { id: Tab; label: string; count: () => number }[] = [
    { id: "forms", label: "Formularios", count: () => book.registrations.length },
    { id: "permits", label: "Permisos de menores", count: () => minors.length },
    { id: "withdrawn", label: "Retirados", count: () => book.withdrawn.length },
    { id: "staff", label: "Staff", count: () => book.staff.length },
    { id: "sizes", label: "Tallas", count: () => book.size_replies.length },
  ];

  const unlinked = $derived(book.registrations.filter((r) => r.number === null).length);
</script>

<section class="stack">
  <div class="row spread">
    <h1>Inscripciones</h1>
    <span class="row">
      <label class="button">
        Cargar Excel
        <input type="file" accept=".xlsx" hidden onchange={upload} disabled={busy} />
      </label>
      {#if tab === "forms"}
        <button class="primary" onclick={() => open("forms")}>Nuevo formulario</button>
      {:else if tab === "sizes"}
        <button class="primary" onclick={() => openSizes()}>Nueva respuesta</button>
      {/if}
    </span>
  </div>

  <p class="muted small">
    Datos de inscripción, salud y contacto: solo los ven los administradores. «Cargar Excel» lee el archivo de
    inscripciones (hojas «Respuestas de formulario 1», «doc», «Names not going», «Games», «Sizes») y reemplaza todo.
  </p>

  {#if error}<p class="error">{error}</p>{/if}
  {#if message && !error}<p class="ok">{message}</p>{/if}
  {#if notes.length}
    <details class="panel">
      <summary>{notes.length} avisos de la carga</summary>
      <ul>{#each notes as n, i (i)}<li class="small">{n}</li>{/each}</ul>
    </details>
  {/if}

  <div class="row spread">
    <div class="tabs" role="tablist">
      {#each TABS as t (t.id)}
        <button role="tab" aria-selected={tab === t.id} class:primary={tab === t.id} onclick={() => {
            tab = t.id;
            setSub(t.id);
          }}>
          {t.label} ({t.count()})
        </button>
      {/each}
    </div>
    <span class="row filters">
      {#if tab === "permits"}
        <select bind:value={permitState} aria-label="Estado">
          <option value="">Todos los estados</option>
          {#each Object.entries(PERMIT_STATE) as [value, label] (value)}<option {value}>{label}</option>{/each}
        </select>
      {/if}
      {#if tab === "forms" || tab === "permits"}
        <select bind:value={church} aria-label="Iglesia">
          <option value="">Todas las iglesias</option>
          {#each churches as c (c)}<option value={c}>{c}</option>{/each}
        </select>
      {/if}
      <input class="search" placeholder="Buscar" bind:value={search} />
    </span>
  </div>

  <div class="panel">
    {#if tab === "forms"}
      <p class="muted small">
        {forms.length} de {book.registrations.length}{#if unlinked} · {unlinked} sin vincular a un participante{/if}
      </p>
      <div class="scroll">
        <table>
          <thead>
            <tr>
              <th>#</th><th>Nombre</th><th>Iglesia</th><th>Documento</th><th>Edad</th><th>Talla</th><th>Sangre</th>
              <th>Teléfono</th><th>Salud</th><th></th>
            </tr>
          </thead>
          <tbody>
            {#each forms as r (r.id)}
              <tr
                class="clickable"
                tabindex="0"
                title="Ver / editar"
                onclick={() => open("forms", r)}
                onkeydown={(e) => {
                  if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
                    e.preventDefault();
                    open("forms", r);
                  }
                }}
              >
                <td>{#if r.number !== null}{r.number}{:else}<span class="badge">sin vincular</span>{/if}</td>
                <td>{fullName(r)}</td>
                <td>{r.church ?? ""}</td>
                <td class="nowrap">{[r.doc_type, r.doc_number].filter((p) => p).join(" ")}</td>
                <td>{r.age ?? ""}</td>
                <td>{r.shirt_size ?? ""}</td>
                <td>{r.blood_type ?? ""}</td>
                <td class="nowrap">{r.phone ?? ""}</td>
                <td class="small">{health(r)}</td>
                <td>
                  <button
                    class="ghost icon del"
                    title="Eliminar"
                    aria-label={`Eliminar el formulario de ${fullName(r)}`}
                    onclick={(e) => {
                      e.stopPropagation();
                      remove("forms", r.id, `el formulario de ${fullName(r)}`);
                    }}
                  >
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                      <path d="M3 6h18M8 6V4h8v2M19 6l-1 14H6L5 6M10 11v6M14 11v6" />
                    </svg>
                  </button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if book.registrations.length === 0}<p class="muted">Sin formularios. Use «Cargar Excel» o «Nuevo formulario».</p>{/if}
    {:else if tab === "permits"}
      <p class="muted small">
        Todos los participantes menores de {ADULT_AGE} años (o sin edad registrada). «Listo» cuando su formulario tiene
        el nombre, el documento y el enlace a la foto del documento del representante legal.
      </p>
      <p>
        {minors.length} menores ·
        <span class="ok">{minorCount.done} listos</span> ·
        {minorCount.asked} solicitados ·
        <span class="error">{minorCount.waiting} en espera</span>
        {#if shownMinors.length !== minors.length}<span class="muted"> · mostrando {shownMinors.length}</span>{/if}
      </p>
      <div class="scroll">
        <table>
          <thead>
            <tr>
              <th>#</th><th>Nombre</th><th>Edad</th><th>Iglesia</th><th>Representante</th><th>Documento</th><th>Foto</th>
              <th>Estado</th><th></th>
            </tr>
          </thead>
          <tbody>
            {#each shownMinors as m (m.participant.id)}
              <tr>
                <td>{m.participant.number}</td>
                <td>{m.name}</td>
                <td>{#if m.age === null}<span class="badge">edad desconocida</span>{:else}{m.age}{/if}</td>
                <td>{m.church}</td>
                <td>{m.guardian}</td>
                <td class="nowrap">{m.guardianDoc}</td>
                <td>
                  {#if m.photo.startsWith("http")}
                    <a href={m.photo} target="_blank" rel="noopener noreferrer">Ver</a>
                  {:else if m.photo}{m.photo}{/if}
                </td>
                <td>
                  <span class="badge" class:badge-ok={m.state === "done"} class:badge-wait={m.state === "waiting"}>
                    {PERMIT_STATE[m.state]}
                  </span>
                  {#if m.missing.length}<div class="muted small">Falta: {m.missing.join(", ")}</div>{/if}
                </td>
                <td class="row nowrap">
                  <button class="ghost" onclick={() => completeGuardian(m)}>
                    {m.form ? "Completar datos" : "Crear formulario"}
                  </button>
                  {#if m.state === "waiting"}
                    <button class="ghost" onclick={() => markAsked(m, true)} disabled={busy}>Marcar solicitado</button>
                  {:else if m.state === "asked"}
                    <button class="ghost" onclick={() => markAsked(m, false)} disabled={busy}>Quitar solicitado</button>
                  {/if}
                  {#if m.permit}
                    <button class="ghost" onclick={() => m.permit && open("permits", m.permit)}>Hoja «doc»</button>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if minors.length === 0}<p class="muted">No hay participantes menores de edad.</p>{/if}

      {#if otherPermits.length}
        <h3>Otros registros de la hoja «doc»</h3>
        <p class="muted small">De personas que no son menores de edad o que no están vinculadas a un participante.</p>
        <ul class="list">
          {#each otherPermits as p (p.id)}
            <li class="row spread">
              <span>
                {#if p.number !== null}#{p.number} {/if}{fullName(p)}
                <span class="muted small">{p.age ?? "edad ?"} años · {p.guardian_name ?? "sin representante"}</span>
              </span>
              <span class="row">
                <button class="ghost" onclick={() => open("permits", p)}>Editar</button>
                <button class="ghost" onclick={() => remove("permits", p.id, `el registro de ${fullName(p)}`)}>Eliminar</button>
              </span>
            </li>
          {/each}
        </ul>
      {/if}
    {:else if tab === "staff"}
      <form class="stack tight" onsubmit={addStaff}>
        <div class="row">
          <input class="search" placeholder="Nombre del staff" bind:value={newName} aria-label="Nombre nuevo" />
          <input class="zone" type="number" min="1" max="99" placeholder="Zona" bind:value={newZone} aria-label="Zona" />
          <button class="primary" type="submit" disabled={busy || !newName.trim()}>Agregar</button>
        </div>
        <div class="row">
          {#each STAFF_ROLES as role (role)}
            <label class="check">
              <input type="checkbox" checked={newRoles.includes(role)} onchange={() => (newRoles = toggle(newRoles, role))} />
              {role}
            </label>
          {/each}
        </div>
      </form>
      <div class="scroll">
        <table>
          <thead><tr><th>Nombre</th><th>Zona</th><th>Roles</th><th></th></tr></thead>
          <tbody>
            {#each staff as m (m.id)}
              <tr>
                {#if staffEdit?.id === m.id}
                  <td colspan="4">
                    <form class="stack tight" onsubmit={saveStaff}>
                      <div class="row">
                        <input class="grow" bind:value={staffEdit.name} aria-label="Nombre" required />
                        <input
                          class="zone"
                          type="number"
                          min="1"
                          max="99"
                          placeholder="Zona"
                          bind:value={staffEdit.zone}
                          aria-label="Zona"
                        />
                      </div>
                      <div class="row">
                        {#each STAFF_ROLES as role (role)}
                          <label class="check">
                            <input
                              type="checkbox"
                              checked={staffEdit.roles.includes(role)}
                              onchange={() => staffEdit && (staffEdit.roles = toggle(staffEdit.roles, role))}
                            />
                            {role}
                          </label>
                        {/each}
                      </div>
                      <div class="row">
                        <button class="primary" type="submit" disabled={busy}>Guardar</button>
                        <button class="ghost" type="button" onclick={() => (staffEdit = null)}>Cancelar</button>
                      </div>
                    </form>
                  </td>
                {:else}
                  <td>{m.name}</td>
                  <td>{m.zone ?? ""}</td>
                  <td>
                    <span class="chips">
                      {#each m.roles as role (role)}<span class="badge">{role}</span>{/each}
                      {#if m.roles.length === 0}<span class="muted small">sin rol</span>{/if}
                    </span>
                  </td>
                  <td class="row nowrap">
                    <button class="ghost" onclick={() => (staffEdit = { ...m, roles: [...m.roles] })}>Editar</button>
                    <button class="ghost" onclick={() => remove("staff", m.id, `a ${m.name} del staff`)}>Eliminar</button>
                  </td>
                {/if}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if book.staff.length === 0}<p class="muted">Lista vacía.</p>{/if}
      <div class="row">
        <button onclick={downloadStaff} disabled={book.staff.length === 0}>Descargar lista para carnets</button>
        <span class="muted small">Archivo para el programa de carnets de staff.</span>
      </div>
    {:else if tab === "withdrawn"}
      {@const kind = tab}
      {@const list = withdrawn}
      <form class="row" onsubmit={(e) => addName(e, kind)}>
        <input class="search" placeholder="Nombre de quien se retiró" bind:value={newName} aria-label="Nombre nuevo" />
        <button class="primary" type="submit" disabled={busy || !newName.trim()}>Agregar</button>
      </form>
      <ul class="list">
        {#each list as n (n.id)}
          <li class="row spread">
            {#if renaming?.id === n.id && renaming.kind === kind}
              <form class="row grow" onsubmit={saveName}>
                <input bind:value={renaming.name} aria-label="Nombre" required />
                <button class="primary" type="submit" disabled={busy}>Guardar</button>
                <button class="ghost" type="button" onclick={() => (renaming = null)}>Cancelar</button>
              </form>
            {:else}
              <span>{n.name}</span>
              <span class="row">
                <button class="ghost" onclick={() => (renaming = { kind, id: n.id, name: n.name })}>Editar</button>
                <button class="ghost" onclick={() => remove(kind, n.id, `a ${n.name} de la lista`)}>Eliminar</button>
              </span>
            {/if}
          </li>
        {/each}
      </ul>
      {#if list.length === 0}<p class="muted">Lista vacía.</p>{/if}
    {:else}
      <div class="scroll">
        <table>
          <thead>
            <tr><th>Fecha</th><th>Correo</th><th>Inscritos con ese correo</th><th>Quién respondió</th><th>Tallas</th><th></th></tr>
          </thead>
          <tbody>
            {#each sizes as s (s.id)}
              <tr>
                <td class="nowrap">{s.submitted_at ?? ""}</td>
                <td>{s.email ?? ""}</td>
                <td class="small">{(namesByEmail.get(plain(s.email)) ?? []).join(", ")}</td>
                <td>{s.filled_by ?? ""}</td>
                <td>{pairs(s.items)}</td>
                <td class="row nowrap">
                  <button class="ghost" onclick={() => openSizes(s)}>Editar</button>
                  <button class="ghost" onclick={() => remove("sizes", s.id, "esta respuesta de tallas")}>Eliminar</button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if book.size_replies.length === 0}<p class="muted">Sin respuestas.</p>{/if}
    {/if}
  </div>

  {#if editing}
    {@const fields = editing.kind === "forms" ? FORM_FIELDS : PERMIT_FIELDS}
    <Modal onclose={() => (editing = null)}>
      <form class="panel" onsubmit={save}>
        <h2>
          {editing.kind === "forms"
            ? editing.id ? "Formulario de inscripción" : "Nuevo formulario"
            : editing.id ? "Permiso de acudiente" : "Nuevo permiso"}
        </h2>
        <div class="grid">
          {#each fields as f (f.key)}
            <label class:wide={f.kind === "long"}>
              {f.label}
              {#if f.choices}
                <select bind:value={editing.draft[f.key]} onchange={() => fieldChanged(f.key)}>
                  <option value="">—</option>
                  {#each choicesFor(f, editing.draft[f.key] ?? "") as choice (choice)}
                    <option value={choice}>{choice}</option>
                  {/each}
                </select>
              {:else if f.kind === "long"}
                <textarea rows="2" bind:value={editing.draft[f.key]}></textarea>
              {:else if f.kind === "date"}
                <input type="date" bind:value={editing.draft[f.key]} onchange={() => fieldChanged(f.key)} />
              {:else if f.kind === "number"}
                <input type="number" min="0" bind:value={editing.draft[f.key]} placeholder={f.placeholder ?? ""} />
              {:else if f.key === "status"}
                <select bind:value={editing.draft[f.key]}>
                  <option value="">—</option>
                  {#each Object.entries(STATUS_LABEL) as [value, label] (value)}<option {value}>{label}</option>{/each}
                </select>
              {:else}
                <input
                  bind:value={editing.draft[f.key]}
                  placeholder={f.placeholder ?? ""}
                  list={f.key === "pastor" ? "pastores-conocidos" : undefined}
                />
              {/if}
              {#if hints[f.key]}
                <small class="hint" class:hint-bad={hints[f.key]?.bad}>{hints[f.key]?.text}</small>
              {/if}
            </label>
          {/each}
        </div>
        {#if editing.kind === "forms" && editing.draft["guardian_doc_photo"]?.startsWith("http")}
          <p><a href={editing.draft["guardian_doc_photo"]} target="_blank" rel="noopener noreferrer">Abrir la foto del documento</a></p>
        {/if}
        <datalist id="pastores-conocidos">
          {#each knownPastors as name (name)}<option value={name}></option>{/each}
        </datalist>
        {#if formError}<p class="error" role="alert">{formError}</p>{/if}
        <div class="row">
          <button class="primary" type="submit" disabled={busy}>{busy ? "Guardando…" : "Guardar"}</button>
          <button class="ghost" type="button" onclick={() => (editing = null)}>Cancelar</button>
        </div>
      </form>
    </Modal>
  {/if}

  {#if sizing}
    <Modal onclose={() => (sizing = null)}>
      <form class="panel" onsubmit={saveSizes}>
        <h2>{sizing.id ? "Respuesta de tallas" : "Nueva respuesta de tallas"}</h2>
        <div class="grid">
          <label>Correo <input bind:value={sizing.email} /></label>
          <label>Quién respondió <input bind:value={sizing.filled_by} /></label>
          <label>Fecha <input bind:value={sizing.submitted_at} placeholder="AAAA-MM-DD HH:MM" /></label>
        </div>
        {#each sizing.items as item, i (i)}
          <div class="row">
            <select bind:value={item.sex} aria-label="Sexo">
              <option value="">Sexo</option>
              {#each item.sex && !SEXES.includes(item.sex as (typeof SEXES)[number]) ? [item.sex, ...SEXES] : SEXES as sex (sex)}
                <option value={sex}>{sex}</option>
              {/each}
            </select>
            <select class="narrow" bind:value={item.size} aria-label="Talla">
              <option value="">Talla</option>
              {#each item.size && !SIZES.includes(item.size as (typeof SIZES)[number]) ? [item.size, ...SIZES] : SIZES as size (size)}
                <option value={size}>{size}</option>
              {/each}
            </select>
            <button class="ghost" type="button" onclick={() => sizing?.items.splice(i, 1)}>Quitar</button>
          </div>
        {/each}
        <div class="row">
          <button type="button" onclick={() => sizing?.items.push({ sex: "", size: "" })}>Agregar talla</button>
        </div>
        <div class="row">
          <button class="primary" type="submit" disabled={busy}>Guardar</button>
          <button class="ghost" type="button" onclick={() => (sizing = null)}>Cancelar</button>
        </div>
      </form>
    </Modal>
  {/if}
</section>

<style>
  .tabs { display: flex; flex-wrap: wrap; }
  .tabs button { border-radius: 0; }
  .tabs button:first-child { border-radius: 6px 0 0 6px; }
  .tabs button:last-child { border-radius: 0 6px 6px 0; }
  .filters select { width: auto; }
  select.narrow { width: 110px; }
  .nowrap { white-space: nowrap; }
  :global(.badge.badge-wait) { color: var(--error); border-color: var(--error); }
  .grow { flex: 1; }
  .tight { gap: 8px; }
  .hint { font-size: 12px; color: var(--muted); }
  .hint-bad { color: var(--error); }
  input.zone { width: 90px; }
  .wide { grid-column: 1 / -1; }
  textarea {
    background: #0e1015;
    color: var(--text);
    border: 1px solid var(--line);
    border-radius: 6px;
    padding: 8px;
    font: inherit;
    resize: vertical;
  }
  details ul { margin: 8px 0 0; padding-left: 20px; }
  summary { cursor: pointer; }
</style>
