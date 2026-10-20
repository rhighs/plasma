import { decodeFrame, type DecodeOptions } from "./decode-frame.ts";
import { envelopeSchema } from "./rpc-envelope.ts";

export function encodeFrame(
  message: unknown,
  options: DecodeOptions = {},
): Uint8Array {
  const text = JSON.stringify(envelopeSchema.parse(message));
  const bytes = new TextEncoder().encode(text);
  decodeFrame(bytes, options);
  const frame = new Uint8Array(bytes.byteLength + 1);
  frame.set(bytes);
  frame[bytes.byteLength] = 10;

  return frame;
}
