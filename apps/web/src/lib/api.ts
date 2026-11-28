// HTTP client for the API. Every call sends the protocol version and, when
// logged in, the bearer token; every body is compact MessagePack.

import type { ErrorBody } from "./types";
import { decode, decodeList, encode, type WireType } from "./wire";

/** Bump together with PROTOCOL_VERSION in crates/core/src/wire.rs. */
export const PROTOCOL_VERSION = "2";
const CONTENT_TYPE = "application/msgpack";

/**
 * Guesses API address. In development the panel runs on Vite's port 5173
 * beside the API on 8080; on the server Caddy serves both from one address.
 * page at http://192.168.1.5:5173 -> "http://192.168.1.5:8080"
 * page at https://puntos.example.org -> "https://puntos.example.org"
 */
function defaultApiUrl(): string {
  const { protocol, hostname, port, origin } = window.location;
  if ((protocol !== "http:" && protocol !== "https:") || hostname === "tauri.localhost") {
    return "http://localhost:8080";
  }
  return port === "5173" ? `${protocol}//${hostname}:8080` : origin;
}

export const API_URL: string = (import.meta.env.VITE_API_URL ?? defaultApiUrl()).replace(
  /\/$/,
  "",
);

const TOKEN_KEY = "pm.token";

/** A failed request, with a Spanish message fit to show the user. */
export class ApiError extends Error {
  constructor(
    public status: number,
    public code: string,
    message: string,
  ) {
    super(message);
  }
}

/**
 * Reads saved token.
 * localStorage "pm.token" -> "q8Zr...X1" or null
 */
export function getToken(): string | null {
  try {
    return localStorage.getItem(TOKEN_KEY);
  } catch {
    return null;
  }
}

/**
 * Saves login token.
 * "q8Zr...X1" -> stored, null -> removed
 */
export function setToken(token: string | null): void {
  try {
    if (token) localStorage.setItem(TOKEN_KEY, token);
    else localStorage.removeItem(TOKEN_KEY);
  } catch {
    // Storage blocked: the session lasts until the page is reloaded.
  }
}

/** Called when the server says the session is gone. */
let onUnauthorized: () => void = () => {};
/**
 * Registers logout handler.
 * () => goToLogin -> called on 401
 */
export function whenLoggedOut(handler: () => void): void {
  onUnauthorized = handler;
}

/**
 * Headers every API call sends.
 * "q8Zr" -> { "x-pm-protocol": "2", authorization: "Bearer q8Zr" }
 */
export function baseHeaders(token: string | null): Record<string, string> {
  const headers: Record<string, string> = { "x-pm-protocol": PROTOCOL_VERSION };
  if (token) headers.authorization = `Bearer ${token}`;
  return headers;
}

/**
 * Hands a file to the browser to save.
 * (Blob, "evento.xlsx") -> evento.xlsx saved
 */
export function saveBlob(blob: Blob, fileName: string): void {
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = fileName;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 10_000);
}

/**
 * Sends API request.
 * ("GET", "/v1/churches") -> Response (throws ApiError on 4xx/5xx)
 */
async function request(
  method: string,
  path: string,
  body?: Uint8Array,
  extra: Record<string, string> = {},
): Promise<Response> {
  const headers = { ...baseHeaders(getToken()), ...extra };
  if (body) headers["content-type"] = CONTENT_TYPE;

  let resp: Response;
  try {
    resp = await fetch(`${API_URL}${path}`, { method, headers, body: body as BodyInit | undefined });
  } catch {
    throw new ApiError(0, "offline", "Sin conexión con el servidor");
  }

  if (!resp.ok && resp.status !== 304) {
    let err: ErrorBody = { code: "unknown", message: `El servidor respondió ${resp.status}` };
    try {
      err = decode<ErrorBody>("ErrorBody", new Uint8Array(await resp.arrayBuffer()));
    } catch {
      // Not one of our error bodies; keep the generic message.
    }
    if (resp.status === 401 && err.code === "unauthorized") onUnauthorized();
    throw new ApiError(resp.status, err.code, err.message);
  }
  return resp;
}

/**
 * Reads response bytes.
 * Response -> Uint8Array [0x92, ...]
 */
async function bytes(resp: Response): Promise<Uint8Array> {
  return new Uint8Array(await resp.arrayBuffer());
}

/**
 * Fetches one object.
 * ("Me", "/v1/auth/me") -> { id: 3, display_name: "Ana", .. }
 */
export async function get<T>(type: WireType, path: string): Promise<T> {
  return decode<T>(type, await bytes(await request("GET", path)));
}

/**
 * Downloads a file from the API and hands it to the browser to save, with
 * the login header a plain link could not send.
 * ("/v1/reports/event.xlsx", "evento.xlsx") -> evento.xlsx saved
 */
export async function download(path: string, fileName: string): Promise<void> {
  saveBlob(await (await request("GET", path)).blob(), fileName);
}

/**
 * Fetches object list.
 * ("Church", "/v1/churches") -> [{ id: 5, name: "Central" }]
 */
export async function getList<T>(type: WireType, path: string): Promise<T[]> {
  return decodeList<T>(type, await bytes(await request("GET", path)));
}

/**
 * Fetches when changed.
 * (.., etag "abc") -> { value: null, etag: "abc" } if unchanged
 */
export async function getIfChanged<T>(
  type: WireType,
  path: string,
  etag: string | null,
): Promise<{ value: T | null; etag: string | null }> {
  const resp = await request("GET", path, undefined, etag ? { "if-none-match": etag } : {});
  if (resp.status === 304) return { value: null, etag };
  return { value: decode<T>(type, await bytes(resp)), etag: resp.headers.get("etag") };
}

/**
 * Posts an object.
 * ("/v1/churches", "ChurchInput", { name: "Central" }, "Saved") -> { id: 5 }
 */
export async function post<T>(
  path: string,
  requestType: WireType | null,
  body: object | null,
  responseType: WireType | null,
): Promise<T> {
  const payload = requestType && body ? encode(requestType, body) : undefined;
  const resp = await request("POST", path, payload);
  const raw = await bytes(resp);
  return (responseType ? decode<T>(responseType, raw) : undefined) as T;
}

/**
 * Generates request id.
 * () -> Uint8Array [0x8c, 0x1e, ...16 bytes]
 */
export function newRequestId(): Uint8Array {
  const id = new Uint8Array(16);
  crypto.getRandomValues(id);
  return id;
}
