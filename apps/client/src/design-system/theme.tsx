import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react';

export type ThemeMode = 'dark' | 'light';
export type ThemePreference = 'system' | 'dark' | 'light';
export type ExternalIdeKind = 'zed' | 'cursor' | 'vscode';

interface ThemeContextValue {
  theme: ThemeMode;
  setTheme: (next: ThemeMode) => void;
  toggleTheme: () => void;
  themePreference: ThemePreference;
  setThemePreference: (next: ThemePreference) => void;
  codeLigatures: boolean;
  setCodeLigatures: (enabled: boolean) => void;
  externalIde: ExternalIdeKind;
  setExternalIde: (next: ExternalIdeKind) => void;
  preferenceNotice: string | null;
  clearPreferenceNotice: () => void;
}

const STORAGE_KEY = 'cc-agent-theme';
const PREF_STORAGE_KEY = 'cc-agent-theme-pref';
const LIGATURES_STORAGE_KEY = 'cc-agent-code-ligatures';
const EXTERNAL_IDE_STORAGE_KEY = 'cc-agent-external-ide';
const STORAGE_FAILURE_NOTICE = '本地偏好保存失败（浏览器存储受限），已恢复原设置';

const ThemeContext = createContext<ThemeContextValue | null>(null);

function detectSystemTheme(): ThemeMode {
  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    if (window.matchMedia('(prefers-color-scheme: light)').matches) {
      return 'light';
    }
  }
  return 'dark';
}

function resolveThemeColor(theme: ThemeMode): string {
  const root = document.documentElement;
  const token = theme === 'light' ? '--theme-color-light' : '--theme-color-dark';
  const computed = getComputedStyle(root).getPropertyValue(token).trim();
  if (computed) return computed;
  return theme === 'light' ? '#f7f8fa' : '#090a0c';
}

function applyThemeDomOnly(theme: ThemeMode): void {
  const root = document.documentElement;
  root.dataset.theme = theme;
  root.style.colorScheme = theme;
  const meta = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]');
  if (meta) {
    meta.setAttribute('content', resolveThemeColor(theme));
  }
}

function persistThemePreference(theme: ThemeMode, preference: ThemePreference): boolean {
  try {
    localStorage.setItem(STORAGE_KEY, theme);
    localStorage.setItem(PREF_STORAGE_KEY, preference);
    return true;
  } catch {
    return false;
  }
}

function persistStorageItem(key: string, value: string): boolean {
  try {
    localStorage.setItem(key, value);
    return true;
  } catch {
    return false;
  }
}

function readInitialPreference(initialTheme?: ThemeMode): ThemePreference {
  if (initialTheme) return initialTheme;
  if (typeof document !== 'undefined') {
    const attr = document.documentElement.dataset.theme;
    if (attr === 'light' || attr === 'dark') {
      try {
        const savedPref = localStorage.getItem(PREF_STORAGE_KEY);
        if (savedPref === 'system' || savedPref === 'dark' || savedPref === 'light') {
          return savedPref;
        }
      } catch {
        // Ignore storage read restrictions
      }
      return attr;
    }
  }
  try {
    const savedPref = localStorage.getItem(PREF_STORAGE_KEY);
    if (savedPref === 'system' || savedPref === 'dark' || savedPref === 'light') {
      return savedPref;
    }
    const saved = localStorage.getItem(STORAGE_KEY);
    if (saved === 'light' || saved === 'dark') return saved;
  } catch {
    // Ignore storage read restrictions
  }
  return 'dark';
}

function readInitialLigatures(): boolean {
  try {
    const saved = localStorage.getItem(LIGATURES_STORAGE_KEY);
    if (saved === 'on') return true;
    if (saved === 'off') return false;
  } catch {
    // Ignore storage read restrictions
  }
  // D2-11 §3.1: default font-variant-ligatures is none (opt-in ON in settings)
  return false;
}

function readInitialExternalIde(): ExternalIdeKind {
  try {
    const saved = localStorage.getItem(EXTERNAL_IDE_STORAGE_KEY);
    if (saved === 'zed' || saved === 'cursor' || saved === 'vscode') {
      return saved;
    }
  } catch {
    // Ignore storage read restrictions
  }
  return 'zed';
}

export function ThemeProvider({
  children,
  initialTheme,
}: {
  children: ReactNode;
  initialTheme?: ThemeMode;
}) {
  const [themePreference, setThemePrefState] = useState<ThemePreference>(() =>
    readInitialPreference(initialTheme),
  );
  const [systemTheme, setSystemTheme] = useState<ThemeMode>(detectSystemTheme);
  const [codeLigatures, setCodeLigaturesState] = useState<boolean>(readInitialLigatures);
  const [externalIde, setExternalIdeState] = useState<ExternalIdeKind>(readInitialExternalIde);
  const [preferenceNotice, setPreferenceNotice] = useState<string | null>(null);

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia('(prefers-color-scheme: light)');
    const onChange = () => setSystemTheme(mq.matches ? 'light' : 'dark');
    onChange();
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, []);

  const theme: ThemeMode = themePreference === 'system' ? systemTheme : themePreference;

  useLayoutEffect(() => {
    applyThemeDomOnly(theme);
  }, [theme]);

  useEffect(() => {
    if (typeof document !== 'undefined') {
      document.documentElement.dataset.codeLigatures = codeLigatures ? 'on' : 'off';
    }
  }, [codeLigatures]);

  const clearPreferenceNotice = useCallback(() => {
    setPreferenceNotice(null);
  }, []);

  const setThemePreference = useCallback(
    (next: ThemePreference) => {
      const nextEffective: ThemeMode = next === 'system' ? systemTheme : next;
      if (!persistThemePreference(nextEffective, next)) {
        setPreferenceNotice(STORAGE_FAILURE_NOTICE);
        return;
      }
      setPreferenceNotice(null);
      setThemePrefState(next);
    },
    [systemTheme],
  );

  const setTheme = useCallback(
    (next: ThemeMode) => {
      setThemePreference(next);
    },
    [setThemePreference],
  );

  const toggleTheme = useCallback(() => {
    const effective = themePreference === 'system' ? detectSystemTheme() : themePreference;
    const next: ThemeMode = effective === 'dark' ? 'light' : 'dark';
    setThemePreference(next);
  }, [themePreference, setThemePreference]);

  const setCodeLigatures = useCallback((enabled: boolean) => {
    if (!persistStorageItem(LIGATURES_STORAGE_KEY, enabled ? 'on' : 'off')) {
      setPreferenceNotice(STORAGE_FAILURE_NOTICE);
      return;
    }
    setPreferenceNotice(null);
    setCodeLigaturesState(enabled);
  }, []);

  const setExternalIde = useCallback((next: ExternalIdeKind) => {
    if (!persistStorageItem(EXTERNAL_IDE_STORAGE_KEY, next)) {
      setPreferenceNotice(STORAGE_FAILURE_NOTICE);
      return;
    }
    setPreferenceNotice(null);
    setExternalIdeState(next);
  }, []);

  const value = useMemo(
    () => ({
      theme,
      setTheme,
      toggleTheme,
      themePreference,
      setThemePreference,
      codeLigatures,
      setCodeLigatures,
      externalIde,
      setExternalIde,
      preferenceNotice,
      clearPreferenceNotice,
    }),
    [
      theme,
      setTheme,
      toggleTheme,
      themePreference,
      setThemePreference,
      codeLigatures,
      setCodeLigatures,
      externalIde,
      setExternalIde,
      preferenceNotice,
      clearPreferenceNotice,
    ],
  );

  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
}

export function useTheme(): ThemeContextValue {
  const ctx = useContext(ThemeContext);
  if (!ctx) {
    throw new Error('useTheme must be used inside <ThemeProvider>');
  }
  return ctx;
}
