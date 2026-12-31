import { create } from "zustand";
import { getSettings, getTheme, onEvent } from "../lib/backend";

type Theme = "light" | "dark";
export type ThemeMode = "system" | "light" | "dark";

type UiState = {
    theme: Theme;
    mode: ThemeMode;
    initialized: boolean;
    fetchTheme: () => Promise<void>;
    initListener: () => () => void;
    setTheme: (m: ThemeMode) => Promise<void>;
};

function applyTheme(theme: Theme) {
    document.documentElement.classList.toggle("dark", theme === "dark");
}

async function resolveTheme(mode: ThemeMode, fallback: Theme): Promise<Theme> {
    if (mode !== "system") return mode;
    try {
        return (await getTheme()) ?? fallback;
    } catch {
        return fallback;
    }
}

export const useUiStore = create<UiState>((set, get) => ({
    theme: "light",
    mode: "system",
    initialized: false,

    fetchTheme: async () => {
        if (get().initialized) return;
        const sys = (await getTheme()) ?? "light";
        let mode: ThemeMode = "system";
        try {
            const st = await getSettings();
            const raw = st?.theme;
            if (raw === "system" || raw === "light" || raw === "dark") mode = raw;
        } catch { /* keep system default when settings are unavailable */ }
        const theme = await resolveTheme(mode, sys);
        set({ theme, mode, initialized: true });
        applyTheme(theme);
    },
    initListener: () => {
        const unsubs = [
            onEvent<{ theme: Theme }>("app:themeChanged", (event) => {
                const sys = event?.data?.theme;
                if (!sys) return;
                const mode = get().mode;
                const theme: Theme = mode === "system" ? sys : mode;
                set({ theme });
                applyTheme(theme);
            }),
            onEvent<{ settings: { theme?: string } }>("app:settings-changed", (event) => {
                const raw = event?.data?.settings?.theme;
                if (raw !== "system" && raw !== "light" && raw !== "dark") return;
                const m: ThemeMode = raw;
                void resolveTheme(m, get().theme).then((theme) => {
                    set({ mode: m, theme });
                    applyTheme(theme);
                });
            }),
        ];
        return () => {
            for (const unsub of unsubs) unsub();
        };
    },
    setTheme: async (m) => {
        const theme = await resolveTheme(m, get().theme);
        set({ mode: m, theme });
        applyTheme(theme);
    },
}));
