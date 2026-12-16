import React from "react";

export type DrawTool = "pen" | "arrow" | "rect" | "ellipse" | "pin";

export interface Pt {
    x: number;
    y: number;
}

export interface Annotation {
    id: number;
    tool: DrawTool;
    color: string;
    size: number;
    points: Pt[];
    num?: number;
    /** Optional explicit badge radius (in image pixels) for scaled editors. */
    pinRadius?: number;
}

export const DRAW_COLORS = ["#ffd60a", "#ffffff", "#000000", "#ff4f00", "#ff453a", "#0a84ff", "#30d158"];
export const TOOL_SIZE: Record<DrawTool, number> = { pen: 3, arrow: 3, rect: 3, ellipse: 3, pin: 10 };

export interface ArrowGeometry {
    /** Ok başının SVG polygon noktaları. */
    points: string;
    /** Gövdenin bitmesi gereken, ok başının içindeki nokta. */
    base: Pt;
}

/**
 * Ok gövdesi ve başını hesaplar. Gövde, başın içinde biter; böylece yuvarlak
 * çizgi ucu (lineCap: round) okun ucundan dışarı taşıp blob oluşturmaz.
 */
export function arrowGeometry(x1: number, y1: number, x2: number, y2: number, size: number): ArrowGeometry {
    const ang = Math.atan2(y2 - y1, x2 - x1);
    const dist = Math.hypot(x2 - x1, y2 - y1);
    const len = Math.min(Math.max(14, size * 4.8), Math.max(4, dist * 0.55));
    const dx = Math.cos(ang), dy = Math.sin(ang);
    const nx = -dy, ny = dx;
    const wing = len * 0.4;
    return {
        points: `${x2},${y2} ${x2 - dx * len + nx * wing},${y2 - dy * len + ny * wing} ${x2 - dx * len - nx * wing},${y2 - dy * len - ny * wing}`,
        base: { x: x2 - dx * len * 0.92, y: y2 - dy * len * 0.92 },
    };
}

/**
 * Ortalama noktalarından geçen quadratic eğriler üretir. Kalem çizgileri
 * düz parçalar yerine yumuşak bir yol izler.
 */
export function penPathD(points: Pt[]): string {
    if (points.length === 0) return "";
    let d = `M ${points[0].x} ${points[0].y}`;
    if (points.length === 1) return d;
    for (let i = 1; i < points.length - 1; i++) {
        const mx = (points[i].x + points[i + 1].x) / 2;
        const my = (points[i].y + points[i + 1].y) / 2;
        d += ` Q ${points[i].x} ${points[i].y} ${mx} ${my}`;
    }
    const last = points[points.length - 1];
    d += ` L ${last.x} ${last.y}`;
    return d;
}

function badgeRadius(a: Annotation): number {
    if (a.pinRadius) return a.pinRadius;
    return Math.min(14, Math.max(8, a.size * 1.8));
}

/** Tema değişkenini okur; canvas çiziminde de aynı yüzey rengi kullanılır. */
function cssVar(name: string, fallback: string): string {
    if (typeof window === "undefined") return fallback;
    const value = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
    return value || fallback;
}

export function AnnotationBadgeSvg({ a, index }: { a: Annotation; index: number }) {
    const p = a.points[0];
    if (!p) return null;
    const r = badgeRadius(a);
    const shadowId = `pin-shadow-${a.id}`;
    return (
        <g>
            <defs>
                <filter id={shadowId} x="-60%" y="-60%" width="220%" height="220%">
                    <feDropShadow
                        dx="0"
                        dy={r * 0.14}
                        stdDeviation={r * 0.22}
                        floodColor="#000000"
                        floodOpacity="0.35"
                    />
                </filter>
            </defs>
            <circle
                cx={p.x}
                cy={p.y}
                r={r}
                style={{ fill: "var(--dl)" }}
                filter={`url(#${shadowId})`}
            />
            <text
                x={p.x}
                y={p.y}
                style={{ fill: "var(--foreground)" }}
                fontSize={r * 1.02}
                fontFamily="Geist, Inter, system-ui, sans-serif"
                fontWeight={700}
                textAnchor="middle"
                dominantBaseline="central"
            >
                {a.num ?? index}
            </text>
        </g>
    );
}

export const AnnotationSvg = React.memo(function AnnotationSvg({ a, index }: { a: Annotation; index: number }) {
    const strokeProps = {
        stroke: a.color,
        strokeWidth: a.size,
        fill: "none",
        strokeLinecap: "round" as const,
        strokeLinejoin: "round" as const,
    };
    switch (a.tool) {
        case "pen":
            return <path d={penPathD(a.points)} {...strokeProps} />;
        case "arrow": {
            const [p0, p1] = a.points;
            if (!p1) return null;
            const g = arrowGeometry(p0.x, p0.y, p1.x, p1.y, a.size);
            return (
                <g {...strokeProps} strokeLinecap="butt">
                    <line x1={p0.x} y1={p0.y} x2={g.base.x} y2={g.base.y} />
                    <polygon points={g.points} fill={a.color} stroke="none" />
                </g>
            );
        }
        case "rect": {
            const [p0, p1] = a.points;
            if (!p1) return null;
            return <rect x={Math.min(p0.x, p1.x)} y={Math.min(p0.y, p1.y)} width={Math.abs(p1.x - p0.x)} height={Math.abs(p1.y - p0.y)} {...strokeProps} />;
        }
        case "ellipse": {
            const [p0, p1] = a.points;
            if (!p1) return null;
            return <ellipse cx={(p0.x + p1.x) / 2} cy={(p0.y + p1.y) / 2} rx={Math.abs(p1.x - p0.x) / 2} ry={Math.abs(p1.y - p0.y) / 2} {...strokeProps} />;
        }
        case "pin":
            return <AnnotationBadgeSvg a={a} index={index} />;
    }
});

/** Tamamlanmış çizimler: yalnızca strokes değiştiğinde yeniden render edilir. */
export const StrokesLayer = React.memo(function StrokesLayer({ strokes }: { strokes: Annotation[] }) {
    return (
        <>
            {strokes.map((a, i) => (
                <AnnotationSvg key={a.id} a={a} index={i + 1} />
            ))}
        </>
    );
});

export function drawAnnotationBadge(ctx: CanvasRenderingContext2D, a: Annotation, index: number) {
    const p = a.points[0];
    if (!p) return;
    const r = badgeRadius(a);
    const surface = cssVar("--dl", "#202020");
    const label = cssVar("--foreground", "#ffffff");

    ctx.save();
    ctx.shadowColor = "rgba(0, 0, 0, 0.35)";
    ctx.shadowBlur = r * 0.5;
    ctx.shadowOffsetY = r * 0.14;
    ctx.beginPath();
    ctx.arc(p.x, p.y, r, 0, Math.PI * 2);
    ctx.fillStyle = surface;
    ctx.fill();
    ctx.restore();

    ctx.fillStyle = label;
    ctx.font = `700 ${r * 1.02}px Geist, Inter, system-ui, sans-serif`;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText(String(a.num ?? index), p.x, p.y + r * 0.02);
}

export function drawAnnotation(ctx: CanvasRenderingContext2D, a: Annotation) {
    ctx.strokeStyle = a.color;
    ctx.fillStyle = a.color;
    ctx.lineWidth = a.size;
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    switch (a.tool) {
        case "pen":
            if (a.points.length < 2) return;
            ctx.beginPath();
            ctx.moveTo(a.points[0].x, a.points[0].y);
            for (let i = 1; i < a.points.length - 1; i++) {
                const mx = (a.points[i].x + a.points[i + 1].x) / 2;
                const my = (a.points[i].y + a.points[i + 1].y) / 2;
                ctx.quadraticCurveTo(a.points[i].x, a.points[i].y, mx, my);
            }
            {
                const last = a.points[a.points.length - 1];
                ctx.lineTo(last.x, last.y);
            }
            ctx.stroke();
            return;
        case "arrow": {
            const [p0, p1] = a.points;
            if (!p1) return;
            const g = arrowGeometry(p0.x, p0.y, p1.x, p1.y, a.size);
            ctx.beginPath();
            ctx.moveTo(p0.x, p0.y);
            ctx.lineTo(g.base.x, g.base.y);
            // Yuvarlak uç, ok başının ucundan taşıp blob yapmasın.
            ctx.lineCap = "butt";
            ctx.stroke();
            ctx.beginPath();
            ctx.fillStyle = a.color;
            const hp = g.points.split(" ").map((s) => s.split(",").map(Number));
            ctx.moveTo(hp[0][0], hp[0][1]);
            ctx.lineTo(hp[1][0], hp[1][1]);
            ctx.lineTo(hp[2][0], hp[2][1]);
            ctx.closePath();
            ctx.fill();
            return;
        }
        case "rect": {
            const [p0, p1] = a.points;
            if (!p1) return;
            ctx.strokeRect(Math.min(p0.x, p1.x), Math.min(p0.y, p1.y), Math.abs(p1.x - p0.x), Math.abs(p1.y - p0.y));
            return;
        }
        case "ellipse": {
            const [p0, p1] = a.points;
            if (!p1) return;
            ctx.beginPath();
            ctx.ellipse((p0.x + p1.x) / 2, (p0.y + p1.y) / 2, Math.abs(p1.x - p0.x) / 2, Math.abs(p1.y - p0.y) / 2, 0, 0, Math.PI * 2);
            ctx.stroke();
            return;
        }
        case "pin":
            return;
    }
}
