import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import { createFixtureBridge } from '../../../bridge/fixture-bridge';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import { PairingWizardOverlay } from '../PairingWizardOverlay';
import {
  formatCountdownMmSs,
  formatSasCodeGrouped,
  normalizeShortCode,
  validateDeviceAlias,
  validatePairingCodeOrUri,
} from '../pairingValidation';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const SAMPLE_EK = '7f3c91a4e2b850d6c4f18e920a5b73d16e4c82f09a13b5d74c8e0f126a9b3c41';
const SAMPLE_XK = '4b82e6c019f73a5d8e2c40b17f6a93d25c0e84a71b39f2d68e4c1a057b9d2e14';

describe('S-04 Pairing Validation, Camera Feature Gate & >5s Stalled Escape Hatch', () => {
  it('validates Crockford Base32 8-char codes and strict cc-agent://pair?v=2 URIs (1:1 backend parity)', () => {
    expect(normalizeShortCode(' 4k9m-7p2x ')).toBe('4K9M7P2X');
    expect(validatePairingCodeOrUri('4k9m-7p2x').valid).toBe(true);
    expect(validatePairingCodeOrUri('4K9M').valid).toBe(false);
    // Ambiguous Crockford characters (I, L, O, U) are rejected
    expect(validatePairingCodeOrUri('4K9MI0LU').valid).toBe(false);

    const validUri = `cc-agent://pair?v=2&host_id=host-mac-01&alias=MacBook-Pro&ek=${SAMPLE_EK}&xk=${SAMPLE_XK}&slot=slot-1&token=4K9M7P2X&exp=1760000300000`;
    const parsedUri = validatePairingCodeOrUri(validUri);
    expect(parsedUri.valid).toBe(true);
    expect(parsedUri.parsed?.kind).toBe('uri');
    expect(parsedUri.parsed?.normalizedToken).toBe('4K9M7P2X');
    expect(parsedUri.parsed?.hostId).toBe('host-mac-01');
    expect(parsedUri.parsed?.hostAlias).toBe('MacBook-Pro');

    // Reject v=1, extra path segments, fragments, duplicate params, short keys, all-zero keys, shorthand keys
    expect(validatePairingCodeOrUri(validUri.replace('v=2', 'v=1')).valid).toBe(false);
    expect(validatePairingCodeOrUri(validUri.replace('://pair?', '://pair/extra?')).valid).toBe(false);
    expect(validatePairingCodeOrUri(`${validUri}#frag`).valid).toBe(false);
    expect(validatePairingCodeOrUri(`${validUri}&token=4K9M7P2X`).valid).toBe(false);
    expect(validatePairingCodeOrUri(validUri.replace(SAMPLE_EK, '11')).valid).toBe(false);
    expect(validatePairingCodeOrUri(validUri.replace(SAMPLE_EK, '0'.repeat(64))).valid).toBe(false);
    expect(validatePairingCodeOrUri('cc-agent://pair?v=2&h=host-1&t=4K9M7P2X').valid).toBe(false);

    expect(validateDeviceAlias('Mac Studio')).toBeNull();
    expect(validateDeviceAlias('   ')).not.toBeNull();
    expect(formatSasCodeGrouped('482917')).toBe('482 917');
    expect(formatCountdownMmSs(300_000)).toBe('05:00');
    expect(formatCountdownMmSs(61_001)).toBe('01:02');
    expect(formatCountdownMmSs(0)).toBe('00:00');
  });

  it('omits camera QR scan button when BarcodeDetector is unsupported (Zero-Stub CS-02)', () => {
    const bridge = createFixtureBridge();
    render(
      <ThemeProvider>
        <BridgeProvider bridge={bridge}>
          <OverlayStackProvider>
            <PairingWizardOverlay open onClose={vi.fn()} />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );
    expect(screen.queryByTestId('pairing-scan-qr-btn')).toBeNull();
  });

  it('shows 200ms debounced preflight error and preserves inputs verbatim on >5s stalled cancel', () => {
    vi.useFakeTimers();
    const bridge = createFixtureBridge();
    const onClose = vi.fn();

    render(
      <ThemeProvider>
        <BridgeProvider bridge={bridge}>
          <OverlayStackProvider>
            <PairingWizardOverlay open onClose={onClose} stalledThresholdMs={5000} />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    const codeInput = screen.getByTestId('pairing-code-input') as HTMLInputElement;
    const aliasInput = screen.getByTestId('pairing-alias-input') as HTMLInputElement;

    // 200ms debounced preflight error on partial short code
    fireEvent.change(codeInput, { target: { value: '4K9M' } });
    expect(screen.queryByRole('alert')).toBeNull();
    act(() => {
      vi.advanceTimersByTime(210);
    });
    expect(screen.getByRole('alert').textContent).toContain('请输入 8 位短配对码');

    // Fill S10W5500 + custom alias and submit -> >5s stalled escape appears
    fireEvent.change(codeInput, { target: { value: 'S10W5500' } });
    fireEvent.change(aliasInput, { target: { value: 'My Work Mac' } });
    act(() => {
      vi.advanceTimersByTime(210);
    });

    const submitBtn = screen.getByTestId('pairing-submit-btn');
    fireEvent.click(submitBtn);

    // 0-150ms silent lock: zero spinner
    act(() => {
      vi.advanceTimersByTime(100);
    });
    expect(submitBtn.querySelector('[data-spinner="true"]')).toBeNull();

    // >150ms inline phase copy appears
    act(() => {
      vi.advanceTimersByTime(100);
    });
    expect(submitBtn.textContent).toContain('正在协商端到端加密通道…');

    // >5s escape hatch appears
    act(() => {
      vi.advanceTimersByTime(4900);
    });
    expect(screen.getByTestId('pairing-stalled-escape')).toBeTruthy();

    // Cancel & edit preserves both codeOrUri and deviceAlias verbatim!
    fireEvent.click(screen.getByTestId('pairing-cancel-stalled-btn'));
    expect(screen.queryByTestId('pairing-stalled-escape')).toBeNull();
    expect(codeInput.value).toBe('S10W5500');
    expect(aliasInput.value).toBe('My Work Mac');
    expect(onClose).not.toHaveBeenCalled();
  });

  it('fills valid QR payload via live BarcodeDetector and stops late getUserMedia tracks on close', async () => {
    const origMatchMedia = window.matchMedia;
    const origBarcodeDetector = (window as unknown as { BarcodeDetector?: unknown }).BarcodeDetector;
    const origMediaDevices = navigator.mediaDevices;
    const origRaf = window.requestAnimationFrame;
    const origCancelRaf = window.cancelAnimationFrame;

    const validUri = `cc-agent://pair?v=2&host_id=host-mac-01&alias=MacBook-Pro&ek=${SAMPLE_EK}&xk=${SAMPLE_XK}&slot=slot-1&token=4K9M7P2X&exp=1760000300000`;
    const rafQueue: FrameRequestCallback[] = [];

    window.matchMedia = vi.fn().mockImplementation((query: string) => ({
      matches: query.includes('max-width: 767px') || query.includes('pointer: coarse'),
      media: query,
      onchange: null,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    }));

    window.requestAnimationFrame = vi.fn((cb: FrameRequestCallback) => {
      rafQueue.push(cb);
      return rafQueue.length;
    });
    window.cancelAnimationFrame = vi.fn();

    class MockBarcodeDetector {
      async detect(): Promise<Array<{ rawValue?: string }>> {
        return [{ rawValue: validUri }];
      }
    }
    (window as unknown as { BarcodeDetector?: unknown }).BarcodeDetector = MockBarcodeDetector;

    const firstTrackStop = vi.fn();
    const firstStream = {
      getTracks: () => [{ stop: firstTrackStop }],
    } as unknown as MediaStream;

    let resolveLateStream: ((stream: MediaStream) => void) | null = null;
    const getUserMediaMock = vi
      .fn()
      .mockResolvedValueOnce(firstStream)
      .mockImplementationOnce(
        () =>
          new Promise<MediaStream>((resolve) => {
            resolveLateStream = resolve;
          }),
      );

    Object.defineProperty(navigator, 'mediaDevices', {
      configurable: true,
      value: { getUserMedia: getUserMediaMock },
    });

    try {
      const bridge = createFixtureBridge();
      const { rerender } = render(
        <ThemeProvider>
          <BridgeProvider bridge={bridge}>
            <OverlayStackProvider>
              <PairingWizardOverlay open onClose={vi.fn()} />
            </OverlayStackProvider>
          </BridgeProvider>
        </ThemeProvider>,
      );

      // 1. Live scan detects QR payload, fills input, and stops tracks
      rafQueue.length = 0;
      const scanBtn = screen.getByTestId('pairing-scan-qr-btn');
      await act(async () => {
        fireEvent.click(scanBtn);
        await Promise.resolve();
      });

      const video = document.querySelector('video') as HTMLVideoElement | null;
      expect(video).not.toBeNull();
      if (video) {
        Object.defineProperty(video, 'readyState', { configurable: true, value: 4 });
        video.play = vi.fn().mockResolvedValue(undefined);
      }

      await act(async () => {
        for (const cb of rafQueue.splice(0)) {
          cb(16);
        }
        await Promise.resolve();
        await Promise.resolve();
      });

      const codeInput = screen.getByTestId('pairing-code-input') as HTMLInputElement;
      expect(codeInput.value).toBe(validUri);
      expect(firstTrackStop).toHaveBeenCalledTimes(1);

      // 2. Closing overlay while a second getUserMedia is pending stops late-resolved tracks
      fireEvent.click(screen.getByTestId('pairing-scan-qr-btn'));
      rerender(
        <ThemeProvider>
          <BridgeProvider bridge={bridge}>
            <OverlayStackProvider>
              <PairingWizardOverlay open={false} onClose={vi.fn()} />
            </OverlayStackProvider>
          </BridgeProvider>
        </ThemeProvider>,
      );

      const lateTrackStop = vi.fn();
      await act(async () => {
        resolveLateStream?.({
          getTracks: () => [{ stop: lateTrackStop }],
        } as unknown as MediaStream);
        await Promise.resolve();
      });

      expect(lateTrackStop).toHaveBeenCalledTimes(1);
    } finally {
      window.matchMedia = origMatchMedia;
      (window as unknown as { BarcodeDetector?: unknown }).BarcodeDetector = origBarcodeDetector;
      Object.defineProperty(navigator, 'mediaDevices', {
        configurable: true,
        value: origMediaDevices,
      });
      window.requestAnimationFrame = origRaf;
      window.cancelAnimationFrame = origCancelRaf;
    }
  });
});
