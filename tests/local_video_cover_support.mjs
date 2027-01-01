import { crc32, deflateSync } from 'node:zlib';

// Encode our own tagged RGB source. The native Host only returns new JPEG pixels.
export function coverPng(width, height = 1) {
  const word = number => { const b = Buffer.alloc(4); b.writeUInt32BE(number); return b; };
  const chunk = (name, bytes) => {
    const body = Buffer.concat([Buffer.from(name), bytes]);
    return Buffer.concat([word(bytes.length), body, word(crc32(body))]);
  };
  const stride = width * 3 + 1, pixels = Buffer.alloc(height * stride);
  for (let y = 0; y < height; y++) {
    for (let i = 1; i < stride; i++) pixels[y * stride + i] = (y * 53 + i * 71 + i * y) % 256;
  }
  return Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'),
    chunk('IHDR', Buffer.concat([word(width), word(height), Buffer.from([8, 2, 0, 0, 0])])),
    chunk('tEXt', Buffer.from('Title\0MEDIA_TAG_5089')),
    chunk('IDAT', deflateSync(pixels)),
    chunk('IEND', Buffer.alloc(0))]);
}
