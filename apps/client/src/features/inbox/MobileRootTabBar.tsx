import { Badge, Button } from '../../design-system';
import './Inbox.css';

export type MobileRootTab = 'inbox' | 'sessions' | 'kanban' | 'quota';

export interface MobileRootTabBarProps {
  activeTab: MobileRootTab;
  unmutedInboxCount: number;
  onSelectTab: (tab: MobileRootTab) => void;
}

/**
 * iOS PWA bottom thumb navigation bar (`56px + env(safe-area-inset-bottom)`, `S-30` §4.1, Board 05A).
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
        variant="ghost"
        size="md"
        role="tab"
        aria-selected={activeTab === 'inbox'}
        className={`cc-mobile-root-tab${activeTab === 'inbox' ? ' cc-mobile-root-tab--active' : ''}`}
        onClick={() => onSelectTab('inbox')}
        data-testid="mobile-root-tab-inbox"
      >
        <span className="cc-mobile-root-tab-inner">
          <span className="cc-mobile-root-tab-icon-wrap">
            <svg width="18" height="18" viewBox="0 0 18 18" fill="none" aria-hidden="true">
              <path
                d="M2.75 10.25L4.5 4.25H13.5L15.25 10.25V13.75C15.25 14.3 14.8 14.75 14.25 14.75H3.75C3.2 14.75 2.75 14.3 2.75 13.75V10.25Z"
                stroke="currentColor"
                strokeWidth="1.4"
                strokeLinejoin="round"
              />
              <path
                d="M2.75 10.25H6.25L7.35 12H10.65L11.75 10.25H15.25"
                stroke="currentColor"
                strokeWidth="1.4"
                strokeLinejoin="round"
              />
            </svg>
            {unmutedInboxCount > 0 ? (
              <Badge
                tone="danger"
                numeric
                className="cc-mobile-root-tab-badge"
                data-testid="mobile-root-tab-inbox-badge"
              >
                {unmutedInboxCount}
              </Badge>
            ) : null}
          </span>
          <span className="cc-mobile-root-tab-label">收件箱</span>
        </span>
      </Button>
      <Button
        variant="ghost"
        size="md"
        role="tab"
        aria-selected={activeTab === 'sessions'}
        className={`cc-mobile-root-tab${activeTab === 'sessions' ? ' cc-mobile-root-tab--active' : ''}`}
        onClick={() => onSelectTab('sessions')}
        data-testid="mobile-root-tab-sessions"
      >
        <span className="cc-mobile-root-tab-inner">
          <span className="cc-mobile-root-tab-icon-wrap">
            <svg width="18" height="18" viewBox="0 0 18 18" fill="none" aria-hidden="true">
              <path
                d="M3.25 4.5C3.25 3.81 3.81 3.25 4.5 3.25H13.5C14.19 3.25 14.75 3.81 14.75 4.5V11.25C14.75 11.94 14.19 12.5 13.5 12.5H7.25L4 15V12.5H4.5C3.81 12.5 3.25 11.94 3.25 11.25V4.5Z"
                stroke="currentColor"
                strokeWidth="1.4"
                strokeLinejoin="round"
              />
            </svg>
          </span>
          <span className="cc-mobile-root-tab-label">会话</span>
        </span>
      </Button>
      <Button
        variant="ghost"
        size="md"
        role="tab"
        aria-selected={activeTab === 'kanban'}
        aria-label="看板与主机"
        className={`cc-mobile-root-tab${activeTab === 'kanban' ? ' cc-mobile-root-tab--active' : ''}`}
        onClick={() => onSelectTab('kanban')}
        data-testid="mobile-root-tab-kanban"
      >
        <span className="cc-mobile-root-tab-inner">
          <span className="cc-mobile-root-tab-icon-wrap">
            <svg width="18" height="18" viewBox="0 0 18 18" fill="none" aria-hidden="true">
              <rect x="2.75" y="3.25" width="3.25" height="11.5" rx="0.9" stroke="currentColor" strokeWidth="1.4" />
              <rect x="7.38" y="3.25" width="3.25" height="8" rx="0.9" stroke="currentColor" strokeWidth="1.4" />
              <rect x="12" y="3.25" width="3.25" height="10" rx="0.9" stroke="currentColor" strokeWidth="1.4" />
            </svg>
          </span>
          <span className="cc-mobile-root-tab-label">看板与主机</span>
        </span>
      </Button>
      <Button
        variant="ghost"
        size="md"
        role="tab"
        aria-selected={activeTab === 'quota'}
        aria-label="额度与设置"
        className={`cc-mobile-root-tab${activeTab === 'quota' ? ' cc-mobile-root-tab--active' : ''}`}
        onClick={() => onSelectTab('quota')}
        data-testid="mobile-root-tab-quota"
      >
        <span className="cc-mobile-root-tab-inner">
          <span className="cc-mobile-root-tab-icon-wrap">
            <svg width="18" height="18" viewBox="0 0 18 18" fill="none" aria-hidden="true">
              <circle cx="9" cy="9" r="6" stroke="currentColor" strokeWidth="1.4" />
              <path
                d="M9 5.5V9L11.5 10.5"
                stroke="currentColor"
                strokeWidth="1.4"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
            </svg>
          </span>
          <span className="cc-mobile-root-tab-label">额度与设置</span>
        </span>
      </Button>
    </nav>
  );
}
