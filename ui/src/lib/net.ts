import { signal } from "@preact/signals";

/** Turns true when the server says the sign-in is gone. */
export const signedOut = signal(false);

export class ApiError extends Error {
  constructor(message: string, public status: number, public needsCode = false) {
    super(message);
  }
}

let bearer = "";
export const useKey = (key: string) => { bearer = key; };

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

async function request(method: string, path: string, body?: unknown): Promise<Response> {
  const raw = body instanceof Blob || body instanceof ArrayBuffer;
  const headers: Record<string, string> = {};
  if (body !== undefined && !raw) headers["content-type"] = "application/json";
  if (bearer) headers.authorization = `Bearer ${bearer}`;
  for (let attempt = 0; ; attempt++) {
    let res: Response;
    try {
      res = await fetch(path, { method, headers, body: raw ? (body as Blob) : body === undefined ? undefined : JSON.stringify(body) });
    } catch {
      throw new ApiError("OpenBot isn't answering. Check that it is still running.", 0);
    }
    // Files are being moved; the server says when to come back.
    if (res.status === 503 && attempt < 40) {
      await wait(1500);
      continue;
    }
    if (res.ok) return res;
    if (res.status === 401 && !path.startsWith("/api/login")) signedOut.value = true;
    const text = await res.text();
    let message = text;
    let code = false;
    try {
      const body = JSON.parse(text);
      message = body.error ?? text;
      code = body.code === true;
    } catch { /* plain text */ }
    if (res.status === 413) message = "That file is too large.";
    throw new ApiError(message || `The server answered ${res.status}.`, res.status, code);
  }
}

export async function call<T = any>(method: string, path: string, body?: unknown): Promise<T> {
  return (await request(method, path, body)).json();
}
export const get = <T = any>(path: string) => call<T>("GET", path);
export const post = <T = any>(path: string, body: unknown = {}) => call<T>("POST", path, body);
export const put = <T = any>(path: string, body: unknown) => call<T>("PUT", path, body);
export const del = <T = any>(path: string) => call<T>("DELETE", path);
export const blob = async (method: string, path: string, body?: unknown) => (await request(method, path, body)).blob();

/** Saves a file the server makes. A plain link lets the desktop app and browsers show their own dialog. */
export async function download(path: string) {
  const res = await request("GET", path);
  const name = /filename="([^"]+)"/.exec(res.headers.get("content-disposition") ?? "")?.[1] ?? "download";
  keepFile(name, await res.blob());
  return name;
}

/** Hands a file to the browser, or to the desktop app, to put in the Downloads folder. */
export function keepFile(name: string, data: Blob) {
  const url = URL.createObjectURL(data);
  const a = Object.assign(document.createElement("a"), { href: url, download: name });
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

/** A socket that reconnects by itself. */
export class Line {
  private ws?: WebSocket;
  private tries = 0;
  private closed = false;
  private timer = 0;
  readonly up = signal(false);

  constructor(private path: string, private onMessage: (m: any) => void, private onOpen?: () => void) {
    this.open();
  }

  private open() {
    const url = new URL(this.path, location.href);
    url.protocol = url.protocol.replace("http", "ws");
    const ws = (this.ws = new WebSocket(url));
    ws.onopen = () => {
      this.tries = 0;
      this.up.value = true;
      this.onOpen?.();
    };
    ws.onmessage = (e) => this.onMessage(JSON.parse(e.data));
    ws.onclose = () => {
      this.up.value = false;
      if (!this.closed) this.timer = window.setTimeout(() => this.open(), Math.min(500 * 2 ** this.tries++, 8000));
    };
  }

  send(m: unknown): boolean {
    if (this.ws?.readyState !== WebSocket.OPEN) return false;
    this.ws.send(m instanceof ArrayBuffer ? m : JSON.stringify(m));
    return true;
  }

  close() {
    this.closed = true;
    clearTimeout(this.timer);
    this.ws?.close();
  }
}
