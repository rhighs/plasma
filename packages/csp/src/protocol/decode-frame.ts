import { envelopeSchema, type RpcEnvelope } from "./rpc-envelope.ts";

export interface DecodedFrame {
  readonly message: RpcEnvelope;
  readonly frameBytes: number;
  readonly itemsArrayBytes?: number;
}

export interface DecodeOptions {
  readonly maxFrameBytes?: number;
  readonly maxDepth?: number;
}

export class ProtocolError extends Error {
  readonly code: string;

  constructor(code: string) {
    super(code);
    this.name = "ProtocolError";
    this.code = code;
  }
}

// Decode keys before JSON.parse loses duplicates; keep exact array spans.
export function decodeFrame(
  bytes: Uint8Array,
  options: DecodeOptions = {},
): DecodedFrame {
  const maxBytes = options.maxFrameBytes ?? 65536;
  const maxDepth = options.maxDepth ?? 64;

  if (
    !Number.isSafeInteger(maxBytes) ||
    maxBytes < 1 ||
    !Number.isSafeInteger(maxDepth) ||
    maxDepth < 1 ||
    maxDepth > 256
  ) {
    throw new ProtocolError("invalid_limits");
  }

  if (bytes.byteLength > maxBytes) {
    throw new ProtocolError("frame_too_large");
  }

  let source: string;

  try {
    source = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(
      bytes,
    );
  } catch {
    throw new ProtocolError("invalid_utf8");
  }

  let position = 0;
  let itemsArrayBytes: number | undefined;
  const whitespace = (): void => {
    while ([32, 9, 10, 13].includes(source.charCodeAt(position))) {
      position++;
    }
  };

  function string(): string {
    const start = position++;

    while (position < source.length) {
      const code = source.charCodeAt(position++);

      if (code === 92) {
        position++;
        continue;
      }

      if (code === 34) {
        const value: unknown = JSON.parse(source.slice(start, position));

        if (typeof value !== "string" || !value.isWellFormed()) {
          throw new ProtocolError("invalid_unicode");
        }

        return value;
      }
    }

    throw new ProtocolError("invalid_json");
  }

  function value(depth: number, path: readonly string[]): void {
    if (depth > maxDepth) {
      throw new ProtocolError("max_depth");
    }

    whitespace();
    const start = position;
    const character = source[position];

    if (character === "{") {
      position++;
      whitespace();
      const keys = new Set<string>();

      if (source[position] === "}") {
        position++;
        return;
      }

      for (;;) {
        if (source.charCodeAt(position) !== 34) {
          throw new ProtocolError("invalid_json");
        }

        const key = string();

        if (keys.has(key)) {
          throw new ProtocolError("duplicate_key");
        }

        keys.add(key);
        whitespace();

        if (source[position++] !== ":") {
          throw new ProtocolError("invalid_json");
        }

        value(depth + 1, [...path, key]);
        whitespace();
        const next = source[position++];

        if (next === "}") {
          return;
        }

        if (next !== ",") {
          throw new ProtocolError("invalid_json");
        }

        whitespace();
      }
    }

    if (character === "[") {
      position++;
      whitespace();

      if (source[position] !== "]") {
        for (;;) {
          value(depth + 1, [...path, "[]"]);
          whitespace();

          if (source[position] === "]") {
            break;
          }

          if (source[position++] !== ",") {
            throw new ProtocolError("invalid_json");
          }
        }
      }

      position++;

      if (path.length === 2 && path[0] === "result" && path[1] === "items") {
        itemsArrayBytes = new TextEncoder().encode(
          source.slice(start, position),
        ).byteLength;
      }

      return;
    }

    if (source.charCodeAt(position) === 34) {
      string();
      return;
    }

    while (
      position < source.length &&
      ![
        " ",
        String.fromCharCode(9),
        String.fromCharCode(10),
        String.fromCharCode(13),
        ",",
        "]",
        "}",
      ].includes(source[position] ?? "")
    ) {
      position++;
    }

    if (position === start) {
      throw new ProtocolError("invalid_json");
    }

    const primitive: unknown = JSON.parse(source.slice(start, position));

    if (typeof primitive === "number" && !Number.isFinite(primitive)) {
      throw new ProtocolError("nonfinite_number");
    }
  }

  try {
    value(0, []);
    whitespace();

    if (position !== source.length) {
      throw new ProtocolError("invalid_json");
    }

    const raw: unknown = JSON.parse(source);
    const parsed = envelopeSchema.safeParse(raw);

    if (!parsed.success) {
      throw new ProtocolError("invalid_envelope");
    }

    return {
      message: parsed.data,
      frameBytes: bytes.byteLength,
      ...(itemsArrayBytes === undefined ? {} : { itemsArrayBytes }),
    };
  } catch (error) {
    if (error instanceof ProtocolError) {
      throw error;
    }

    throw new ProtocolError("invalid_json");
  }
}
