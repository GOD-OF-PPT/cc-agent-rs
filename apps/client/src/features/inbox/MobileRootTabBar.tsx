import { Badge, Button } from '../../design-system';
import './Inbox.css';

export type MobileRootTab = 'inbox' | 'sessions';

export interface MobileRootTabBarProps {
  activeTab: MobileRootTab;
  unmutedInboxCount: number;
  onSelectTab: (tab: MobileRootTab) => void;
}

/**
 * iOS PWA bottom thumb navigation bar (`56px + env(safe-area-inset-bottom)`, `S-29` §4.1).
 * Strictly exposes ONLY closed-loop `S-29` root destinations: ① `收件箱` and ② `会话`
 * (Zero-Stub `CS-02`: 0 `S-30` Kanban/Quota tabs).
 */
export function MobileRootTabBar({
  activeTab,
  unmutedInboxCount,
  onSelectTab,
}: MobileRootTabBarProps) {
  return (
    <nav
      className="cc-mobile-root-tabbar"
      role="tablist"
      aria-label="移动端主导航"
      data-testid="mobile-root-tabbar"
    >
      <Button
        variant={activeTab === 'inbox' ? 'secondary' : 'ghost'}
        size="md"
        role="tab"
        aria-selected={activeTab === 'inbox'}
        className={`cc-mobile-root-tab${activeTab === 'inbox' ? ' cc-mobile-root-tab--active' : ''}`}
        onClick={() => onSelectTab('inbox')}
        data-testid="mobile-root-tab-inbox"
      >
        <span className="cc-mobile-root-tab-inner">
          <span>收件箱</span>
          {unmutedInboxCount > 0 ? (
            <Badge tone="danger" numeric data-testid="mobile-root-tab-inbox-badge">
              {unmutedInboxCount}
            </Badge>
          ) : null}
        </span>
      </Button>
      <Button
        variant={activeTab === 'sessions' ? 'secondary' : 'ghost'}
        size="md"
        role="tab"
        aria-selected={activeTab === 'sessions'}
        className={`cc-mobile-root-tab${activeTab === 'sessions' ? ' cc-mobile-root-tab--active' : ''}`}
        onClick={() => onSelectTab('sessions')}
        data-testid="mobile-root-tab-sessions"
      >
        <span className="cc-mobile-root-tab-inner">
          <span>会话</span>
        </span>
      </Button>
    </nav>
  );
}
