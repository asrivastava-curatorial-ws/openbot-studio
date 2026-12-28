import qrcode from "qrcode-generator";

/** A QR code as one path: the number of squares along a side, margins included, and what to draw. */
export function qr(text: string) {
  const q = qrcode(0, "M");
  q.addData(text);
  q.make();
  const n = q.getModuleCount();
  let d = "";
  for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) if (q.isDark(y, x)) d += `M${x + 2} ${y + 2}h1v1h-1z`;
  return { n: n + 4, d };
}
