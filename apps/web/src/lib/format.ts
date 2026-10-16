// Spanish labels and small formatting helpers.

import {
  AwardStatus,
  ContestKind,
  ControlStatus,
  EntrySource,
  Grouping,
  Permission,
  RunState,
} from "./types";

export const groupingLabel: Record<Grouping, string> = {
  [Grouping.Individual]: "Individual",
  [Grouping.Blocks]: "Bloques de números",
  [Grouping.LastDigit]: "Último dígito",
  [Grouping.EvenOdd]: "Pares e impares",
};

export const kindLabel: Record<ContestKind, string> = {
  [ContestKind.RankedScan]: "Escaneo por orden de llegada",
  [ContestKind.FixedScan]: "Escaneo con puntos fijos",
  [ContestKind.Team]: "Resultado por equipos",
};

export const stateLabel: Record<RunState, string> = {
  [RunState.Pending]: "Pendiente",
  [RunState.Running]: "En curso",
  [RunState.Ended]: "Terminada",
};

export const permissionLabel: Record<Permission, string> = {
  [Permission.Scan]: "Escanear",
  [Permission.RegisterParticipants]: "Registrar participantes",
  [Permission.ManualPoints]: "Sumar o restar puntos",
  [Permission.ManageSchedule]: "Manejar el programa",
};

export const controlMessage: Record<ControlStatus, string> = {
  [ControlStatus.Ok]: "Listo",
  [ControlStatus.AlreadyRunning]: "Esa actividad ya está en curso",
  [ControlStatus.AlreadyEnded]: "Esa actividad ya terminó",
  [ControlStatus.OtherRunning]: "Primero termine la actividad en curso",
  [ControlStatus.NotRunning]: "Esa actividad no está en curso",
};

export const awardMessage: Record<AwardStatus, string> = {
  [AwardStatus.Ok]: "Resultado guardado",
  [AwardStatus.AlreadyProcessed]: "Resultado guardado",
  [AwardStatus.AlreadyAwarded]: "Este equipo ya tiene resultado",
  [AwardStatus.NotTeamActivity]: "Esta actividad no es por equipos",
  [AwardStatus.NotRunning]: "La actividad no está en curso",
  [AwardStatus.WrongStage]: "Ese equipo no pertenece a esta etapa",
  [AwardStatus.NotAssigned]: "Ese equipo no le fue asignado",
  [AwardStatus.NoPointsForPosition]: "No hay puntos definidos para ese puesto",
};

/** Every time is shown on the event's own clock, whatever the viewer's. */
const EVENT_TZ = "America/Bogota";

const time = new Intl.DateTimeFormat("es-CO", {
  timeZone: EVENT_TZ,
  hour: "numeric",
  minute: "2-digit",
});

const dateTime = new Intl.DateTimeFormat("es-CO", {
  timeZone: EVENT_TZ,
  weekday: "short",
  day: "numeric",
  month: "short",
  hour: "numeric",
  minute: "2-digit",
});

/**
 * Formats Bogotá time.
 * 1700000000000 -> "3:42 p. m."
 */
export function clock(ms: number | null | undefined): string {
  return ms == null ? "" : time.format(new Date(ms));
}

/**
 * Formats date time.
 * 1700000000000 -> "mar, 14 nov, 3:42 p. m."
 */
export function when(ms: number | null | undefined): string {
  return ms == null ? "" : dateTime.format(new Date(ms));
}

/**
 * Formats ordinal number.
 * 2 -> "2.º"
 */
export function ordinal(n: number): string {
  return `${n}.º`;
}

/**
 * Parses points ladder.
 * "10, 9, 8" -> [10, 9, 8]
 */
export function parseLadder(text: string): number[] | null {
  const parts = text
    .split(/[,;\s]+/)
    .map((p) => p.trim())
    .filter(Boolean);
  const numbers = parts.map(Number);
  return numbers.every((n) => Number.isInteger(n) && n >= 0) ? numbers : null;
}

/**
 * Blanks become null.
 * "   " -> null, " Ana " -> "Ana"
 */
export function orNull(text: string | null | undefined): string | null {
  const t = (text ?? "").trim();
  return t ? t : null;
}

/**
 * Parses whole number.
 * "12" -> 12, "" -> null
 */
export function intOrNull(value: unknown): number | null {
  if (value === null || value === undefined || value === "") return null;
  const n = Number(value);
  return Number.isInteger(n) ? n : null;
}

/**
 * A session's device in words. Phones send their model as is; browsers
 * send a long technical string, reduced to its browser and system.
 * "Mozilla/5.0 (Windows NT 10.0; …) … Edg/141.0" -> "Edge en Windows"
 */
export function deviceName(label: string): string {
  if (!label) return "Dispositivo sin nombre";
  if (!label.startsWith("Mozilla/")) return label;
  const system = /Windows/.test(label)
    ? "Windows"
    : /Android/.test(label)
      ? "Android"
      : /iPhone|iPad/.test(label)
        ? "iPhone"
        : /Mac OS/.test(label)
          ? "Mac"
          : /Linux/.test(label)
            ? "Linux"
            : "otro sistema";
  const browser = /Edg\//.test(label)
    ? "Edge"
    : /Firefox\//.test(label)
      ? "Firefox"
      : /Chrome\//.test(label)
        ? "Chrome"
        : /Safari\//.test(label)
          ? "Safari"
          : "Navegador";
  return `${browser} en ${system}`;
}

export const entrySourceLabel: Record<EntrySource, string> = {
  [EntrySource.Nfc]: "Chip",
  [EntrySource.Qr]: "Código QR",
  [EntrySource.Typed]: "Número escrito",
  [EntrySource.Manual]: "A mano",
  [EntrySource.System]: "Reclasificación automática",
};

/**
 * The text to show for a failed action. Errors from the API already carry
 * Spanish text fit for staff.
 * ApiError("Sin conexión con el servidor") -> "Sin conexión con el servidor"
 */
export function errorText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** Added to every question about undoing something that already gave points. */
export const TAKES_POINTS =
  "Se quitarán todos los puntos y resultados que dio, a todos los participantes. Esto no se puede deshacer.";
