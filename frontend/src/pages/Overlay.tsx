import React, { useState, useEffect, useRef, useCallback } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { Events } from "@wailsio/runtime";
import { Copy, X, Download, RotateCcw, Move, Crop, Pencil, ArrowUpRight, Square, Circle, Undo2, Eraser, ListOrdered } from "lucide-react";
import { CloseOverlay, ExtractRegion, ExtractRegionToFile, GetLastCaptureDataURL, GetLastCapturePNG, GetSettings, CopyAnnotatedPNG, SaveAnnotatedPNG } from "@wails/wareon/services/screenshotservice";
import { normalizeRect, clampRectToViewport, calculateResizedRect, ResizeHandleType, RectBox } from "../utils/canvasMath";
import { Annotation, DrawTool, DRAW_COLORS, TOOL_SIZE, AnnotationSvg, StrokesLayer, drawAnnotation, drawAnnotationBadge } from "../utils/annotations";

const MIN_SELECTION = 20;

interface OverlayKeys {
    copy: string;
    save: string;
    cancel: string;
    reselect: string;
}

const DEFAULT_KEYS: OverlayKeys = { copy: "Ctrl+C", save: "Ctrl+S", cancel: "Escape", reselect: "Ctrl+R" };

const KEY_ALIAS: Record<string, string> = {
    prtsc: "printscreen", esc: "escape", return: "enter",
    del: "delete", ins: "insert", pgup: "pageup", pgdn: "pagedown",
};

const canonKey = (k: string) => {
    const t = k.trim().toLowerCase();
    return KEY_ALIAS[t] ?? t;
};

function comboMatches(e: KeyboardEvent, combo: string): boolean {
    const parts = combo.split("+").map((s) => s.trim()).filter(Boolean);
    if (parts.length === 0) return false;
    const key = canonKey(parts.pop()!);
    const has = (names: string[]) => parts.some((p) => names.includes(p.toLowerCase()));
    if (
        e.ctrlKey !== has(["ctrl", "control"]) ||
        e.altKey !== has(["alt"]) ||
        e.shiftKey !== has(["shift"]) ||
        e.metaKey !== has(["win", "windows", "super", "meta"])
    ) {
        return false;
    }
    return canonKey(e.key === " " ? "Space" : e.key) === key;
}

interface ToastConfig {
    message: string;
    duration: number;
}

interface ChromeBodyProps {
    tool: DrawTool | null;
    drawColor: string;
    strokeCount: number;
    keys: OverlayKeys;
    t: TFunction;
    onCopy: () => void;
    onDownload: () => void;
    onReselect: (e: React.MouseEvent) => void;
    onClose: () => void;
    onTool: (id: DrawTool) => void;
    onColor: (c: string) => void;
    onUndo: () => void;
    onClear: () => void;
}

const ChromeBody = React.memo(function ChromeBody({
    tool,
    drawColor,
    strokeCount,
    keys,
    t,
    onCopy,
    onDownload,
    onReselect,
    onClose,
    onTool,
    onColor,
    onUndo,
    onClear,
}: ChromeBodyProps) {
    return (
        <>
            {([
                { id: "pen", Icon: Pencil, label: t("overlay.toolPen") },
                { id: "arrow", Icon: ArrowUpRight, label: t("overlay.toolArrow") },
                { id: "rect", Icon: Square, label: t("overlay.toolRect") },
                { id: "ellipse", Icon: Circle, label: t("overlay.toolEllipse") },
                { id: "pin", Icon: ListOrdered, label: t("overlay.toolPin") },
            ] as { id: DrawTool; Icon: any; label: string }[]).map(({ id, Icon, label }) => (
                <button
                    key={id}
                    onClick={() => onTool(id)}
                    className={`flex items-center justify-center w-7 h-7 rounded-lg border transition-all cursor-pointer active:scale-95 ${
                        tool === id
                            ? "bg-[#ff4f00]/20 border-[#ff4f00]/60 text-[#ff4f00] shadow-[0_0_12px_rgba(255,79,0,0.25)]"
                            : "bg-white/[0.04] border-white/8 text-neutral-400 hover:text-neutral-200 hover:bg-white/[0.09]"
                    }`}
                    title={label}
                >
                    <Icon className="w-3.5 h-3.5" />
                </button>
            ))}

            <div className="w-px h-5 bg-white/10 mx-0.5" />

            {DRAW_COLORS.map((c) => (
                <button
                    key={c}
                    onClick={() => onColor(c)}
                    className={`w-3.5 h-3.5 rounded-full border transition-all cursor-pointer active:scale-90 ${
                        drawColor === c ? "border-white scale-110 shadow-[0_0_6px_rgba(255,255,255,0.4)]" : "border-white/20 hover:scale-110"
                    }`}
                    style={{ backgroundColor: c }}
                    title={c}
                />
            ))}

            <div className="w-px h-5 bg-white/10 mx-0.5" />

            <button
                onClick={onUndo}
                disabled={strokeCount === 0}
                className="flex items-center justify-center w-7 h-7 rounded-lg bg-white/[0.04] border border-white/8 text-neutral-400 hover:text-neutral-200 hover:bg-white/[0.09] transition-all cursor-pointer active:scale-95 disabled:opacity-30 disabled:cursor-not-allowed"
                title={t("overlay.undoDraw")}
            >
                <Undo2 className="w-3.5 h-3.5" />
            </button>
            <button
                onClick={onClear}
                disabled={strokeCount === 0}
                className="flex items-center justify-center w-7 h-7 rounded-lg bg-white/[0.04] border border-white/8 text-neutral-400 hover:text-rose-300 hover:bg-rose-500/15 transition-all cursor-pointer active:scale-95 disabled:opacity-30 disabled:cursor-not-allowed"
                title={t("overlay.clearDraw")}
            >
                <Eraser className="w-3.5 h-3.5" />
            </button>

            <div className="w-px h-5 bg-white/10 mx-0.5" />

            <button
                onClick={onCopy}
                className="flex items-center gap-1.5 px-3.5 py-1.5 rounded-xl bg-gradient-to-r from-[#ff4f00] via-[#ff5f1a] to-[#ff3d00] hover:brightness-110 active:scale-[0.98] text-white text-xs font-semibold transition-all shadow-[0_4px_16px_rgba(255,79,0,0.4),inset_0_1px_1px_rgba(255,255,255,0.3)] cursor-pointer"
                title={t("overlay.copyTitle", { key: keys.copy })}
            >
                <Copy className="w-3.5 h-3.5" />
                <span>{t("overlay.copy")}</span>
            </button>

            <button
                onClick={onDownload}
                className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl bg-white/[0.04] hover:bg-white/[0.09] border border-white/8 hover:border-white/15 text-neutral-300 hover:text-white text-xs font-medium transition-all cursor-pointer active:scale-[0.98]"
                title={t("overlay.downloadTitle")}
            >
                <Download className="w-3.5 h-3.5 text-neutral-400" />
                <span className="hidden sm:inline">{t("overlay.download")}</span>
            </button>

            <button
                onClick={onReselect}
                className="flex items-center gap-1 px-2.5 py-1.5 rounded-xl bg-white/[0.04] hover:bg-white/[0.09] border border-white/8 text-neutral-400 hover:text-neutral-200 text-xs font-medium transition-all cursor-pointer"
                title={t("overlay.reselectTitle", { key: keys.reselect })}
            >
                <RotateCcw className="w-3.5 h-3.5" />
                <span className="hidden sm:inline">{t("overlay.reselect")}</span>
            </button>

            <button
                onClick={onClose}
                className="flex items-center gap-1 p-1.5 px-2 rounded-xl bg-white/[0.04] hover:bg-rose-500/20 hover:text-rose-300 border border-white/8 hover:border-rose-500/30 text-neutral-400 transition-all cursor-pointer"
                title={t("overlay.cancelTitle", { key: keys.cancel })}
            >
                <X className="w-3.5 h-3.5" />
            </button>
        </>
    );
});

interface SelectionChromeProps {
    rect: RectBox;
    isDrawing: boolean;
    tool: DrawTool | null;
    drawColor: string;
    strokeCount: number;
    keys: OverlayKeys;
    t: TFunction;
    onCopy: () => void;
    onDownload: () => void;
    onReselect: (e: React.MouseEvent) => void;
    onClose: () => void;
    onTool: (id: DrawTool) => void;
    onColor: (c: string) => void;
    onUndo: () => void;
    onClear: () => void;
}

const SelectionChrome = React.memo(function SelectionChrome({
    rect,
    isDrawing,
    tool,
    drawColor,
    strokeCount,
    keys,
    t,
    onCopy,
    onDownload,
    onReselect,
    onClose,
    onTool,
    onColor,
    onUndo,
    onClear,
}: SelectionChromeProps) {
    const BADGE_H = 36,
        TOOLBAR_H = 52,
        GAP = 24,
        GAP2 = 6,
        MARGIN = 8;
    const innerW = window.innerWidth,
        innerH = window.innerHeight;
    const boxBottom = rect.y + rect.height;
    const isFullish = rect.width >= innerW - 4 && rect.height >= innerH - 4;

    const badgeBelowY = boxBottom + GAP;
    const toolbarBelowY = badgeBelowY + BADGE_H + GAP2;
    const belowOK = !isFullish && toolbarBelowY + TOOLBAR_H <= innerH - MARGIN;

    const badgeAboveY = rect.y - GAP2 - BADGE_H;
    const toolbarAboveY = badgeAboveY - GAP2 - TOOLBAR_H;
    const aboveOK = toolbarAboveY >= MARGIN;

    let toolbarY: number;
    let badgeY: number;
    if (isFullish) {
        toolbarY = innerH - MARGIN - TOOLBAR_H;
        badgeY = toolbarY - GAP2 - BADGE_H;
    } else if (belowOK) {
        toolbarY = toolbarBelowY;
        badgeY = badgeBelowY;
    } else if (aboveOK) {
        toolbarY = toolbarAboveY;
        badgeY = badgeAboveY;
    } else {
        toolbarY = Math.max(MARGIN, rect.y + 12);
        badgeY = toolbarY + TOOLBAR_H + GAP2;
    }

    const TOOLBAR_W = 580;
    const clampX = (left: number, width: number) => Math.max(16, Math.min(left, innerW - width - 16));
    const toolbarX = clampX(rect.x + rect.width / 2 - TOOLBAR_W / 2, TOOLBAR_W);
    const badgeX = isFullish ? clampX(innerW / 2 - 110, 220) : clampX(rect.x, 220);

    return (
        <>
            <div
                className={`absolute px-2.5 py-1 rounded-xl bg-[#0e0e13]/90 border border-white/12 text-[11px] font-mono text-neutral-200 flex items-center gap-2 pointer-events-none z-40 whitespace-nowrap ${
                    isDrawing ? "" : "shadow-[0_8px_24px_rgba(0,0,0,0.7)]"
                }`}
                style={{
                    top: 0,
                    left: 0,
                    transform: `translate(${badgeX - rect.x}px, ${badgeY - rect.y}px)`,
                }}
            >
                <span className="w-1.5 h-1.5 rounded-full bg-[#ff4f00] shadow-[0_0_8px_#ff4f00]" />
                <span className="font-semibold text-white tracking-wide">
                    {Math.round(rect.width)} × {Math.round(rect.height)}
                    <span className="text-[10px] text-neutral-400 ml-0.5">px</span>
                </span>
            </div>

            {!isDrawing && (
                <div
                    onMouseDown={(e) => e.stopPropagation()}
                    className="absolute flex items-center gap-2 p-1.5 rounded-2xl bg-[#0e0e13]/95 border border-white/12 shadow-[0_20px_50px_rgba(0,0,0,0.85),0_0_1px_1px_rgba(255,255,255,0.06)] z-50 select-none whitespace-nowrap ring-1 ring-black/40"
                    style={{
                        top: 0,
                        left: 0,
                        transform: `translate(${toolbarX - rect.x}px, ${toolbarY - rect.y}px)`,
                    }}
                >
                    <ChromeBody
                        tool={tool}
                        drawColor={drawColor}
                        strokeCount={strokeCount}
                        keys={keys}
                        t={t}
                        onCopy={onCopy}
                        onDownload={onDownload}
                        onReselect={onReselect}
                        onClose={onClose}
                        onTool={onTool}
                        onColor={onColor}
                        onUndo={onUndo}
                        onClear={onClear}
                    />
                </div>
            )}
        </>
    );
});

const MousePosBadge = React.memo(function MousePosBadge({ t }: { t: TFunction }) {
    const [pos, setPos] = useState({ x: 0, y: 0 });
    useEffect(() => {
        let raf = 0;
        let latest = { x: 0, y: 0 };
        const onMove = (e: MouseEvent) => {
            latest = { x: e.clientX, y: e.clientY };
            if (raf) return;
            raf = window.requestAnimationFrame(() => {
                raf = 0;
                setPos(latest);
            });
        };
        window.addEventListener("mousemove", onMove, { passive: true });
        return () => {
            window.removeEventListener("mousemove", onMove);
            if (raf) window.cancelAnimationFrame(raf);
        };
    }, []);
    return (
        <div
            className="absolute pointer-events-none p-2 rounded-xl bg-[#141418] border border-[#ff4f00] shadow-2xl flex flex-col gap-1 text-[11px] font-mono text-neutral-200 z-50"
            style={{
                left: `${Math.max(16, Math.min(window.innerWidth - 180, pos.x + 20))}px`,
                top: `${Math.max(16, Math.min(window.innerHeight - 100, pos.y + 20))}px`,
            }}
        >
            <div className="flex items-center gap-1.5 font-bold text-[#ff4f00]">
                <Crop className="w-3.5 h-3.5" />
                <span>{t("overlay.selection")}</span>
            </div>
            <div>
                X: {pos.x}px · Y: {pos.y}px
            </div>
            <div className="text-[10px] text-neutral-400">{t("overlay.dragHint")}</div>
        </div>
    );
});

export default function Overlay() {
    const { t } = useTranslation();
    const [bg, setBg] = useState<string | null>(null);
    const [bgReady, setBgReady] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const [isDrawing, setIsDrawing] = useState(false);
    const [startPos, setStartPos] = useState<{ x: number; y: number } | null>(null);
    const [selectedRect, setSelectedRect] = useState<RectBox | null>(null);

    const [activeHandle, setActiveHandle] = useState<ResizeHandleType | null>(null);
    const [dragStartPoint, setDragStartPoint] = useState<{ x: number; y: number } | null>(null);
    const [rectBeforeDrag, setRectBeforeDrag] = useState<RectBox | null>(null);

    const [, setIsCopied] = useState(false);
    const [toast, setToast] = useState<ToastConfig | null>(null);
    const [keys, setKeys] = useState<OverlayKeys>(DEFAULT_KEYS);
    const [afterSelect, setAfterSelect] = useState<string>("manual");

    const [tool, setTool] = useState<DrawTool | null>(null);
    const [drawColor, setDrawColor] = useState(DRAW_COLORS[0]);
    const [strokes, setStrokes] = useState<Annotation[]>([]);
    const [currentStroke, setCurrentStroke] = useState<Annotation | null>(null);
    const currentStrokeRef = useRef<Annotation | null>(null);
    const strokeId = useRef(0);
    const strokesRef = useRef<Annotation[]>([]);

    const setStroke = useCallback((a: Annotation | null) => {
        currentStrokeRef.current = a;
        setCurrentStroke(a);
    }, []);

    useEffect(() => {
        strokesRef.current = strokes;
    }, [strokes]);

    const selectedRectRef = useRef<RectBox | null>(null);
    useEffect(() => {
        selectedRectRef.current = selectedRect;
    }, [selectedRect]);

    const latestPos = useRef({ x: 0, y: 0 });
    const rafPending = useRef(false);
    const rafId = useRef<number | null>(null);
    const pendingPositions = useRef<{ x: number; y: number }[]>([]);

    const readySent = useRef(false);
    const toastTimer = useRef<number | null>(null);

    const showToast = useCallback((message: string, duration = 2200) => {
        if (toastTimer.current) window.clearTimeout(toastTimer.current);
        setToast({ message, duration });
        toastTimer.current = window.setTimeout(() => {
            setToast(null);
            toastTimer.current = null;
        }, duration);
    }, []);

    const resetTransientState = useCallback(() => {
        if (rafId.current !== null) {
            window.cancelAnimationFrame(rafId.current);
            rafId.current = null;
        }
        rafPending.current = false;
        pendingPositions.current = [];
        selectedRectRef.current = null;
        setSelectedRect(null);
        setStartPos(null);
        setIsDrawing(false);
        setActiveHandle(null);
        setDragStartPoint(null);
        setRectBeforeDrag(null);
        setToast(null);
        setTool(null);
        setStrokes([]);
        setStroke(null);
    }, [setStroke]);

    const closeOverlay = useCallback(async () => {
        resetTransientState();
        await CloseOverlay();
    }, [resetTransientState]);

    const clearOverlay = useCallback(() => {
        resetTransientState();
        setBg(null);
        setBgReady(false);
    }, [resetTransientState]);

    const cssToPhysical = useCallback((v: number) => Math.round(v * (window.devicePixelRatio || 1)), []);

    const loadBackground = useCallback(async () => {
        try {
            resetTransientState();
            setBg(await GetLastCaptureDataURL());
            setError(null);
        } catch (e: any) {
            const msg = String(e?.message ?? e);
            if (!msg.includes("no capture in memory")) {
                console.error("GetLastCaptureDataURL failed:", e);
                setError(e?.message || "Arka plan yüklenemedi");
            }
        }
    }, [resetTransientState]);

    useEffect(() => {
        const root = document.documentElement;
        const body = document.body;
        const prevRootBg = root.style.background;
        const prevBodyBg = body.style.background;
        root.style.background = "transparent";
        body.style.background = "transparent";

        loadBackground();
        const off = Events.On("overlay:new-capture", () => loadBackground());
        const offClosed = Events.On("overlay:closed", () => clearOverlay());

        void GetSettings()
            .then((s) => {
                if (s) {
                    setKeys({
                        copy: s.overlayCopy || DEFAULT_KEYS.copy,
                        save: s.overlaySave || DEFAULT_KEYS.save,
                        cancel: s.overlayCancel || DEFAULT_KEYS.cancel,
                        reselect: s.overlayReselect || DEFAULT_KEYS.reselect,
                    });
                    setAfterSelect(s.afterSelect || "manual");
                }
            })
            .catch(() => {});
        const offSettings = Events.On("app:settings-changed", (ev: any) => {
            const st = ev?.data?.settings;
            if (st) {
                setKeys({
                    copy: st.overlayCopy || DEFAULT_KEYS.copy,
                    save: st.overlaySave || DEFAULT_KEYS.save,
                    cancel: st.overlayCancel || DEFAULT_KEYS.cancel,
                    reselect: st.overlayReselect || DEFAULT_KEYS.reselect,
                });
                setAfterSelect(st.afterSelect || "manual");
            }
        });

        return () => {
            if (typeof off === "function") off();
            if (typeof offClosed === "function") offClosed();
            if (typeof offSettings === "function") offSettings();
            if (toastTimer.current) window.clearTimeout(toastTimer.current);
            root.style.background = prevRootBg;
            body.style.background = prevBodyBg;
        };
    }, [loadBackground, clearOverlay]);

    const renderAnnotatedPNG = useCallback(async (rect: RectBox): Promise<string | null> => {
        const current = strokesRef.current;
        if (!bg || current.length === 0) return null;
        const scale = window.devicePixelRatio || 1;
        const canvas = document.createElement("canvas");
        canvas.width = Math.max(1, Math.round(rect.width * scale));
        canvas.height = Math.max(1, Math.round(rect.height * scale));
        const ctx = canvas.getContext("2d");
        if (!ctx) return null;
        const pngUrl = await GetLastCapturePNG();
        if (!pngUrl) return null;
        const img = new Image();
        await new Promise<void>((res, rej) => {
            img.onload = () => res();
            img.onerror = () => rej(new Error("bg decode"));
            img.src = pngUrl;
        });
        ctx.setTransform(scale, 0, 0, scale, 0, 0);
        ctx.drawImage(img, rect.x * scale, rect.y * scale, rect.width * scale, rect.height * scale, 0, 0, rect.width, rect.height);
        current.forEach((a, i) => {
            drawAnnotation(ctx, a);
            if (a.tool === "pin") drawAnnotationBadge(ctx, a, i + 1);
        });
        return canvas.toDataURL("image/png");
    }, [bg]);

    const copyToClipboard = useCallback(async (rect: RectBox) => {
        try {
            const annotated = await renderAnnotatedPNG(rect);
            if (annotated) {
                await CopyAnnotatedPNG(annotated);
            } else {
                await ExtractRegion(cssToPhysical(rect.x), cssToPhysical(rect.y), cssToPhysical(rect.width), cssToPhysical(rect.height));
            }
            setIsCopied(true);
            showToast(t("overlay.copied"));
            setTimeout(() => setIsCopied(false), 1800);
        } catch (e: any) {
            console.error("Clipboard copy failed:", e);
            showToast(t("overlay.copyFailed"), 2600);
        }
    }, [renderAnnotatedPNG, cssToPhysical, showToast, t]);

    const downloadCropped = useCallback(async (rect: RectBox) => {
        try {
            const annotated = await renderAnnotatedPNG(rect);
            const path = annotated
                ? await SaveAnnotatedPNG(annotated)
                : await ExtractRegionToFile(cssToPhysical(rect.x), cssToPhysical(rect.y), cssToPhysical(rect.width), cssToPhysical(rect.height));
            const fileName = path.split(/[\\/]/).pop() || path;
            showToast(t("overlay.downloaded", { file: fileName }), 3400);
        } catch (e: any) {
            console.error("Download error:", e);
            showToast(t("overlay.downloadFailed") + ": " + (e?.message || "bilinmeyen"), 2600);
        }
    }, [renderAnnotatedPNG, cssToPhysical, showToast, t]);

    const handleMouseDown = (e: React.MouseEvent) => {
        if (activeHandle || !bgReady) return;
        latestPos.current = { x: e.clientX, y: e.clientY };

        if (selectedRect && tool) {
            const rx = e.clientX - selectedRect.x;
            const ry = e.clientY - selectedRect.y;
            const inside = rx >= 0 && ry >= 0 && rx <= selectedRect.width && ry <= selectedRect.height;
            if (!inside) return;
            if (tool === "pin") {
                const nextNum = Math.max(0, ...strokes.filter((s) => s.tool === "pin").map((s) => s.num ?? 0)) + 1;
                setStrokes((prev) => [
                    ...prev,
                    {
                        id: ++strokeId.current,
                        tool: "pin",
                        color: drawColor,
                        size: TOOL_SIZE.pin,
                        points: [{ x: rx, y: ry }],
                        num: nextNum,
                    },
                ]);
                return;
            }
            setStroke({
                id: ++strokeId.current,
                tool,
                color: drawColor,
                size: TOOL_SIZE[tool],
                points: [{ x: Math.max(0, rx), y: Math.max(0, ry) }],
            });
            return;
        }

        setIsDrawing(true);
        setStartPos({ x: e.clientX, y: e.clientY });
        selectedRectRef.current = null;
        setSelectedRect(null);
        setStrokes([]);
    };

    const relPoint = (rect: RectBox, pos: { x: number; y: number }) => ({
        x: Math.max(0, Math.min(pos.x - rect.x, rect.width)),
        y: Math.max(0, Math.min(pos.y - rect.y, rect.height)),
    });

    const applyPointerBatch = (positions: { x: number; y: number }[]) => {
        if (positions.length === 0) return;
        const last = positions[positions.length - 1];
        const cs = currentStrokeRef.current;
        const rect = selectedRectRef.current;

        if (cs && rect) {
            if (cs.tool === "pen") {
                let points = cs.points;
                for (const pos of positions) {
                    const rel = relPoint(rect, pos);
                    const prev = points[points.length - 1];
                    if (prev && Math.hypot(rel.x - prev.x, rel.y - prev.y) < 1.2) continue;
                    if (points === cs.points) points = [...points];
                    points.push(rel);
                }
                if (points !== cs.points) setStroke({ ...cs, points });
            } else {
                setStroke({ ...cs, points: [cs.points[0], relPoint(rect, last)] });
            }
            return;
        }

        const resizing = Boolean(activeHandle && dragStartPoint && rectBeforeDrag);
        const drawing = Boolean(isDrawing && startPos);

        if (!resizing && !drawing && selectedRect) return;

        if (resizing) {
            const dx = last.x - dragStartPoint!.x;
            const dy = last.y - dragStartPoint!.y;
            const updated = clampRectToViewport(calculateResizedRect(rectBeforeDrag!, activeHandle!, dx, dy, MIN_SELECTION));
            selectedRectRef.current = updated;
            setSelectedRect(updated);
            return;
        }

        if (drawing && startPos) {
            const nextRect = clampRectToViewport(normalizeRect(startPos.x, startPos.y, last.x, last.y));
            selectedRectRef.current = nextRect;
            setSelectedRect(nextRect);
        }
    };

    const handleMouseMove = (e: React.MouseEvent) => {
        const pos = { x: e.clientX, y: e.clientY };
        latestPos.current = pos;
        if (!isDrawing && !activeHandle && !currentStrokeRef.current) return;

        // Kare başına yalnızca son noktayı değil, aradaki tüm noktaları topla;
        // hızlı çizimlerde kalem ve şekiller kopuk/jagged görünmesin.
        const native = e.nativeEvent as MouseEvent & { getCoalescedEvents?: () => MouseEvent[] };
        const coalesced = native.getCoalescedEvents?.() ?? [];
        if (coalesced.length > 1) {
            for (const ev of coalesced) pendingPositions.current.push({ x: ev.clientX, y: ev.clientY });
        } else {
            pendingPositions.current.push(pos);
        }

        if (rafPending.current) return;
        rafPending.current = true;
        rafId.current = window.requestAnimationFrame(() => {
            rafPending.current = false;
            rafId.current = null;
            const batch = pendingPositions.current;
            pendingPositions.current = [];
            applyPointerBatch(batch);
        });
    };

    const handleMouseUp = () => {
        if (rafId.current !== null) {
            window.cancelAnimationFrame(rafId.current);
            rafPending.current = false;
            rafId.current = null;
        }
        const upPos = latestPos.current;

        if (pendingPositions.current.length) {
            const batch = pendingPositions.current;
            pendingPositions.current = [];
            applyPointerBatch(batch);
        }

        const cs = currentStrokeRef.current;
        const rect = selectedRectRef.current;
        if (cs && rect) {
            const rel = relPoint(rect, upPos);
            let points = cs.points;
            if (cs.tool === "pen") {
                const prev = points[points.length - 1];
                if (!prev || Math.hypot(rel.x - prev.x, rel.y - prev.y) >= 0.8) points = [...points, rel];
            } else {
                points = [points[0], rel];
            }
            const valid =
                cs.tool === "pen"
                    ? points.length > 2
                    : points.length === 2 && Math.hypot(points[1].x - points[0].x, points[1].y - points[0].y) > 4;
            if (valid) {
                setStrokes((prev) => [...prev, { ...cs, points }]);
            }
            setStroke(null);
            return;
        }

        if (activeHandle) {
            setActiveHandle(null);
            setDragStartPoint(null);
            setRectBeforeDrag(null);
            return;
        }

        if (isDrawing && startPos) {
            const rectNow = clampRectToViewport(normalizeRect(startPos.x, startPos.y, upPos.x, upPos.y));
            if (rectNow.width > MIN_SELECTION && rectNow.height > MIN_SELECTION) {
                if (afterSelect === "copy") {
                    void copyToClipboard(rectNow);
                    void closeOverlay();
                } else if (afterSelect === "save") {
                    void downloadCropped(rectNow);
                    void closeOverlay();
                } else {
                    selectedRectRef.current = rectNow;
                    setSelectedRect(rectNow);
                }
            } else {
                selectedRectRef.current = null;
                setSelectedRect(null);
            }
        }
        setIsDrawing(false);
        setStartPos(null);
    };

    const startHandleResize = (e: React.MouseEvent, handle: ResizeHandleType) => {
        if (tool) return;
        e.stopPropagation();
        if (!selectedRect) return;
        setActiveHandle(handle);
        setDragStartPoint({ x: e.clientX, y: e.clientY });
        setRectBeforeDrag({ ...selectedRect });
    };

    const clearSelection = useCallback(() => {
        selectedRectRef.current = null;
        setSelectedRect(null);
        setStartPos(null);
        setIsDrawing(false);
        setStrokes([]);
        setTool(null);
        setStroke(null);
    }, [setStroke]);

    const resetSelection = useCallback((e: React.MouseEvent) => {
        e.stopPropagation();
        clearSelection();
    }, [clearSelection]);

    useEffect(() => {
        const handleKeyDown = (e: KeyboardEvent) => {
            if (comboMatches(e, keys.cancel)) {
                closeOverlay();
                return;
            }
            if (selectedRect && comboMatches(e, keys.reselect)) {
                e.preventDefault();
                clearSelection();
                return;
            }
            if (selectedRect && comboMatches(e, keys.copy)) {
                e.preventDefault();
                copyToClipboard(selectedRect);
                closeOverlay();
                return;
            }
            if (selectedRect && comboMatches(e, keys.save)) {
                e.preventDefault();
                void downloadCropped(selectedRect);
            }
        };
        window.addEventListener("keydown", handleKeyDown);
        return () => window.removeEventListener("keydown", handleKeyDown);
    }, [selectedRect, closeOverlay, keys, clearSelection, copyToClipboard, downloadCropped]);

    const handleToolSelect = useCallback((id: DrawTool) => {
        setTool((cur) => (cur === id ? null : id));
    }, []);

    const handleUndo = useCallback(() => {
        setStrokes((prev) => prev.slice(0, -1));
        setStroke(null);
    }, [setStroke]);

    const handleClear = useCallback(() => {
        setStrokes([]);
        setStroke(null);
    }, [setStroke]);

    const handleCopyBtn = useCallback(() => {
        const r = selectedRectRef.current;
        if (!r) return;
        void copyToClipboard(r);
        void CloseOverlay();
    }, [copyToClipboard]);

    const handleDownloadBtn = useCallback(() => {
        const r = selectedRectRef.current;
        if (!r) return;
        void downloadCropped(r);
    }, [downloadCropped]);

    const handleImgLoad = () => {
        if (!readySent.current) {
            readySent.current = true;
            Events.Emit("overlay:background-ready");
        }
        Events.Emit("overlay:painted");
        setBgReady(true);
    };

    return (
        <div onMouseMove={handleMouseMove} onMouseDown={handleMouseDown} onMouseUp={handleMouseUp} className="fixed inset-0 z-50 select-none cursor-crosshair overflow-hidden">
            {bg ? <img src={bg} alt="" draggable={false} onDragStart={(e) => e.preventDefault()} onLoad={handleImgLoad} className="overlay-img pointer-events-none absolute inset-0 h-full w-full" /> : null}

            {error && <div className="pointer-events-none absolute top-4 left-1/2 -translate-x-1/2 rounded-xl border border-red-500/30 bg-red-950/90 px-4 py-3 font-mono text-sm text-red-200 shadow-2xl">⚠️ {error}</div>}

            {!selectedRect && bgReady && <div className="absolute inset-0 bg-black/40" />}

            {bgReady && !selectedRect && !isDrawing && <MousePosBadge t={t} />}

            {selectedRect && (
                <>
                <svg className="absolute inset-0 pointer-events-none" width="100%" height="100%">
                    <path
                        fillRule="evenodd"
                        fill="rgba(0,0,0,0.6)"
                        d={`M0 0H${window.innerWidth}V${window.innerHeight}H0Z M${selectedRect.x} ${selectedRect.y}h${selectedRect.width}v${selectedRect.height}h${-selectedRect.width}Z`}
                    />
                </svg>
                <div
                    className="absolute border-2 border-[#ff4f00]"
                    style={{
                        left: `${selectedRect.x}px`,
                        top: `${selectedRect.y}px`,
                        width: `${selectedRect.width}px`,
                        height: `${selectedRect.height}px`,
                        boxShadow: "0 0 25px rgba(255,79,0,0.35)",
                    }}
                >
                    <div onMouseDown={(e) => startHandleResize(e, "move")} className="absolute inset-4 flex items-center justify-center group" style={{ cursor: tool ? "crosshair" : "move" }}>
                        {!tool && (
                            <div className="opacity-0 group-hover:opacity-100 transition-opacity p-1.5 rounded-lg bg-[#141418]/90 border border-[#ff4f00]/60 text-[#ff4f00] flex items-center gap-1 text-[10px] font-mono shadow-lg">
                                <Move className="w-3 h-3" />
                                <span>{t("overlay.move")}</span>
                            </div>
                        )}
                    </div>

                    <div
                        onMouseDown={(e) => startHandleResize(e, "nw")}
                        className="absolute -top-1 -left-1 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-nwse-resize hover:scale-125 transition-transform"
                    />
                    <div
                        onMouseDown={(e) => startHandleResize(e, "n")}
                        className="absolute -top-1 left-1/2 -translate-x-1/2 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-ns-resize hover:scale-125 transition-transform"
                    />
                    <div
                        onMouseDown={(e) => startHandleResize(e, "ne")}
                        className="absolute -top-1 -right-1 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-nesw-resize hover:scale-125 transition-transform"
                    />
                    <div
                        onMouseDown={(e) => startHandleResize(e, "e")}
                        className="absolute top-1/2 -translate-y-1/2 -right-1 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-ew-resize hover:scale-125 transition-transform"
                    />
                    <div
                        onMouseDown={(e) => startHandleResize(e, "se")}
                        className="absolute -bottom-1 -right-1 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-nwse-resize hover:scale-125 transition-transform"
                    />
                    <div
                        onMouseDown={(e) => startHandleResize(e, "s")}
                        className="absolute -bottom-1 left-1/2 -translate-x-1/2 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-ns-resize hover:scale-125 transition-transform"
                    />
                    <div
                        onMouseDown={(e) => startHandleResize(e, "sw")}
                        className="absolute -bottom-1 -left-1 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-nesw-resize hover:scale-125 transition-transform"
                    />
                    <div
                        onMouseDown={(e) => startHandleResize(e, "w")}
                        className="absolute top-1/2 -translate-y-1/2 -left-1 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-ew-resize hover:scale-125 transition-transform"
                    />

                    <svg className="absolute inset-0 pointer-events-none z-30 overflow-hidden" width={selectedRect.width} height={selectedRect.height}>
                        <StrokesLayer strokes={strokes} />
                        {currentStroke && <AnnotationSvg a={currentStroke} index={strokes.length + 1} />}
                    </svg>

                    <SelectionChrome
                        rect={selectedRect}
                        isDrawing={isDrawing}
                        tool={tool}
                        drawColor={drawColor}
                        strokeCount={strokes.length}
                        keys={keys}
                        t={t}
                        onCopy={handleCopyBtn}
                        onDownload={handleDownloadBtn}
                        onReselect={resetSelection}
                        onClose={closeOverlay}
                        onTool={handleToolSelect}
                        onColor={setDrawColor}
                        onUndo={handleUndo}
                        onClear={handleClear}
                    />
                </div>
                </>
            )}

            {toast && (
                <div className="pointer-events-none absolute bottom-8 left-1/2 z-60 -translate-x-1/2 rounded-xl border border-orange-500/60 bg-[#141418]/95 px-5 py-3 font-mono text-sm font-bold text-orange-400 shadow-2xl">
                    {toast.message}
                </div>
            )}
        </div>
    );
}
