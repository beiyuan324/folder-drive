import { BACKEND_DEFAULTS } from '@/constants';
import { getServerPort, isDesktop } from '@/services/desktop';

declare global {
  interface Window {
    __FOLDER_DRIVE_BASE__?: string;
  }
}

export class ApiRequestError extends Error {
  kind?: string;

  constructor(message: string, kind?: string) {
    super(message);
    this.name = 'ApiRequestError';
    this.kind = kind;
  }
}

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function reachable(base: string, timeout = 600): Promise<boolean> {
  try {
    const res = await fetch(`${base}/api/health`, { signal: AbortSignal.timeout(timeout) });
    return res.ok;
  } catch {
    return false;
  }
}

function isNetworkError(e: unknown): boolean {
  // fetch 连接拒绝/网络失败抛 TypeError；AbortSignal.timeout 超时抛 AbortError
  return e instanceof TypeError || (e instanceof DOMException && e.name === 'AbortError');
}

async function detectBase(): Promise<string> {
  if (window.__FOLDER_DRIVE_BASE__) return window.__FOLDER_DRIVE_BASE__;
  if (isDesktop()) {
    const port = await getServerPort();
    if (port === null) throw new Error('桌面后端尚未就绪，请稍后重试');
    const base = `http://127.0.0.1:${port}`;
    if (await reachable(base, 1000)) return base;
    throw new Error('桌面后端无法连接，请稍后重试');
  }
  // 轮询探测：并行扫 17210..17229，直到后端就绪（最长 30s），避免启动竞态永久失败
  const deadline = Date.now() + 30_000;
  while (Date.now() < deadline) {
    const found = await Promise.all(
      Array.from({ length: BACKEND_DEFAULTS.maxPortTries }, (_, i) =>
        reachable(`http://127.0.0.1:${BACKEND_DEFAULTS.port + i}`)),
    );
    const idx = found.findIndex(Boolean);
    if (idx >= 0) return `http://127.0.0.1:${BACKEND_DEFAULTS.port + idx}`;
    await sleep(500);
  }
  return `http://127.0.0.1:${BACKEND_DEFAULTS.port}`;
}

let basePromise: Promise<string> | null = null;
export function getBase(): Promise<string> {
  if (!basePromise) {
    const pending = detectBase().catch((error) => {
      if (basePromise === pending) basePromise = null;
      throw error;
    });
    basePromise = pending;
  }
  return basePromise;
}

export function resetBase(): void {
  basePromise = null;
}

export async function requestJson<T>(method: string, path: string, body?: unknown): Promise<T> {
  let lastErr: unknown;
  // 写请求可能已在服务端成功，响应中断时不能自动重复执行。
  const attempts = method === 'GET' || method === 'HEAD' ? 3 : 1;
  for (let attempt = 0; attempt < attempts; attempt += 1) {
    try {
      const base = await getBase();
      const res = await fetch(base + path, {
        method,
        headers: body !== undefined ? { 'Content-Type': 'application/json' } : undefined,
        body: body !== undefined ? JSON.stringify(body) : undefined,
      });
      const data = await res.json().catch(() => null);
      if (!res.ok) {
        const msg = data?.error || `请求失败 (${res.status})`;
        throw new ApiRequestError(msg, data?.kind);
      }
      return data as T;
    } catch (e) {
      if (!isNetworkError(e)) throw e;
      lastErr = e;
      resetBase();
      if (attempt + 1 < attempts) await sleep(800 * (attempt + 1));
    }
  }
  throw lastErr;
}

export async function uploadFormData<T>(
  path: string,
  form: FormData,
  fallbackError: string,
): Promise<T> {
  const base = await getBase();
  const res = await fetch(base + path, { method: 'POST', body: form });
  const data = await res.json().catch(() => null);
  if (!res.ok) throw new ApiRequestError(data?.error || fallbackError, data?.kind);
  return data as T;
}
