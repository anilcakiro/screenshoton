import React, { useState, useEffect, useRef, useCallback } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { Copy, X, Download, RotateCcw, Move, Crop, Pencil, ArrowUpRight, Square, Circle, Undo2, Eraser, ListOrdered } from "lucide-react";
import {
    closeOverlay as closeOverlayBackend,
    copyAnnotatedPNG,
    emitEvent,
    extractRegion,
    extractRegionToFile,
    getLastCaptureRaw,
    getSettings,
    onEvent,
    saveAnnotatedPNG,
    type AppSettings,
} from "../lib/backend";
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
    let placement: "full" | "below" | "above" | "inside";
    if (isFullish) {
        placement = "full";
        toolbarY = innerH - MARGIN - TOOLBAR_H;
        badgeY = toolbarY - GAP2 - BADGE_H;
    } else if (belowOK) {
        placement = "below";
        toolbarY = toolbarBelowY;
        badgeY = badgeBelowY;
    } else if (aboveOK) {
        placement = "above";
        toolbarY = toolbarAboveY;
        badgeY = badgeAboveY;
    } else {
        placement = "inside";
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
                className={`overlay-fade-in overlay-chrome-follow absolute px-2.5 py-1 rounded-xl bg-[#0e0e13]/90 border border-white/12 text-[11px] font-mono text-neutral-200 flex items-center gap-2 pointer-events-none z-40 whitespace-nowrap ${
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
                    key={placement}
                    onMouseDown={(e) => e.stopPropagation()}
                    className="overlay-chrome-follow absolute flex items-center gap-2 p-1.5 rounded-2xl bg-[#0e0e13]/95 border border-white/12 shadow-[0_20px_50px_rgba(0,0,0,0.85),0_0_1px_1px_rgba(255,255,255,0.06)] z-50 select-none whitespace-nowrap ring-1 ring-black/40"
                    style={{
                        top: 0,
                        left: 0,
                        transform: `translate(${toolbarX - rect.x}px, ${toolbarY - rect.y}px)`,
                    }}
                >
                    <div className="overlay-pop-in flex items-center gap-2">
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
            className="overlay-fade-in absolute pointer-events-none p-2 rounded-xl bg-[#141418] border border-[#ff4f00] shadow-2xl flex flex-col gap-1 text-[11px] font-mono text-neutral-200 z-50"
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
    const [bgReady, setBgReady] = useState(false);
    const [closing, setClosing] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const [isDrawing, setIsDrawing] = useState(false);
    const [startPos, setStartPos] = useState<{ x: number; y: number } | null>(null);
    const [selectedRect, setSelectedRect] = useState<RectBox | null>(null);
    // Görsel (ekranda çizilen) dikdörtgen: hedef selectedRect'e yumuşakça
    // yaklaşır; kırpma/kopyalama mantığı her zaman kesin selectedRect'i kullanır.
    const [displayRect, setDisplayRect] = useState<RectBox | null>(null);

    const [activeHandle, setActiveHandle] = useState<ResizeHandleType | null>(null);
    // İlk seçim tamamlandığında içeride oynayan kilit/flaş efektini tetikler.
    const [selectionLock, setSelectionLock] = useState(0);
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

    const displayRectRef = useRef<RectBox | null>(null);
    const smoothRafRef = useRef<number | null>(null);
    const smoothLastTsRef = useRef(0);

    const stopRectSmoothing = useCallback(() => {
        if (smoothRafRef.current !== null) {
            window.cancelAnimationFrame(smoothRafRef.current);
            smoothRafRef.current = null;
        }
        smoothLastTsRef.current = 0;
    }, []);

    const clearDisplayRect = useCallback(() => {
        stopRectSmoothing();
        displayRectRef.current = null;
        setDisplayRect(null);
    }, [stopRectSmoothing]);

    // Görsel seçimi hedefe üstel yaklaşmayla yumuşatır (~28 ms zaman sabiti):
    // imleç hızlı çekilse bile kutu, maske ve araç çubuğu birlikte akıcı süzülür.
    // Mantıksal selectedRect anında güncellenir; kopyalama/kırpma onu kullanır.
    const startRectSmoothing = useCallback(() => {
        const target = selectedRectRef.current;
        if (!target) return;
        // Hareket azaltma tercihinde ara değer üretmeden hedefi uygula.
        if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) {
            stopRectSmoothing();
            displayRectRef.current = target;
            setDisplayRect(target);
            return;
        }
        if (!displayRectRef.current) {
            displayRectRef.current = target;
            setDisplayRect(target);
        }
        if (smoothRafRef.current !== null) return;
        smoothLastTsRef.current = performance.now();
        const step = (ts: number) => {
            smoothRafRef.current = null;
            const nextTarget = selectedRectRef.current;
            if (!nextTarget) {
                displayRectRef.current = null;
                setDisplayRect(null);
                smoothLastTsRef.current = 0;
                return;
            }
            const cur = displayRectRef.current ?? nextTarget;
            const last = smoothLastTsRef.current || ts;
            const dt = Math.min(64, Math.max(1, ts - last));
            // Kare hızından bağımsız yaklaşma katsayısı.
            const k = 1 - Math.exp(-dt / 28);
            const next: RectBox = {
                x: cur.x + (nextTarget.x - cur.x) * k,
                y: cur.y + (nextTarget.y - cur.y) * k,
                width: cur.width + (nextTarget.width - cur.width) * k,
                height: cur.height + (nextTarget.height - cur.height) * k,
            };
            const remaining = Math.max(
                Math.abs(nextTarget.x - next.x),
                Math.abs(nextTarget.y - next.y),
                Math.abs(nextTarget.width - next.width),
                Math.abs(nextTarget.height - next.height)
            );
            if (remaining < 0.15) {
                displayRectRef.current = nextTarget;
                setDisplayRect(nextTarget);
                smoothLastTsRef.current = 0;
                return;
            }
            displayRectRef.current = next;
            setDisplayRect(next);
            smoothLastTsRef.current = ts;
            smoothRafRef.current = window.requestAnimationFrame(step);
        };
        smoothRafRef.current = window.requestAnimationFrame(step);
    }, [stopRectSmoothing]);

    const latestPos = useRef({ x: 0, y: 0 });
    const rafPending = useRef(false);
    const rafId = useRef<number | null>(null);
    const pendingPositions = useRef<{ x: number; y: number }[]>([]);

    const readySent = useRef(false);
    const rootRef = useRef<HTMLDivElement | null>(null);
    const openAnimRef = useRef<Animation | null>(null);
    const bgCanvasRef = useRef<HTMLCanvasElement | null>(null);
    const bgLoadSeq = useRef(0);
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
        clearDisplayRect();
        setStartPos(null);
        setIsDrawing(false);
        setActiveHandle(null);
        setDragStartPoint(null);
        setRectBeforeDrag(null);
        setToast(null);
        setTool(null);
        setStrokes([]);
        setStroke(null);
    }, [setStroke, clearDisplayRect]);

    // Kapanış animasyonunu hemen başlat; durum sıfırlama `overlay:closed`
    // geldiğinde (fade bittikten sonra) clearOverlay içinde yapılır.
    const closeOverlay = useCallback(async () => {
        openAnimRef.current?.cancel();
        openAnimRef.current = null;
        setClosing(true);
        await closeOverlayBackend();
    }, []);

    const clearOverlay = useCallback(() => {
        bgLoadSeq.current += 1;
        openAnimRef.current?.cancel();
        openAnimRef.current = null;
        resetTransientState();
        setBgReady(false);
        setClosing(false);
    }, [resetTransientState]);

    const cssToPhysical = useCallback((v: number) => Math.round(v * (window.devicePixelRatio || 1)), []);

    /**
     * Raw RGBA karesini canvas'a doğrudan çizer: PNG encode + base64 + data URL
     * beklemeden arka plan hazır olur, böylece overlay hızlı açılır.
     */
    const paintBackground = useCallback((buffer: ArrayBuffer): boolean => {
        const canvas = bgCanvasRef.current;
        if (!canvas || buffer.byteLength < 8) return false;
        const view = new DataView(buffer);
        const width = view.getUint32(0, true);
        const height = view.getUint32(4, true);
        const pixelBytes = width * height * 4;
        if (width === 0 || height === 0 || buffer.byteLength !== 8 + pixelBytes) return false;
        if (canvas.width !== width) canvas.width = width;
        if (canvas.height !== height) canvas.height = height;
        const ctx = canvas.getContext("2d");
        if (!ctx) return false;
        const pixels = new Uint8ClampedArray(buffer, 8, pixelBytes);
        ctx.putImageData(new ImageData(pixels, width, height), 0, 0);
        return true;
    }, []);

    /**
     * Açılış animasyonu: kapanışın tersi — tüm overlay hafif scale ile
     * (0.985 → 1) ve opacity (0 → 1) ile belirir. Web Animations API ile
     * başlatılır; pencere gösterilmeden hemen önce tetiklendiği için
     * compositor'da çalışır ve açılışı geciktirmez.
     */
    const playOpenAnimation = useCallback(() => {
        openAnimRef.current?.cancel();
        openAnimRef.current = null;
        const el = rootRef.current;
        if (!el) return;
        if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
        openAnimRef.current = el.animate(
            [
                { opacity: 0, transform: "scale(0.985)" },
                { opacity: 1, transform: "scale(1)" },
            ],
            { duration: 160, easing: "ease-out" }
        );
    }, []);

    const notifyBackgroundPainted = useCallback(() => {
        setBgReady(true);
        playOpenAnimation();
        if (!readySent.current) {
            readySent.current = true;
            emitEvent("overlay:background-ready");
        }
        emitEvent("overlay:painted");
    }, [playOpenAnimation]);

    const loadBackground = useCallback(async () => {
        const seq = ++bgLoadSeq.current;
        try {
            resetTransientState();
            setClosing(false);
            const buffer = await getLastCaptureRaw();
            // Daha yeni bir yakalama/kenar kapanışı geldiyse eski yanıtı yok say.
            if (seq !== bgLoadSeq.current) return;
            setError(null);
            if (!buffer || buffer.byteLength < 8) {
                setBgReady(false);
                return;
            }
            if (!paintBackground(buffer)) throw new Error("Arka plan karesi okunamadı");
            notifyBackgroundPainted();
        } catch (e: any) {
            if (seq !== bgLoadSeq.current) return;
            const msg = String(e?.message ?? e);
            if (!msg.includes("no capture in memory")) {
                console.error("GetLastCaptureRaw failed:", e);
                setError(e?.message || "Arka plan yüklenemedi");
            }
        }
    }, [resetTransientState, paintBackground, notifyBackgroundPainted]);

    useEffect(() => {
        const root = document.documentElement;
        const body = document.body;
        const prevRootBg = root.style.background;
        const prevBodyBg = body.style.background;
        root.style.background = "transparent";
        body.style.background = "transparent";

        loadBackground();
        const off = onEvent("overlay:new-capture", () => void loadBackground());
        const offClosing = onEvent("overlay:closing", () => {
            openAnimRef.current?.cancel();
            openAnimRef.current = null;
            setClosing(true);
        });
        const offClosed = onEvent("overlay:closed", () => clearOverlay());

        void getSettings()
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
        const offSettings = onEvent<{ settings: AppSettings }>("app:settings-changed", (ev) => {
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
            off();
            offClosing();
            offClosed();
            offSettings();
            if (toastTimer.current) window.clearTimeout(toastTimer.current);
            root.style.background = prevRootBg;
            body.style.background = prevBodyBg;
        };
    }, [loadBackground, clearOverlay]);

    const renderAnnotatedPNG = useCallback((rect: RectBox): string | null => {
        const current = strokesRef.current;
        const source = bgCanvasRef.current;
        if (!source || source.width === 0 || source.height === 0 || current.length === 0) return null;
        const scale = window.devicePixelRatio || 1;
        const canvas = document.createElement("canvas");
        canvas.width = Math.max(1, Math.round(rect.width * scale));
        canvas.height = Math.max(1, Math.round(rect.height * scale));
        const ctx = canvas.getContext("2d");
        if (!ctx) return null;
        ctx.setTransform(scale, 0, 0, scale, 0, 0);
        ctx.drawImage(source, rect.x * scale, rect.y * scale, rect.width * scale, rect.height * scale, 0, 0, rect.width, rect.height);
        current.forEach((a, i) => {
            drawAnnotation(ctx, a);
            if (a.tool === "pin") drawAnnotationBadge(ctx, a, i + 1);
        });
        return canvas.toDataURL("image/png");
    }, []);

    const copyToClipboard = useCallback(async (rect: RectBox) => {
        try {
            const annotated = renderAnnotatedPNG(rect);
            if (annotated) {
                await copyAnnotatedPNG(annotated);
            } else {
                await extractRegion(cssToPhysical(rect.x), cssToPhysical(rect.y), cssToPhysical(rect.width), cssToPhysical(rect.height));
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
            const annotated = renderAnnotatedPNG(rect);
            const path = annotated
                ? await saveAnnotatedPNG(annotated)
                : await extractRegionToFile(cssToPhysical(rect.x), cssToPhysical(rect.y), cssToPhysical(rect.width), cssToPhysical(rect.height));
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
        clearDisplayRect();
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
            startRectSmoothing();
            return;
        }

        if (drawing && startPos) {
            const nextRect = clampRectToViewport(normalizeRect(startPos.x, startPos.y, last.x, last.y));
            selectedRectRef.current = nextRect;
            setSelectedRect(nextRect);
            startRectSmoothing();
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
                    startRectSmoothing();
                    // İlk seçim tamamlandı: içerideki sıcak flaş + ışık süpürmesi oynar.
                    setSelectionLock((n) => n + 1);
                }
            } else {
                selectedRectRef.current = null;
                setSelectedRect(null);
                clearDisplayRect();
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
        clearDisplayRect();
        setStartPos(null);
        setIsDrawing(false);
        setStrokes([]);
        setTool(null);
        setStroke(null);
    }, [setStroke, clearDisplayRect]);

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
        void closeOverlay();
    }, [copyToClipboard, closeOverlay]);

    const handleDownloadBtn = useCallback(() => {
        const r = selectedRectRef.current;
        if (!r) return;
        void downloadCropped(r);
    }, [downloadCropped]);

    // Ekranda çizilen kutu görsel olarak yumuşatılmış kopyayı kullanır;
    // kırpma/kopyalama ve kısayol kontrolleri kesin selectedRect ile çalışır.
    const shownRect = displayRect ?? selectedRect;

    return (
        <div
            ref={rootRef}
            onMouseMove={handleMouseMove}
            onMouseDown={handleMouseDown}
            onMouseUp={handleMouseUp}
            className={`fixed inset-0 z-50 select-none cursor-crosshair overflow-hidden ${bgReady ? "bg-black/40" : ""} ${closing ? "overlay-fade-out" : ""}`}
        >
            <canvas ref={bgCanvasRef} className={`overlay-img pointer-events-none absolute inset-0 h-full w-full ${bgReady ? "" : "hidden"}`} />

            {error && <div className="pointer-events-none absolute top-4 left-1/2 -translate-x-1/2 rounded-xl border border-red-500/30 bg-red-950/90 px-4 py-3 font-mono text-sm text-red-200 shadow-2xl">⚠️ {error}</div>}

            {!shownRect && bgReady && <div className="overlay-fade-in absolute inset-0 bg-black/40" />}

            {bgReady && !shownRect && !isDrawing && <MousePosBadge t={t} />}

            {shownRect && (
                <>
                <svg className="overlay-mask-in absolute inset-0 pointer-events-none" width="100%" height="100%">
                    <path
                        fillRule="evenodd"
                        fill="rgba(0,0,0,0.6)"
                        d={`M0 0H${window.innerWidth}V${window.innerHeight}H0Z M${shownRect.x} ${shownRect.y}h${shownRect.width}v${shownRect.height}h${-shownRect.width}Z`}
                    />
                </svg>
                <div
                    className={`overlay-sel-enter overlay-sel-box absolute border-2 border-[#ff4f00] ${activeHandle ? "overlay-sel-active" : ""}`}
                    style={{
                        left: `${shownRect.x}px`,
                        top: `${shownRect.y}px`,
                        width: `${shownRect.width}px`,
                        height: `${shownRect.height}px`,
                        boxShadow: activeHandle
                            ? "0 0 0 1px rgba(255,255,255,0.35), 0 0 42px rgba(255,79,0,0.85)"
                            : "0 0 25px rgba(255,79,0,0.35)",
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
                        className="absolute -top-1 -left-1 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-nwse-resize overlay-resize-handle hover:scale-125"
                    />
                    <div
                        onMouseDown={(e) => startHandleResize(e, "n")}
                        className="absolute -top-1 left-1/2 -translate-x-1/2 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-ns-resize overlay-resize-handle hover:scale-125"
                    />
                    <div
                        onMouseDown={(e) => startHandleResize(e, "ne")}
                        className="absolute -top-1 -right-1 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-nesw-resize overlay-resize-handle hover:scale-125"
                    />
                    <div
                        onMouseDown={(e) => startHandleResize(e, "e")}
                        className="absolute top-1/2 -translate-y-1/2 -right-1 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-ew-resize overlay-resize-handle hover:scale-125"
                    />
                    <div
                        onMouseDown={(e) => startHandleResize(e, "se")}
                        className="absolute -bottom-1 -right-1 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-nwse-resize overlay-resize-handle hover:scale-125"
                    />
                    <div
                        onMouseDown={(e) => startHandleResize(e, "s")}
                        className="absolute -bottom-1 left-1/2 -translate-x-1/2 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-ns-resize overlay-resize-handle hover:scale-125"
                    />
                    <div
                        onMouseDown={(e) => startHandleResize(e, "sw")}
                        className="absolute -bottom-1 -left-1 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-nesw-resize overlay-resize-handle hover:scale-125"
                    />
                    <div
                        onMouseDown={(e) => startHandleResize(e, "w")}
                        className="absolute top-1/2 -translate-y-1/2 -left-1 w-2.5 h-2.5 bg-white border-2 border-[#ff4f00] rounded-sm shadow-md cursor-ew-resize overlay-resize-handle hover:scale-125"
                    />

                    <svg className="absolute inset-0 pointer-events-none z-30 overflow-hidden" width={shownRect.width} height={shownRect.height}>
                        <StrokesLayer strokes={strokes} />
                        {currentStroke && <AnnotationSvg a={currentStroke} index={strokes.length + 1} />}
                    </svg>

                    {!isDrawing && selectionLock > 0 && (
                        <div key={`lock-${selectionLock}`} className="overlay-sel-lock">
                            <div className="overlay-sel-lock-tint" />
                            <div className="overlay-sel-lock-flash" />
                            <div className="overlay-sel-lock-sweep-wrap">
                                <div className="overlay-sel-lock-sweep" />
                            </div>
                        </div>
                    )}

                    <SelectionChrome
                        rect={shownRect}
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
