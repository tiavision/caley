// What a browser gives the web's code, given by the app: requests as the signed-in user, the phone's passkey, and a place
// to keep what this device knows of the vault. Imported first: it takes the place of the browser's own.
import { b64uDecode, b64uEncode } from '../../src/lib/pgp/kek.ts';

/** The app (VaultPage.kt, `@JavascriptInterface`). Each `id` is answered with `answer()`. */
interface App {
  /** a request with a body, whose bytes came before with chunk() */
  request(id: string, method: string, path: string, headers: string): void;
  chunk(id: string, base64: string): void;
  /** a passkey made (`create`) or used (`get`) */
  passkey(id: string, kind: string, options: string): void;
  store(key: string, value: string | null): void;
  stored(): string;
  done(id: string, error: string | null, result: string): void;
  ready(): void;
}

declare global {
  interface Window { app: App; answer: typeof answer }
}

interface Answer { status?: number; body?: string; error?: string; name?: string; [key: string]: unknown }

let count = 0;
const waiting = new Map<string, (a: Answer) => void>();

function answer(id: string, a: Answer): void {
  const done = waiting.get(id);
  waiting.delete(id);
  done?.(a);
}
window.answer = answer;

const ask = (start: (id: string) => void): Promise<Answer> => new Promise((done) => {
  const id = `p${++count}`;
  waiting.set(id, done);
  start(id);
});

/** Bytes for the app in pieces: one string of a large file would be too much for the phone. */
export function give(id: string, bytes: Uint8Array): void {
  const PIECE = 3 * 0x40000;
  for (let at = 0; at < bytes.length; at += PIECE) {
    let s = '';
    const piece = bytes.subarray(at, at + PIECE);
    for (let i = 0; i < piece.length; i += 0x8000) s += String.fromCharCode(...piece.subarray(i, i + 0x8000));
    window.app.chunk(id, btoa(s));
  }
}

// ── Requests: a GET goes to the app as the page's own request, which it answers; one with a body through the bridge ──

const load = window.fetch.bind(window);

window.fetch = async (input, init) => {
  let request = new Request(input, init);
  let res: Response;
  if (request.method === 'GET') {
    // (a web view cuts what the app answers to a Range itself, once more: the app is asked by another name)
    const range = request.headers.get('Range');
    if (range) request = new Request(request.url, { headers: { 'X-Range': range, 'X-If-Range': request.headers.get('If-Range') ?? '' } });
    res = await load(request);
    if (res.headers.has('X-Offline')) throw new TypeError('offline');
  }
  else {
    const body = new Uint8Array(await request.arrayBuffer());
    const { pathname, search } = new URL(request.url);
    const a = await ask((id) => {
      give(id, body);
      window.app.request(id, request.method, pathname + search, JSON.stringify(Object.fromEntries(request.headers)));
    });
    // (a status of 0: the app has no connection)
    if (!a.status) throw new TypeError('offline');
    res = new Response(a.status === 204 ? null : a.body, { status: a.status });
  }
  // the web's code would go to the sign-in page
  if (res.status === 401) throw new Error('signed_out');
  return res;
};

// ── The passkey: the phone's (Passkey.kt), for the server the app is signed in to ────────────────────────────────

const bytes = (b: BufferSource) => (b instanceof ArrayBuffer ? new Uint8Array(b) : new Uint8Array(b.buffer, b.byteOffset, b.byteLength));
const buffer = (s: unknown) => (s ? new Uint8Array(b64uDecode(s as string)).buffer : undefined);

interface Prf { prf?: { eval?: { first: BufferSource } } }

async function ceremony(kind: 'create' | 'get', options: Record<string, unknown>, extensions: Prf | undefined): Promise<Credential> {
  const first = extensions?.prf?.eval?.first;
  const a = await ask((id) => window.app.passkey(id, kind, JSON.stringify({ ...options, prf: first ? b64uEncode(bytes(first)) : null })));
  if (a.error !== undefined) throw new DOMException(a.error, a.name ?? 'NotAllowedError');
  const response = kind === 'create'
    ? { clientDataJSON: buffer(a.clientData), attestationObject: buffer(a.attestation) }
    : { clientDataJSON: buffer(a.clientData), authenticatorData: buffer(a.authenticatorData), signature: buffer(a.signature), userHandle: buffer(a.userHandle) ?? null };
  return {
    id: a.id as string, rawId: buffer(a.id), type: 'public-key', response,
    getClientExtensionResults: () => ({ prf: { enabled: true, ...(a.prf ? { results: { first: buffer(a.prf) } } : {}) } }),
  } as unknown as Credential;
}

const list = (all: PublicKeyCredentialDescriptor[] | undefined) => (all ?? []).map((c) => b64uEncode(bytes(c.id)));

Object.defineProperty(navigator, 'credentials', { value: {
  create: ({ publicKey: o }: { publicKey: PublicKeyCredentialCreationOptions }) => ceremony('create', {
    rpId: o.rp.id, challenge: b64uEncode(bytes(o.challenge)), userId: b64uEncode(bytes(o.user.id)),
    algorithms: o.pubKeyCredParams.map((p) => p.alg), exclude: list(o.excludeCredentials),
  }, o.extensions as Prf | undefined),
  get: ({ publicKey: o }: { publicKey: PublicKeyCredentialRequestOptions }) => ceremony('get', {
    rpId: o.rpId, challenge: b64uEncode(bytes(o.challenge)), allow: list(o.allowCredentials),
  }, o.extensions as Prf | undefined),
} });

// ── What this device keeps (its passkey's id, the vault as it was last seen): with the app's other secrets ────────

const kept = new Map(Object.entries(JSON.parse(window.app.stored()) as Record<string, string>));

Object.defineProperty(window, 'localStorage', { value: {
  getItem: (key: string) => kept.get(key) ?? null,
  setItem: (key: string, value: string) => { kept.set(key, value); window.app.store(key, value); },
  removeItem: (key: string) => { kept.delete(key); window.app.store(key, null); },
} });
