import {
  decodeFrame,
  ProtocolError,
  type DecodedFrame,
} from "../protocol/index.ts";

export class FrameReader {
  private buffer = new Uint8Array(0);
  private length = 0;
  private limit: number;
  private failed = false;

  constructor(maxFrameBytes = 65536) {
    this.limit = this.validate(maxFrameBytes);
  }

  private validate(value: number): number {
    if (!Number.isSafeInteger(value) || value < 1 || value > 16777216) {
      throw new ProtocolError("invalid_limits");
    }

    return value;
  }

  setLimit(value: number): void {
    this.limit = this.validate(value);

    if (this.length > this.limit) {
      throw new ProtocolError("frame_too_large");
    }
  }

  push(chunk: Uint8Array, onFrame: (frame: DecodedFrame) => void): void {
    if (this.failed) {
      throw new ProtocolError("reader_closed");
    }

    try {
      let start = 0;

      for (let i = 0; i < chunk.length; i++) {
        if (chunk[i] === 10) {
          this.append(chunk.subarray(start, i));
          const size = this.length;
          const bytes = this.buffer.subarray(0, size);
          this.length = 0;
          const frame = decodeFrame(bytes, { maxFrameBytes: this.limit });
          onFrame(frame);
          start = i + 1;
        }
      }

      this.append(chunk.subarray(start));
    } catch (error) {
      this.failed = true;
      throw error;
    }
  }

  private append(bytes: Uint8Array): void {
    const size = this.length + bytes.length;

    if (size > this.limit) {
      throw new ProtocolError("frame_too_large");
    }

    if (size > this.buffer.length) {
      const next = new Uint8Array(
        Math.min(this.limit, Math.max(size, this.buffer.length * 2, 1024)),
      );
      next.set(this.buffer.subarray(0, this.length));
      this.buffer = next;
    }

    this.buffer.set(bytes, this.length);
    this.length = size;
  }

  end(): void {
    this.failed = true;

    if (this.length !== 0) {
      throw new ProtocolError("unterminated_frame");
    }
  }
}
