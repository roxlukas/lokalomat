/**
 * Images attached to a chat message (ADR 0054): scaled down in the page so the
 * request stays small, then sent as `data:` URIs. Shared by the desktop and the phone.
 */
/** Long edge of an attached image. */
export const MAX_EDGE = 1024;
/** Most images in one message (`MAX_IMAGES` in `crates/core/src/chat_images.rs`). */
export const MAX_IMAGES = 4;
/** Formats the models read. */
export const IMAGE_TYPES = ['image/png', 'image/jpeg', 'image/webp'];
const JPEG_QUALITY = 0.85;

/** Size that fits `max` on the long edge, never larger than the original. */
export function fitSize(width: number, height: number, max = MAX_EDGE): { width: number; height: number } {
  const long = Math.max(width, height);
  if (long <= max || long === 0) return { width, height };
  const scale = max / long;
  return { width: Math.max(1, Math.round(width * scale)), height: Math.max(1, Math.round(height * scale)) };
}

/** Image files among pasted or picked files (others, like text, are left alone). */
export function imageFiles(files: Iterable<File> | ArrayLike<File> | null | undefined): File[] {
  if (!files) return [];
  return Array.from(files as ArrayLike<File>).filter((f) => f.type.startsWith('image/'));
}

/** PNG keeps transparency; everything else becomes a JPEG. */
export function outputType(sourceType: string): 'image/png' | 'image/jpeg' {
  return sourceType === 'image/png' ? 'image/png' : 'image/jpeg';
}

/** Scales `file` down and returns it as a `data:` URI of `type`. */
export async function prepareImage(file: Blob, type = outputType(file.type)): Promise<string> {
  const bitmap = await createImageBitmap(file);
  try {
    const { width, height } = fitSize(bitmap.width, bitmap.height);
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('canvas');
    ctx.drawImage(bitmap, 0, 0, width, height);
    return canvas.toDataURL(type, JPEG_QUALITY);
  } finally {
    bitmap.close();
  }
}
