// Compact MessagePack, matching crates/core/src/wire.rs.
//
// The server sends every struct as an array: fields go by position, not by
// name. `wire-schema.json` lists each type's fields in order, and a Rust test
// fails if it drifts from the Rust types, so this file never hard-codes a
// field order itself.
//
// Field annotations in the schema:
//   "name"            a plain value: number, string, boolean, null, array of those
//   "name:bytes"      raw bytes (Uint8Array)
//   "name:Type"       a nested struct, or null
//   "name:Type*"      an array of nested structs

import { decode as mpDecode, encode as mpEncode } from "@msgpack/msgpack";
import schema from "../wire-schema.json";

export type WireType = keyof typeof schema;

interface Field {
  name: string;
  nested?: WireType;
  many?: boolean;
}

const fields = new Map<string, Field[]>(
  Object.entries(schema).map(([type, list]) => [
    type,
    (list as string[]).map((f): Field => {
      const [name = "", annotation] = f.split(":");
      if (!annotation || annotation === "bytes") return { name };
      const many = annotation.endsWith("*");
      return { name, nested: (many ? annotation.slice(0, -1) : annotation) as WireType, many };
    }),
  ]),
);

/**
 * Looks up fields.
 * "Church" -> [{ name: "id" }, { name: "name" }, ..]
 */
function fieldsOf(type: WireType): Field[] {
  const list = fields.get(type);
  if (!list) throw new Error(`unknown wire type ${type}`);
  return list;
}

/**
 * Converts to array.
 * { id: 5, name: "Central" } -> [5, "Central", null]
 */
export function toWire(type: WireType, value: object): unknown[] {
  const record = value as Record<string, unknown>;
  return fieldsOf(type).map((f) => {
    const v = record[f.name];
    if (v === undefined || v === null) return null;
    if (!f.nested) return v;
    if (f.many) return (v as object[]).map((item) => toWire(f.nested!, item));
    return toWire(f.nested, v as object);
  });
}

/**
 * Converts from array.
 * [5, "Central", null] -> { id: 5, name: "Central", address: null }
 */
export function fromWire<T>(type: WireType, value: unknown): T {
  if (!Array.isArray(value)) throw new Error(`expected ${type} as an array`);
  const out: Record<string, unknown> = {};
  fieldsOf(type).forEach((f, i) => {
    const v = value[i];
    if (v === null || v === undefined || !f.nested) {
      out[f.name] = v ?? null;
    } else if (f.many) {
      out[f.name] = (v as unknown[]).map((item) => fromWire(f.nested!, item));
    } else {
      out[f.name] = fromWire(f.nested, v);
    }
  });
  return out as T;
}

/**
 * Encodes MessagePack bytes.
 * ("Church", { id: 5, .. }) -> Uint8Array [0x93, ...]
 */
export function encode(type: WireType, value: object): Uint8Array {
  return mpEncode(toWire(type, value));
}

/**
 * Decodes MessagePack bytes.
 * ("Church", [0x93, ...]) -> { id: 5, name: "Central", .. }
 */
export function decode<T>(type: WireType, bytes: Uint8Array): T {
  return fromWire<T>(type, mpDecode(bytes));
}

/**
 * Decodes object list.
 * ("Church", [0x91, ...]) -> [{ id: 5, name: "Central" }]
 */
export function decodeList<T>(type: WireType, bytes: Uint8Array): T[] {
  const raw = mpDecode(bytes);
  if (!Array.isArray(raw)) throw new Error(`expected a list of ${type}`);
  return raw.map((item) => fromWire<T>(type, item));
}
