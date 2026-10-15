// The web panel's codec against real messages encoded by Rust.
//
// wire-fixtures.json is written by `web_fixtures_are_current` in
// crates/core/src/wire.rs. Each entry holds the MessagePack bytes Rust
// produced and the same value as JSON. Decoding the bytes must give the
// value, and encoding the value must give the bytes back exactly.

import { describe, expect, it } from "vitest";
import fixtures from "./wire-fixtures.json";
import schema from "./wire-schema.json";
import { decode, encode, type WireType } from "./lib/wire";

function fromHex(hex: string): Uint8Array {
  const out = new Uint8Array(hex.length / 2);
  for (let i = 0; i < out.length; i++) out[i] = parseInt(hex.slice(i * 2, i * 2 + 2), 16);
  return out;
}

/** Uint8Array to plain arrays, the shape serde_json gives bytes. */
function plain(value: unknown): unknown {
  if (value instanceof Uint8Array) return Array.from(value);
  if (Array.isArray(value)) return value.map(plain);
  if (value && typeof value === "object") {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, plain(v)]));
  }
  return value;
}

/** The reverse: turn byte arrays back into Uint8Array where the schema says bytes. */
function withBytes(type: string, value: Record<string, unknown>): Record<string, unknown> {
  const out: Record<string, unknown> = { ...value };
  for (const field of (schema as Record<string, string[]>)[type] ?? []) {
    const [name = "", annotation] = field.split(":");
    const v = out[name];
    if (v == null || !annotation) continue;
    if (annotation === "bytes") {
      out[name] = new Uint8Array(v as number[]);
    } else if (annotation.endsWith("*")) {
      const inner = annotation.slice(0, -1);
      out[name] = (v as Record<string, unknown>[]).map((item) => withBytes(inner, item));
    } else {
      out[name] = withBytes(annotation, v as Record<string, unknown>);
    }
  }
  return out;
}

describe("wire codec against Rust", () => {
  for (const f of fixtures as { type: WireType; hex: string; value: Record<string, unknown> }[]) {
    it(`decodes ${f.type}`, () => {
      expect(plain(decode(f.type, fromHex(f.hex)))).toEqual(f.value);
    });

    it(`encodes ${f.type} byte for byte`, () => {
      const bytes = encode(f.type, withBytes(f.type, f.value));
      expect(Array.from(bytes)).toEqual(Array.from(fromHex(f.hex)));
    });
  }
});
