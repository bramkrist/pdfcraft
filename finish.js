// Pages as pictures: black-only PDF and PNG / JPG / TIFF export. All in the browser.

const MAX_PIXELS = 200 * 1024 * 1024; // the engine's limit for one grey job

// Draw every page of a pdf.js document at `dpi` and hand each canvas to `use`.
async function eachPage(doc, dpi, use, progress) {
  let total = 0;
  for (let n = 1; n <= doc.numPages; n++) {
    const page = await doc.getPage(n);
    const vp = page.getViewport({ scale: dpi / 72 });
    const w = Math.max(1, Math.round(vp.width));
    const h = Math.max(1, Math.round(vp.height));
    total += w * h;
    if (w > 16384 || h > 16384 || total > MAX_PIXELS) throw new Error('Terlalu besar: turunkan resolusi atau kurangi halaman.');
    const cv = document.createElement('canvas');
    cv.width = w;
    cv.height = h;
    const ctx = cv.getContext('2d', { willReadFrequently: true });
    ctx.fillStyle = '#fff';
    ctx.fillRect(0, 0, w, h);
    await page.render({ canvasContext: ctx, viewport: vp, intent: 'print' }).promise;
    progress(n, doc.numPages);
    await use(cv, n, { w, h, mm: [(vp.width / dpi) * 25.4, (vp.height / dpi) * 25.4] });
    cv.width = cv.height = 0;
  }
}

export async function grayPdf(engine, doc, dpi, progress) {
  const chunks = [];
  const pages = [];
  await eachPage(doc, dpi, (cv, n, { w, h, mm }) => {
    const rgba = cv.getContext('2d').getImageData(0, 0, w, h).data;
    const gray = new Uint8Array(w * h);
    for (let i = 0; i < gray.length; i++) gray[i] = (rgba[i * 4] * 77 + rgba[i * 4 + 1] * 150 + rgba[i * 4 + 2] * 29 + 128) >> 8;
    chunks.push(gray);
    pages.push({ px: [w, h], mm });
  }, progress);
  const all = new Uint8Array(chunks.reduce((a, c) => a + c.length, 0));
  let at = 0;
  for (const c of chunks) { all.set(c, at); at += c.length; }
  return engine.grayPdf(all, JSON.stringify(pages));
}

// An uncompressed RGB TIFF with its resolution.
export function tiff(rgba, w, h, dpi) {
  const tags = 12;
  const ifd = 8;
  const bits = ifd + 2 + tags * 12 + 4;
  const res = bits + 6;
  const data = res + 16;
  const out = new Uint8Array(data + w * h * 3);
  const v = new DataView(out.buffer);
  out.set([0x49, 0x49, 42, 0]);
  v.setUint32(4, ifd, true);
  v.setUint16(ifd, tags, true);
  let at = ifd + 2;
  const tag = (id, type, count, value) => {
    v.setUint16(at, id, true);
    v.setUint16(at + 2, type, true);
    v.setUint32(at + 4, count, true);
    if (type === 3 && count === 1) v.setUint16(at + 8, value, true);
    else v.setUint32(at + 8, value, true);
    at += 12;
  };
  tag(256, 4, 1, w);
  tag(257, 4, 1, h);
  tag(258, 3, 3, bits);
  tag(259, 3, 1, 1); // no compression
  tag(262, 3, 1, 2); // RGB
  tag(273, 4, 1, data);
  tag(277, 3, 1, 3);
  tag(278, 4, 1, h);
  tag(279, 4, 1, w * h * 3);
  tag(282, 5, 1, res);
  tag(283, 5, 1, res + 8);
  tag(296, 3, 1, 2); // inches
  [8, 8, 8].forEach((b, i) => v.setUint16(bits + i * 2, b, true));
  [dpi, 1, dpi, 1].forEach((x, i) => v.setUint32(res + i * 4, x, true));
  for (let i = 0, o = data; i < w * h; i++) {
    out[o++] = rgba[i * 4];
    out[o++] = rgba[i * 4 + 1];
    out[o++] = rgba[i * 4 + 2];
  }
  return out;
}

const CRC = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
function crc32(bytes) {
  let c = 0xffffffff;
  for (let i = 0; i < bytes.length; i++) c = CRC[(c ^ bytes[i]) & 255] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

// A ZIP with the files stored as they are (pictures hardly compress further).
export function zip(files) {
  const enc = new TextEncoder();
  const parts = [];
  const central = [];
  let offset = 0;
  const record = (size, fill) => {
    const b = new Uint8Array(size);
    fill(new DataView(b.buffer));
    return b;
  };
  for (const { name, bytes } of files) {
    const nm = enc.encode(name);
    const crc = crc32(bytes);
    const common = (v, at) => {
      v.setUint16(at, 20, true); // version needed
      v.setUint16(at + 2, 0x0800, true); // UTF-8 names
      v.setUint32(at + 10, crc, true);
      v.setUint32(at + 14, bytes.length, true);
      v.setUint32(at + 18, bytes.length, true);
      v.setUint16(at + 22, nm.length, true);
    };
    const local = record(30, (v) => { v.setUint32(0, 0x04034b50, true); common(v, 4); });
    const entry = record(46, (v) => { v.setUint32(0, 0x02014b50, true); v.setUint16(4, 20, true); common(v, 6); v.setUint32(42, offset, true); });
    parts.push(local, nm, bytes);
    central.push(entry, nm);
    offset += 30 + nm.length + bytes.length;
  }
  const size = central.reduce((a, b) => a + b.length, 0);
  const end = record(22, (v) => {
    v.setUint32(0, 0x06054b50, true);
    v.setUint16(8, files.length, true);
    v.setUint16(10, files.length, true);
    v.setUint32(12, size, true);
    v.setUint32(16, offset, true);
  });
  return new Blob([...parts, ...central, end], { type: 'application/zip' });
}

// Every page as a picture: one file, or a ZIP of them.
export async function pictures(doc, format, dpi, root, progress) {
  const files = [];
  const type = format === 'jpg' ? 'image/jpeg' : 'image/png';
  await eachPage(doc, dpi, async (cv, n, { w, h }) => {
    let bytes;
    if (format === 'tiff') {
      bytes = tiff(cv.getContext('2d').getImageData(0, 0, w, h).data, w, h, dpi);
    } else {
      const blob = await new Promise((res) => cv.toBlob(res, type, 0.92));
      if (!blob) throw new Error('Gambar terlalu besar untuk browser ini: turunkan resolusi.');
      bytes = new Uint8Array(await blob.arrayBuffer());
    }
    files.push({ name: `${root}_${String(n).padStart(3, '0')}.${format}`, bytes });
  }, progress);
  if (files.length === 1) return { name: files[0].name, blob: new Blob([files[0].bytes]) };
  return { name: `${root}_${format}.zip`, blob: zip(files) };
}
