import { describe, expect, it } from 'vitest';
import {
  classifyAllowedDevServerUrl,
  findDevServerUrlsInText,
  normalizeUrlForNativeBrowser,
  stripAnsiSequences,
} from '../terminalUrlMatcher';

describe('terminalUrlMatcher (S-15 / B-06)', () => {
  it('extracts localhost, loopback, and private LAN URLs through ANSI escapes', () => {
    const ansiLine =
      '  ➜  Local:   \x1b[36mhttp://localhost:5173/\x1b[0m\r\n' +
      '  ➜  Loopback:\x1b[36mhttps://127.0.0.1:8443/app?tab=1\x1b[0m)\r\n' +
      '  ➜  Network: \x1b[36mhttp://192.168.1.42:5173/\x1b[0m, \x1b[36mhttp://10.0.0.8:3000.\x1b[0m\r\n' +
      '  ➜  RFC172:  http://172.16.4.9:8000/status and http://[::1]:4173/';

    expect(stripAnsiSequences('\x1b[32mVITE\x1b[0m')).toBe('VITE');
    const found = findDevServerUrlsInText(ansiLine);
    expect(found.map((f) => ({ url: f.url, scope: f.scope }))).toEqual([
      { url: 'http://localhost:5173/', scope: 'localhost' },
      { url: 'https://127.0.0.1:8443/app?tab=1', scope: 'localhost' },
      { url: 'http://192.168.1.42:5173/', scope: 'lan' },
      { url: 'http://10.0.0.8:3000', scope: 'lan' },
      { url: 'http://172.16.4.9:8000/status', scope: 'lan' },
      { url: 'http://[::1]:4173/', scope: 'localhost' },
    ]);
  });

  it('rejects non-HTTP schemes, missing ports, out-of-range ports, and public IPs', () => {
    expect(classifyAllowedDevServerUrl('javascript:alert(1)')).toBeNull();
    expect(classifyAllowedDevServerUrl('file:///etc/passwd')).toBeNull();
    expect(classifyAllowedDevServerUrl('http://localhost')).toBeNull();
    expect(classifyAllowedDevServerUrl('http://localhost:0')).toBeNull();
    expect(classifyAllowedDevServerUrl('http://localhost:70000')).toBeNull();
    expect(classifyAllowedDevServerUrl('https://example.com:8080')).toBeNull();
    expect(classifyAllowedDevServerUrl('http://172.15.0.1:8080')).toBeNull();
    expect(classifyAllowedDevServerUrl('http://172.32.0.1:8080')).toBeNull();
    expect(classifyAllowedDevServerUrl('http://192.168.300.1:5173')).toBeNull();
  });

  it('normalizes 0.0.0.0 bind addresses to localhost for native OS browser launch', () => {
    expect(classifyAllowedDevServerUrl('http://0.0.0.0:5173/')).toBe('localhost');
    expect(normalizeUrlForNativeBrowser('http://0.0.0.0:5173/dashboard')).toBe(
      'http://localhost:5173/dashboard',
    );
    expect(normalizeUrlForNativeBrowser('http://192.168.1.42:5173/')).toBe(
      'http://192.168.1.42:5173/',
    );
  });
});
