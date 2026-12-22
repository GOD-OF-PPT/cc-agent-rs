import { useCallback, useEffect, useRef, useState } from 'react';
import type { ClientBridge } from '../../bridge';
import { Button, ErrorBanner, ResponsiveOverlay, Skeleton } from '../../design-system';

export interface AssetPreviewTarget {
  blake3Hex: string;
  label: string;
  initialUrl?: string | null;
}

export interface AssetPreviewLightboxProps {
  open: boolean;
  hostId: string;
  hostAlias: string;
  bridge: ClientBridge;
  target: AssetPreviewTarget | null;
  onClose: () => void;
}

/**
 * Original image preview lightbox built on `<ResponsiveOverlay />` (`S-12` §15 & §三 row 6).
 * Resolves `cc-asset://<blake3>` (Desktop) or decrypted `asset_blobs` URL (iOS) with retry fallback.
 */
export function AssetPreviewLightbox({
  open,
  hostId,
  hostAlias,
  bridge,
  target,
  onClose,
}: AssetPreviewLightboxProps) {
  const [url, setUrl] = useState<string>('');
  const [loading, setLoading] = useState(false);
  const [failed, setFailed] = useState(false);
  const requestIdRef = useRef(0);

  const loadAsset = useCallback(
    (forceResolve = false) => {
      if (!target) return;
      const reqId = ++requestIdRef.current;
      if (!forceResolve && target.initialUrl) {
        setUrl(target.initialUrl);
        setFailed(false);
        setLoading(false);
        return;
      }
      setLoading(true);
      setFailed(false);
      void bridge
        .resolveAssetUrl(hostId, target.blake3Hex)
        .then((resolved) => {
          if (requestIdRef.current !== reqId) return;
          if (!resolved) {
            setUrl('');
            setFailed(true);
          } else {
            setUrl(resolved);
            setFailed(false);
          }
        })
        .catch(() => {
          if (requestIdRef.current !== reqId) return;
          setUrl('');
          setFailed(true);
        })
        .finally(() => {
          if (requestIdRef.current === reqId) {
            setLoading(false);
          }
        });
    },
    [bridge, hostId, target],
  );

  useEffect(() => {
    if (!open || !target) {
      requestIdRef.current += 1;
      setUrl('');
      setLoading(false);
      setFailed(false);
      return;
    }
    loadAsset(false);
    return () => {
      requestIdRef.current += 1;
    };
  }, [open, target, loadAsset]);

  return (
    <ResponsiveOverlay
      open={open && target !== null}
      onClose={onClose}
      title={target ? `图片附件预览 · ${target.label}` : '图片附件预览'}
      altitude="overlay"
      desktopVariant="modal"
      desktopSize="wide"
      data-testid="asset-preview-lightbox"
    >
      <div className="cc-asset-lightbox-body">
        {target ? (
          <div className="cc-asset-lightbox-meta cc-mono" translate="no">
            {`BLAKE3: ${target.blake3Hex.slice(0, 16)}…`}
          </div>
        ) : null}
        <div className="cc-asset-lightbox-stage">
          {loading ? (
            <Skeleton rows={3} rowHeight={64} label="正在加载原图预览…" />
          ) : failed || !url ? (
            <ErrorBanner
              summary="图片附件加载失败，请重试读取缓存"
              hostLabel={hostAlias}
              recoveryLabel="重新加载"
              onRecover={() => loadAsset(true)}
              data-testid="asset-lightbox-error"
            />
          ) : (
            <img
              src={url}
              alt={target?.label ?? '附件图片预览'}
              className="cc-asset-lightbox-img"
              data-testid="asset-lightbox-image"
              onError={() => setFailed(true)}
            />
          )}
        </div>
        <div className="cc-asset-lightbox-footer">
          <Button variant="secondary" size="sm" onClick={onClose} data-testid="asset-lightbox-close-btn">
            关闭预览
          </Button>
        </div>
      </div>
    </ResponsiveOverlay>
  );
}
