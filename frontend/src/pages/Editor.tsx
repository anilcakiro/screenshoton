import { useCallback, useEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { useTranslation } from "react-i18next";
import {
    beginWindowDrag,
    copyAnnotatedPNG,
    hideWindow,
    quitApp,
    readHistoryImage,
    saveAnnotatedPNG,
} from "../lib/backend";
import {
    ArrowLeft,
    ArrowUpRight,
    Circle,
    Copy,
    Download,
    Eraser,
    ImageOff,
    ListOrdered,
    Loader2,
    Minus,
    Pencil,
    Square,
    Undo2,
    X,
} from "lucide-react";

import {
    Annotation,
    DrawTool,
    DRAW_COLORS,
    TOOL_SIZE,
    AnnotationSvg,
    StrokesLayer,
    drawAnnotation,
    drawAnnotationBadge,
} from "../utils/annotations";

const TOOLS: { id: DrawTool; Icon: typeof Pencil; labelKey: string }[] = [
    { id: "pen", Icon: Pencil, labelKey: "overlay.toolPen" },
    { id: "arrow", Icon: ArrowUpRight, labelKey: "overlay.toolArrow" },
    { id: "rect", Icon: Square, labelKey: "overlay.toolRect" },
    { id: "ellipse", Icon: Circle, labelKey: "overlay.toolEllipse" },
    { id: "pin", Icon: ListOrdered, labelKey: "overlay.toolPin" },
];

const fileName = (p: string) => p.split(/[\\/]/).pop() || p;

export default function Editor() {
    const { t } = useTranslation();
    const navigate = useNavigate();
    const [params] = useSearchParams();
    const path = params.get("path") ?? "";

    const [imgUrl, setImgUrl] = useState<string | null>(null);
    const [natural, setNatural] = useState<{ w: number; h: number } | null>(null);
    const [error, setError] = useState<string | null>(null);

    const stageRef = useRef<HTMLDivElement>(null);
    const imgRef = useRef<HTMLImageElement>(null);
    const [stage, setStage] = useState({ w: 0, h: 0 });

    const [tool, setTool] = useState<DrawTool>("pen");
    const [color, setColor] = useState(DRAW_COLORS[0]);
    const [strokes, setStrokes] = useState<Annotation[]>([]);
    const [current, setCurrent] = useState<Annotation | null>(null);
    const currentRef = useRef<Annotation | null>(null);
    const drawing = useRef(false);
    const strokeId = useRef(0);

    const [toast, setToast] = useState<string | null>(null);
    const toastTimer = useRef<number | null>(null);
    const busy = useRef(false);
    const [dragging, setDragging] = useState(false);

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

    const flash = useCallback((message: string, duration = 2400) => {
        if (toastTimer.current) window.clearTimeout(toastTimer.current);
        setToast(message);
        toastTimer.current = window.setTimeout(() => {
            setToast(null);
            toastTimer.current = null;
        }, duration);
    }, []);

    const back = useCallback(() => navigate("/"), [navigate]);

    useEffect(() => {
        let cancelled = false;
        setImgUrl(null);
        setNatural(null);
        setError(null);
        setStrokes([]);
        setCurrentStroke(null);

        if (!path) {
            setError(t("editor.notFound"));
            return;
        }
        readHistoryImage(path)
            .then((url) => {
                if (cancelled) return;
                if (!url) {
                    setError(t("editor.notFound"));
                    return;
                }
                const probe = new Image();
                probe.onload = () => {
                    if (cancelled) return;
                    setNatural({ w: probe.naturalWidth, h: probe.naturalHeight });
                    setImgUrl(url);
                };
                probe.onerror = () => {
                    if (cancelled) return;
                    setError(t("editor.loadFailed"));
                };
                probe.src = url;
            })
            .catch((e) => {
                if (cancelled) return;
                console.error("ReadHistoryImage failed:", e);
                setError(t("editor.loadFailed"));
            });
        return () => {
            cancelled = true;
        };
    }, [path, t]);

    useEffect(() => {
        const el = stageRef.current;
        if (!el) return;
        const update = () => setStage({ w: el.clientWidth, h: el.clientHeight });
        update();
        const ro = new ResizeObserver(update);
        ro.observe(el);
        return () => ro.disconnect();
    }, []);

    useEffect(() => {
        return () => {
            if (toastTimer.current) window.clearTimeout(toastTimer.current);
            if (pointerRaf.current !== null) window.cancelAnimationFrame(pointerRaf.current);
        };
    }, []);

    const setCurrentStroke = (a: Annotation | null) => {
        currentRef.current = a;
        setCurrent(a);
    };

    const fit = useMemo(() => {
        if (!natural || stage.w <= 0 || stage.h <= 0) return 1;
        const scale = Math.min((stage.w - 32) / natural.w, (stage.h - 32) / natural.h);
        return Math.max(0.01, Math.min(1, scale));
    }, [natural, stage]);

    const dispW = natural ? Math.max(1, Math.round(natural.w * fit)) : 0;
    const dispH = natural ? Math.max(1, Math.round(natural.h * fit)) : 0;

    const clientToImage = (clientX: number, clientY: number): { x: number; y: number } | null => {
        const el = imgRef.current;
        if (!el || !natural) return null;
        const r = el.getBoundingClientRect();
        if (r.width <= 0 || r.height <= 0) return null;
        return {
            x: Math.max(0, Math.min(natural.w, ((clientX - r.left) / r.width) * natural.w)),
            y: Math.max(0, Math.min(natural.h, ((clientY - r.top) / r.height) * natural.h)),
        };
    };

    const toImage = (e: React.PointerEvent) => clientToImage(e.clientX, e.clientY);

    const pendingPointer = useRef<{ x: number; y: number }[]>([]);
    const pointerRaf = useRef<number | null>(null);

    const flushPointer = () => {
        const batch = pendingPointer.current;
        pendingPointer.current = [];
        if (!drawing.current || batch.length === 0) return;
        const cs = currentRef.current;
        if (!cs) return;
        const last = batch[batch.length - 1];

        if (cs.tool === "pen") {
            let points = cs.points;
            for (const pos of batch) {
                const rel = clientToImage(pos.x, pos.y);
                if (!rel) continue;
                const prev = points[points.length - 1];
                if (prev && Math.hypot(rel.x - prev.x, rel.y - prev.y) < 1.2 / fit) continue;
                if (points === cs.points) points = [...points];
                points.push(rel);
            }
            if (points !== cs.points) setCurrentStroke({ ...cs, points });
        } else {
            const rel = clientToImage(last.x, last.y);
            if (rel) setCurrentStroke({ ...cs, points: [cs.points[0], rel] });
        }
    };

    const handlePointerDown = (e: React.PointerEvent<SVGSVGElement>) => {
        if (e.button !== 0 || !natural) return;
        const p = toImage(e);
        if (!p) return;
        e.currentTarget.setPointerCapture?.(e.pointerId);
        pendingPointer.current = [];

        if (tool === "pin") {
            const nextNum = Math.max(0, ...strokes.filter((s) => s.tool === "pin").map((s) => s.num ?? 0)) + 1;
            setStrokes((prev) => [
                ...prev,
                {
                    id: ++strokeId.current,
                    tool: "pin",
                    color,
                    size: TOOL_SIZE.pin / fit,
                    pinRadius: 13 / fit,
                    points: [p],
                    num: nextNum,
                },
            ]);
            return;
        }

        drawing.current = true;
        setCurrentStroke({
            id: ++strokeId.current,
            tool,
            color,
            size: TOOL_SIZE[tool] / fit,
            points: [p],
        });
    };

    const handlePointerMove = (e: React.PointerEvent<SVGSVGElement>) => {
        if (!drawing.current) return;
        // Kare başına tek nokta yerine tüm ara noktaları topla; hızlı
        // çizimlerde çizgi kopuk görünmesin.
        const coalesced = e.nativeEvent.getCoalescedEvents?.() ?? [];
        if (coalesced.length > 1) {
            for (const ev of coalesced) pendingPointer.current.push({ x: ev.clientX, y: ev.clientY });
        } else {
            pendingPointer.current.push({ x: e.clientX, y: e.clientY });
        }
        if (pointerRaf.current !== null) return;
        pointerRaf.current = window.requestAnimationFrame(() => {
            pointerRaf.current = null;
            flushPointer();
        });
    };

    const finishStroke = (e: React.PointerEvent<SVGSVGElement>) => {
        if (!drawing.current) return;
        if (pointerRaf.current !== null) {
            window.cancelAnimationFrame(pointerRaf.current);
            pointerRaf.current = null;
        }
        flushPointer();
        drawing.current = false;
        const cs = currentRef.current;
        const p = clientToImage(e.clientX, e.clientY);
        setCurrentStroke(null);
        if (!cs) return;

        let points = cs.points;
        if (p) {
            if (cs.tool === "pen") {
                const prev = points[points.length - 1];
                if (!prev || Math.hypot(p.x - prev.x, p.y - prev.y) >= 0.8 / fit) points = [...points, p];
            } else {
                points = [points[0], p];
            }
        }
        const valid =
            cs.tool === "pen"
                ? points.length > 2
                : points.length === 2 && Math.hypot(points[1].x - points[0].x, points[1].y - points[0].y) > 4 / fit;
        if (valid) setStrokes((prev) => [...prev, { ...cs, points }]);
    };

    const handleUndo = useCallback(() => {
        setStrokes((prev) => prev.slice(0, -1));
        setCurrentStroke(null);
    }, []);

    const handleClear = useCallback(() => {
        setStrokes([]);
        setCurrentStroke(null);
    }, []);

    const buildPNG = useCallback(async (): Promise<string | null> => {
        const el = imgRef.current;
        if (!el || !natural || !el.complete) return null;
        const canvas = document.createElement("canvas");
        canvas.width = natural.w;
        canvas.height = natural.h;
        const ctx = canvas.getContext("2d");
        if (!ctx) return null;
        ctx.drawImage(el, 0, 0, natural.w, natural.h);
        strokes.forEach((a, i) => {
            drawAnnotation(ctx, a);
            if (a.tool === "pin") drawAnnotationBadge(ctx, a, i + 1);
        });
        return canvas.toDataURL("image/png");
    }, [natural, strokes]);

    const copy = useCallback(async () => {
        if (busy.current) return;
        busy.current = true;
        try {
            const data = await buildPNG();
            if (!data) return;
            await copyAnnotatedPNG(data);
            flash(t("editor.copied"));
        } catch (e) {
            console.error("CopyAnnotatedPNG failed:", e);
            flash(t("editor.copyFailed"));
        } finally {
            busy.current = false;
        }
    }, [buildPNG, flash, t]);

    const save = useCallback(async () => {
        if (busy.current) return;
        busy.current = true;
        try {
            const data = await buildPNG();
            if (!data) return;
            const saved = await saveAnnotatedPNG(data);
            flash(t("editor.saved", { file: fileName(saved) }), 3200);
        } catch (e) {
            console.error("SaveAnnotatedPNG failed:", e);
            flash(t("editor.saveFailed"));
        } finally {
            busy.current = false;
        }
    }, [buildPNG, flash, t]);

    useEffect(() => {
        const onKey = (e: KeyboardEvent) => {
            if (e.key === "Escape") {
                e.preventDefault();
                back();
                return;
            }
            if (!(e.ctrlKey || e.metaKey)) return;
            if (e.key.toLowerCase() === "s") {
                e.preventDefault();
                void save();
            } else if (e.key.toLowerCase() === "c") {
                e.preventDefault();
                void copy();
            }
        };
        window.addEventListener("keydown", onKey);
        return () => window.removeEventListener("keydown", onKey);
    }, [back, copy, save]);

    return (
        <div
            className={`flex h-screen w-screen flex-col overflow-hidden rounded-2xl bg-background transition-transform duration-200 ease-out ${
                dragging ? "scale-[0.985]" : "scale-100"
            }`}
        >
            <header className="flex h-16.5 max-h-16.25! shrink-0 items-center gap-2 border-b border-window-b bg-background px-3">
                <button
                    onClick={back}
                    title={t("editor.back")}
                    className="grid size-8 place-items-center rounded-lg bg-window-b/40 text-foreground/60 transition-all hover:bg-window-b/70 hover:text-foreground active:scale-95"
                >
                    <ArrowLeft className="size-4.5" />
                </button>
                <div className="min-w-0 leading-tight">
                    <p className="truncate text-xs font-medium">{t("editor.title")}</p>
                    <p className="truncate text-[10px] tabular-nums text-sdbr-disabled">
                        {natural ? `${natural.w}×${natural.h} · ${fileName(path)}` : fileName(path)}
                    </p>
                </div>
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
                <button
                    onClick={() => void quitApp()}
                    className="win-btn win-btn--close"
                >
                    <X className="size-4.5" />
                </button>
            </header>

            <div
                ref={stageRef}
                className="relative flex min-h-0 flex-1 items-center justify-center overflow-hidden bg-[#0b0b10] p-4"
            >
                {error ? (
                    <div className="flex flex-col items-center gap-3 text-center">
                        <span className="grid size-14 place-items-center rounded-2xl bg-window-b">
                            <ImageOff className="size-6 text-sdbr-disabled" />
                        </span>
                        <p className="text-sm font-medium text-foreground">{error}</p>
                        <button
                            onClick={back}
                            className="rounded-lg border border-window-b px-4 py-2 text-xs font-medium text-foreground/80 transition-colors hover:bg-window-b/50"
                        >
                            {t("editor.back")}
                        </button>
                    </div>
                ) : !natural || !imgUrl ? (
                    <div className="flex flex-col items-center gap-3 text-sdbr-disabled">
                        <Loader2 className="size-6 animate-spin" />
                        <p className="text-xs">{t("editor.loading")}</p>
                    </div>
                ) : (
                    <div
                        className="relative shadow-[0_24px_60px_rgba(0,0,0,0.55)] ring-1 ring-white/10"
                        style={{ width: dispW, height: dispH }}
                    >
                        <img
                            ref={imgRef}
                            src={imgUrl}
                            alt={fileName(path)}
                            draggable={false}
                            onError={() => setError(t("editor.loadFailed"))}
                            className="pointer-events-none block h-full w-full select-none"
                        />
                        <svg
                            className={`absolute inset-0 touch-none ${tool === "pin" ? "cursor-copy" : "cursor-crosshair"}`}
                            width={dispW}
                            height={dispH}
                            viewBox={`0 0 ${natural.w} ${natural.h}`}
                            onPointerDown={handlePointerDown}
                            onPointerMove={handlePointerMove}
                            onPointerUp={finishStroke}
                            onPointerCancel={finishStroke}
                        >
                            <StrokesLayer strokes={strokes} />
                            {current && <AnnotationSvg a={current} index={strokes.length + 1} />}
                        </svg>
                    </div>
                )}

                {toast && (
                    <div className="pointer-events-none absolute bottom-5 left-1/2 z-20 -translate-x-1/2 rounded-xl border border-orange-500/60 bg-[#141418]/95 px-5 py-2.5 font-mono text-xs font-bold text-orange-400 shadow-2xl">
                        {toast}
                    </div>
                )}
            </div>

            <footer className="flex shrink-0 flex-wrap items-center justify-center gap-2 border-t border-window-b bg-background px-4 py-2.5">
                <div className="flex items-center gap-1.5">
                    {TOOLS.map(({ id, Icon, labelKey }) => (
                        <button
                            key={id}
                            onClick={() => setTool(id)}
                            title={t(labelKey)}
                            className={`grid size-8 place-items-center rounded-lg border transition-all active:scale-95 ${
                                tool === id
                                    ? "border-[#ff4f00]/60 bg-[#ff4f00]/20 text-[#ff4f00] shadow-[0_0_12px_rgba(255,79,0,0.25)]"
                                    : "border-window-b bg-window-b/30 text-sdbr-disabled hover:bg-window-b/60 hover:text-foreground"
                            }`}
                        >
                            <Icon className="size-4" />
                        </button>
                    ))}
                </div>

                <div className="mx-0.5 h-6 w-px bg-window-b" />

                <div className="flex items-center gap-1.5">
                    {DRAW_COLORS.map((c) => (
                        <button
                            key={c}
                            onClick={() => setColor(c)}
                            title={c}
                            className={`size-4 rounded-full border transition-all active:scale-90 ${
                                color === c ? "border-white scale-110 shadow-[0_0_6px_rgba(255,255,255,0.4)]" : "border-white/20 hover:scale-110"
                            }`}
                            style={{ backgroundColor: c }}
                        />
                    ))}
                </div>

                <div className="mx-0.5 h-6 w-px bg-window-b" />

                <button
                    onClick={handleUndo}
                    disabled={strokes.length === 0}
                    title={t("overlay.undoDraw")}
                    className="grid size-8 place-items-center rounded-lg border border-window-b bg-window-b/30 text-sdbr-disabled transition-all hover:bg-window-b/60 hover:text-foreground active:scale-95 disabled:cursor-not-allowed disabled:opacity-30"
                >
                    <Undo2 className="size-4" />
                </button>
                <button
                    onClick={handleClear}
                    disabled={strokes.length === 0}
                    title={t("overlay.clearDraw")}
                    className="grid size-8 place-items-center rounded-lg border border-window-b bg-window-b/30 text-sdbr-disabled transition-all hover:bg-rose-500/15 hover:text-rose-400 active:scale-95 disabled:cursor-not-allowed disabled:opacity-30"
                >
                    <Eraser className="size-4" />
                </button>

                <div className="mx-1 h-6 w-px bg-window-b" />

                <button
                    onClick={() => void copy()}
                    title={t("editor.copyTitle")}
                    className="flex items-center gap-1.5 rounded-xl border border-window-b bg-window-b/30 px-3 py-1.5 text-xs font-medium text-foreground/80 transition-all hover:bg-window-b/60 hover:text-foreground active:scale-[0.98]"
                >
                    <Copy className="size-3.5" />
                    {t("overlay.copy")}
                </button>
                <button
                    onClick={() => void save()}
                    title={t("editor.saveTitle")}
                    className="flex items-center gap-1.5 rounded-xl bg-gradient-to-r from-[#ff4f00] via-[#ff5f1a] to-[#ff3d00] px-3.5 py-1.5 text-xs font-semibold text-white shadow-[0_4px_16px_rgba(255,79,0,0.4),inset_0_1px_1px_rgba(255,255,255,0.3)] transition-all hover:brightness-110 active:scale-[0.98]"
                >
                    <Download className="size-3.5" />
                    {t("common.save")}
                </button>
            </footer>
        </div>
    );
}
