import { Badge, Button } from '../../design-system';
import './Inbox.css';

export type MobileRootTab = 'inbox' | 'sessions' | 'kanban' | 'quota';

export interface MobileRootTabBarProps {
  activeTab: MobileRootTab;
  unmutedInboxCount: number;
  onSelectTab: (tab: MobileRootTab) => void;
}

/**
 * iOS PWA bottom thumb navigation bar (`56px + env(safe-area-inset-bottom)`, `S-30` §4.1).
 * Unlocks all 4 closed-loop `M4` root destinations:
 * ① `收件箱` | ② `会话` | ③ `看板与主机` | ④ `额度与设置` (`>= 44×44px` targets on `390px`).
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
      <Button
        variant={activeTab === 'kanban' ? 'secondary' : 'ghost'}
        size="md"
        role="tab"
        aria-selected={activeTab === 'kanban'}
        aria-label="看板与主机"
        className={`cc-mobile-root-tab${activeTab === 'kanban' ? ' cc-mobile-root-tab--active' : ''}`}
        onClick={() => onSelectTab('kanban')}
        data-testid="mobile-root-tab-kanban"
      >
        <span className="cc-mobile-root-tab-inner">
          <span>看板与主机</span>
        </span>
      </Button>
      <Button
        variant={activeTab === 'quota' ? 'secondary' : 'ghost'}
        size="md"
        role="tab"
        aria-selected={activeTab === 'quota'}
        aria-label="额度与设置"
        className={`cc-mobile-root-tab${activeTab === 'quota' ? ' cc-mobile-root-tab--active' : ''}`}
        onClick={() => onSelectTab('quota')}
        data-testid="mobile-root-tab-quota"
      >
        <span className="cc-mobile-root-tab-inner">
          <span>额度与设置</span>
        </span>
      </Button>
    </nav>
  );
}
