import { Outlet } from "react-router-dom";
import { SidebarProvider } from "@wareon/sidebar";
import AppSidebar from "@layouts/Sidebar";
import { useUiStore } from "@stores/ui";
import { useEffect, useState, type MouseEvent } from "react";
import { X, Minus } from "lucide-react";
import { beginWindowDrag, hideWindow, quitApp } from "../lib/backend";

export default function App() {
    const { fetchTheme, initListener } = useUiStore();
    const [dragging, setDragging] = useState(false);

    useEffect(() => {
        void fetchTheme();
        const unsub = initListener();
        return () => unsub();
    }, [fetchTheme, initListener]);

    // Eased window drag: Rust moves the window toward the cursor and resolves
    // once the window has settled after release, so the lift effect stays on
    // for the whole drag.
    const handleDragStart = async (event: MouseEvent<HTMLDivElement>) => {
        if (event.button !== 0) return;
        event.preventDefault();
        event.stopPropagation();
        setDragging(true);
        try {
            await beginWindowDrag();
        } catch (error) {
            console.error("window drag failed:", error);
        } finally {
            setDragging(false);
        }
    };

    return (
        <SidebarProvider
            className={`bg-background rounded-2xl transition-transform duration-200 ease-out ${
                dragging ? "scale-[0.985]" : "scale-100"
            }`}
        >
            <AppSidebar />
            <main className="flex min-w-0 flex-1 flex-col overflow-hidden bg-background">
                <header className="flex h-16.5 max-h-16.25! shrink-0 items-center justify-end gap-1 border-b border-window-b bg-background px-3">
                    <div
                        onMouseDown={(event) => void handleDragStart(event)}
                        className="min-w-0 flex-1 self-stretch cursor-grab active:cursor-grabbing"
                    />
                    <button
                        onClick={() => void hideWindow()}
                        className="win-btn win-btn--min"
                    >
                        <Minus className="size-4.5" />
                    </button>
                    <button onClick={() => void quitApp()} className="win-btn win-btn--close">
                        <X className="size-4.5" />
                    </button>
                </header>
                <Outlet />
            </main>
        </SidebarProvider>
    );
}
