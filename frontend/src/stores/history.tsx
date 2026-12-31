import { create } from "zustand";
import {
    deleteHistoryImage,
    listHistory,
    readHistoryImage,
    readHistoryThumb,
    reCopyHistoryImage,
    type HistoryItem,
} from "../lib/backend";

type HistoryState = {
    items: HistoryItem[] | null;
    thumbs: Record<string, string>;
    loading: boolean;
    fetchHistory: () => Promise<void>;
    fetchThumb: (item: HistoryItem) => Promise<void>;
    copyItem: (path: string) => Promise<void>;
    removeItem: (path: string) => Promise<void>;
    clearAll: () => Promise<void>;
    openImage: (path: string) => Promise<string>;
};

export const useHistoryStore = create<HistoryState>((set, get) => ({
    items: null,
    thumbs: {},
    loading: false,

    fetchHistory: async () => {
        set({ loading: true });
        try {
            const items = (await listHistory()) ?? [];
            set({ items, loading: false });
            for (const it of items.slice(0, 60)) void get().fetchThumb(it);
        } catch (e) {
            console.error("ListHistory failed:", e);
            set({ loading: false });
        }
    },

    fetchThumb: async (item) => {
        const { thumbs } = get();
        if (thumbs[item.path]) return;
        try {
            const url = await readHistoryThumb(item.path);
            set((s) => ({ thumbs: { ...s.thumbs, [item.path]: url } }));
        } catch (e) {
            console.error("ReadHistoryThumb failed:", e);
        }
    },

    copyItem: async (path) => {
        await reCopyHistoryImage(path);
    },

    removeItem: async (path) => {
        await deleteHistoryImage(path);
        set((s) => ({
            items: (s.items ?? []).filter((i) => i.path !== path),
            thumbs: Object.fromEntries(Object.entries(s.thumbs).filter(([k]) => k !== path)),
        }));
    },

    clearAll: async () => {
        const { items } = get();
        if (!items?.length) return;
        await Promise.all(items.map((i) => deleteHistoryImage(i.path).catch(() => {})));
        set({ items: [], thumbs: {} });
    },

    openImage: async (path) => readHistoryImage(path),
}));
