import { EmptyState, QuietContactFooter } from '../../design-system';
import './HomeEmptyView.css';

// Q1 Zero-Prod-Leak Gate: dead-code-eliminated in production builds so "打开原语实验室" compiles to 0 bytes.
const LAB_ENABLED = import.meta.env.DEV || import.meta.env.VITE_CC_LAB === '1';

export interface HomeEmptyViewProps {
  onOpenLab?: () => void;
}

export function HomeEmptyView({ onOpenLab }: HomeEmptyViewProps) {
  return (
    <div className="cc-home-shell" data-testid="home-empty-shell">
      <main className="cc-home-main">
        {LAB_ENABLED && onOpenLab ? (
          <EmptyState
            title="尚未配对宿主机"
            description="连接一台运行 cc-daemon 的 Mac 或 Win11 宿主机即可开始编排。"
            actionLabel="打开原语实验室"
            onAction={onOpenLab}
            data-testid="home-empty-state"
          />
        ) : (
          <EmptyState
            title="尚未配对宿主机"
            description="连接一台运行 cc-daemon 的 Mac 或 Win11 宿主机即可开始编排。"
            data-testid="home-empty-state"
          />
        )}
      </main>
      <QuietContactFooter />
    </div>
  );
}
