// Seasonal decoration on the edge of the message box (ADR 0065): a thin strip of
// snow, grass, leaves or a ribbon on the box's top edge, a few flakes just above it
// and frost on the edges in winter. One shared clock at most 10 frames per second;
// it sleeps when the window is hidden, the box is off screen or no box is mounted.
// Under "reduce motion" one still frame is drawn.

import { FROSTY, occasionFor, type Occasion } from './seasonal';

/** Time between frames: at most 10 frames per second. */
export const FRAME_MS = 100;
/** How far the drawing reaches above the box and past its sides (CSS px). */
export const EDGE_TOP = 80;
export const EDGE_SIDE = 8;

const TAU = Math.PI * 2;
/** Size of the decorations (the "edge" variant is the small one). */
const K = 0.62;
/** Occasions whose small things (grass, eggs, leaves, streamers) are drawn at full size. */
const LARGE: ReadonlySet<Occasion> = new Set<Occasion>(['spring', 'easter', 'summer', 'autumn', 'newyear']);
/** Height of the strip above the box where flakes fall. */
const BAND = 70;

type Ctx = CanvasRenderingContext2D;
type Dyn = (f: Ctx, t: number) => void;
/** One frost needle: x1, y1, x2, y2, width, growth order. */
type Seg = [number, number, number, number, number, number];
type Kind = 'snow' | 'leaf' | 'petal' | 'seed' | 'firefly' | 'confetti';

interface Particle {
  kind: Kind;
  x: number;
  y: number;
  s: number;
  vx: number;
  vy: number;
  amp: number;
  sw: number;
  ph: number;
  rot: number;
  vr: number;
  flip: number;
  vf: number;
  col: string;
  maple: boolean;
}

interface Blade {
  x: number;
  h: number;
  w: number;
  lean: number;
  c: number;
  front: boolean;
  ph: number;
}

const KIND: Record<Occasion, Kind> = {
  winter: 'snow',
  christmas: 'snow',
  newyear: 'confetti',
  spring: 'petal',
  easter: 'petal',
  summer: 'seed',
  autumn: 'leaf',
  independence: 'confetti',
};
const COUNT: Record<Occasion, number> = {
  winter: 12,
  christmas: 10,
  newyear: 6,
  spring: 5,
  easter: 5,
  summer: 4,
  autumn: 4,
  independence: 6,
};

const AUTUMN = ['#c2410c', '#d97706', '#b45309', '#ea580c', '#ca8a04', '#9a3412', '#a16207', '#dc2626', '#eab308'];
const BLOSSOM = ['#fbcfe8', '#f9a8d4', '#f5d0fe', '#fda4af'];
const PASTEL = ['#fde68a', '#bbf7d0', '#c4b5fd', '#fbcfe8', '#bae6fd'];
const SPRING = ['#15803d', '#16a34a', '#22c55e', '#4ade80', '#65a30d'];
const SUMMER = ['#4d7c0f', '#65a30d', '#84cc16', '#a3a635', '#ca8a04', '#3f6212'];
const DRY = ['#a16207', '#92400e', '#a8a29e', '#78716c'];
const EGGS = ['#b91c1c', '#7e22ce', '#1d4ed8', '#ca8a04', '#15803d', '#ea580c'];
const BULBS = ['239,68,68', '245,158,11', '34,197,94', '59,130,246', '253,230,138'];

function rng(seed: number): () => number {
  let a = seed;
  return () => {
    a |= 0;
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function hash(s: string): number {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 16777619);
  return h >>> 0;
}

function pick<T>(list: readonly T[], r: () => number = Math.random): T {
  return list[Math.floor(r() * list.length)] as T;
}

/* ---------- sprites and shapes, made once ---------- */

const sprites = new Map<string, HTMLCanvasElement>();

function glow(rgb: string, hard = 0.15, size = 32): HTMLCanvasElement {
  const key = `g${rgb}/${hard}/${size}`;
  let c = sprites.get(key);
  if (c) return c;
  c = document.createElement('canvas');
  c.width = c.height = size;
  const g = c.getContext('2d');
  if (g) {
    const r = size / 2;
    const gr = g.createRadialGradient(r, r, 0, r, r, r);
    gr.addColorStop(0, `rgba(${rgb},1)`);
    gr.addColorStop(hard, `rgba(${rgb},.85)`);
    gr.addColorStop(1, `rgba(${rgb},0)`);
    g.fillStyle = gr;
    g.fillRect(0, 0, size, size);
  }
  sprites.set(key, c);
  return c;
}

function star(rgb: string): HTMLCanvasElement {
  const key = `s${rgb}`;
  let c = sprites.get(key);
  if (c) return c;
  c = document.createElement('canvas');
  c.width = c.height = 32;
  const g = c.getContext('2d');
  if (g) {
    g.drawImage(glow(rgb, 0.05), 8, 8, 16, 16);
    g.fillStyle = `rgba(${rgb},1)`;
    g.beginPath();
    const pts: [number, number][] = [[16, 0], [17.4, 14.6], [32, 16], [17.4, 17.4], [16, 32], [14.6, 17.4], [0, 16], [14.6, 14.6]];
    for (const [x, y] of pts) g.lineTo(x, y);
    g.closePath();
    g.fill();
  }
  sprites.set(key, c);
  return c;
}

interface Shapes {
  oval: Path2D;
  maple: Path2D;
  petal: Path2D;
  egg: Path2D;
}
let shapeCache: Shapes | null = null;

function shapes(): Shapes {
  if (shapeCache) return shapeCache;
  const maple = new Path2D();
  for (let i = 0; i <= 90; i++) {
    const a = (i / 90) * TAU;
    const r = 0.42 + 0.58 * Math.pow(Math.abs(Math.cos(a * 2.5)), 1.7);
    if (i) maple.lineTo(Math.sin(a) * r, -Math.cos(a) * r);
    else maple.moveTo(Math.sin(a) * r, -Math.cos(a) * r);
  }
  maple.closePath();
  shapeCache = {
    oval: new Path2D('M0,-1 C0.62,-0.7 0.62,0.55 0,1 C-0.62,0.55 -0.62,-0.7 0,-1Z'),
    maple,
    petal: new Path2D('M0,-0.7 L0.28,-1 C0.85,-0.7 0.7,0.5 0,1 C-0.7,0.5 -0.85,-0.7 -0.28,-1Z'),
    egg: new Path2D('M0,-1 C0.55,-1 0.8,-0.2 0.75,0.3 C0.72,0.75 0.4,1 0,1 C-0.4,1 -0.72,0.75 -0.75,0.3 C-0.8,-0.2 -0.55,-1 0,-1Z'),
  };
  return shapeCache;
}

function makeEgg(s: number, col: string, pattern: number, dpr: number): HTMLCanvasElement {
  const c = document.createElement('canvas');
  c.width = Math.ceil(s * 1.7 * dpr);
  c.height = Math.ceil(s * 2.1 * dpr);
  const g = c.getContext('2d');
  if (!g) return c;
  g.setTransform(dpr * s, 0, 0, dpr * s, c.width / 2, c.height / 2);
  g.clip(shapes().egg);
  g.fillStyle = col;
  g.fillRect(-1, -1, 2, 2);
  g.strokeStyle = g.fillStyle = '#fff7d6';
  g.lineWidth = 0.08;
  g.beginPath();
  if (pattern === 0) {
    for (const y of [-0.35, 0.35]) {
      g.moveTo(-1, y);
      g.lineTo(1, y);
    }
    for (let i = 0; i <= 10; i++) g.lineTo(-1 + i * 0.2, i % 2 ? -0.15 : 0.15);
    g.stroke();
  } else if (pattern === 1) {
    for (let y = -0.7; y <= 0.8; y += 0.3) for (let x = -0.8; x <= 0.8; x += 0.28) g.rect(x, y, 0.1, 0.1);
    g.fill();
  } else {
    for (const y0 of [-0.45, 0, 0.45]) {
      g.moveTo(-1, y0);
      for (let i = 0; i <= 40; i++) g.lineTo(-1 + i * 0.05, y0 + Math.sin((-1 + i * 0.05) * 12) * 0.07);
    }
    g.stroke();
  }
  const sh = g.createRadialGradient(-0.3, -0.45, 0.05, 0, 0, 1.1);
  sh.addColorStop(0, 'rgba(255,255,255,.45)');
  sh.addColorStop(0.45, 'rgba(255,255,255,0)');
  sh.addColorStop(1, 'rgba(0,0,0,.35)');
  g.fillStyle = sh;
  g.fillRect(-1, -1, 2, 2);
  return c;
}

type FlowerKind = 'daisy' | 'tulip' | 'forget' | 'poppy' | 'cornflower' | 'wheat';

const FLOWER: Record<FlowerKind, (f: Ctx, x: number, y: number, s: number, ph: number, dark: boolean) => void> = {
  daisy(f, x, y, s, ph, dark) {
    f.fillStyle = '#ffffff';
    f.strokeStyle = 'rgba(148,163,184,.5)';
    f.lineWidth = 0.4;
    for (let i = 0; i < 8; i++) {
      const a = (i / 8) * TAU + ph;
      f.beginPath();
      f.ellipse(x + Math.cos(a) * 2 * s, y + Math.sin(a) * 2 * s, 1.5 * s, 0.65 * s, a, 0, TAU);
      f.fill();
      if (!dark) f.stroke();
    }
    f.fillStyle = '#facc15';
    f.beginPath();
    f.arc(x, y, 1.2 * s, 0, TAU);
    f.fill();
  },
  tulip(f, x, y, s, ph) {
    f.fillStyle = pick(['#ef4444', '#f472b6', '#facc15'], () => (Math.floor(ph) % 3) / 3);
    f.beginPath();
    f.moveTo(x - 2.3 * s, y - 4.2 * s);
    f.lineTo(x - 1.1 * s, y - 2.6 * s);
    f.lineTo(x, y - 4.4 * s);
    f.lineTo(x + 1.1 * s, y - 2.6 * s);
    f.lineTo(x + 2.3 * s, y - 4.2 * s);
    f.quadraticCurveTo(x + 2.6 * s, y + 0.5 * s, x, y + 0.4 * s);
    f.quadraticCurveTo(x - 2.6 * s, y + 0.5 * s, x - 2.3 * s, y - 4.2 * s);
    f.fill();
  },
  forget(f, x, y, s) {
    f.fillStyle = '#60a5fa';
    for (let i = 0; i < 5; i++) {
      const a = (i / 5) * TAU;
      f.beginPath();
      f.arc(x + Math.cos(a) * 1.3 * s, y + Math.sin(a) * 1.3 * s, 1.05 * s, 0, TAU);
      f.fill();
    }
    f.fillStyle = '#fde047';
    f.beginPath();
    f.arc(x, y, 0.6 * s, 0, TAU);
    f.fill();
  },
  poppy(f, x, y, s) {
    for (const [a, col] of [[0.4, '#b91c1c'], [2.0, '#b91c1c'], [3.5, '#dc2626'], [5.2, '#dc2626']] as const) {
      f.fillStyle = col;
      f.beginPath();
      f.arc(x + Math.cos(a) * 1.2 * s, y - 1 + Math.sin(a) * 1.2 * s, 2.2 * s, 0, TAU);
      f.fill();
    }
    f.fillStyle = '#1f2937';
    f.beginPath();
    f.arc(x, y - 1, 0.9 * s, 0, TAU);
    f.fill();
  },
  cornflower(f, x, y, s) {
    f.fillStyle = '#2563eb';
    f.beginPath();
    for (let i = 0; i < 9; i++) {
      const a = (i / 9) * TAU;
      f.moveTo(x, y);
      f.lineTo(x + Math.cos(a - 0.25) * 3 * s, y + Math.sin(a - 0.25) * 3 * s);
      f.lineTo(x + Math.cos(a + 0.25) * 3 * s, y + Math.sin(a + 0.25) * 3 * s);
    }
    f.fill();
    f.fillStyle = '#1e3a8a';
    f.beginPath();
    f.arc(x, y, 0.9 * s, 0, TAU);
    f.fill();
  },
  wheat(f, x, y, s) {
    f.fillStyle = '#d4a017';
    for (let i = 0; i < 6; i++) {
      const sd = i % 2 ? 1 : -1;
      f.beginPath();
      f.ellipse(x + sd * 0.8 * s, y + i * 1.3 * s - 1, 0.8 * s, 1.4 * s, sd * 0.4, 0, TAU);
      f.fill();
    }
  },
};

/* ---------- shared clock ---------- */

const live = new Set<EdgeEffect>();
let timer: ReturnType<typeof setTimeout> | null = null;
let next = 0;
let listening = false;

function reducedMotion(): boolean {
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

function loop(): void {
  const now = performance.now();
  next += FRAME_MS;
  if (next < now - FRAME_MS) next = now;
  for (const e of live) e.tick();
  timer = setTimeout(loop, Math.max(0, next - performance.now()));
}

function startClock(): void {
  if (timer !== null || live.size === 0 || document.hidden || reducedMotion()) return;
  next = performance.now();
  timer = setTimeout(loop, FRAME_MS);
}

function stopClock(): void {
  if (timer !== null) clearTimeout(timer);
  timer = null;
}

function listenOnce(): void {
  if (listening) return;
  listening = true;
  document.addEventListener('visibilitychange', () => (document.hidden ? stopClock() : startClock()));
  window.matchMedia('(prefers-reduced-motion: reduce)').addEventListener('change', () => {
    stopClock();
    for (const e of live) e.reset();
    startClock();
  });
}

/* ---------- one decorated box ---------- */

export interface EdgeParts {
  /** The message box; it gets the decoration. */
  box: HTMLElement;
  /** Canvas over the box's top edge and the strip above it. */
  rim: HTMLCanvasElement;
  /** Canvas inside the box, under its text, for the frost. */
  frost: HTMLCanvasElement;
  /** Called when the frost on the box's edges turns on or off. */
  onFrost: (on: boolean) => void;
}

export class EdgeEffect {
  private readonly rim: Ctx;
  private readonly fr: Ctx;
  private readonly resize: ResizeObserver;
  private readonly seen: IntersectionObserver;
  private visible = true;
  private occ: Occasion = 'winter';
  private dark = false;
  private t = 0;
  private dpr = 1;
  private W = 0;
  private H = 0;
  private cx = 0;
  private cy = 0;
  private cw = 0;
  private r = 0;
  private capH = 0;
  /** Size of the decorations; grass, flowers and leaves are larger than snow. */
  private k = K;
  private parts: Particle[] = [];
  private dyn: Dyn[] = [];
  private under: HTMLCanvasElement | null = null;
  private over: HTMLCanvasElement | null = null;
  private frostSegs: Seg[] | null = null;
  private frostIdx = 0;
  private frostOrd = 0;
  private frostStep = 1;
  private frostGrown = false;
  private R: () => number = Math.random;
  private ug: Ctx | null = null;
  private og: Ctx | null = null;

  constructor(private readonly p: EdgeParts) {
    const rim = p.rim.getContext('2d');
    const fr = p.frost.getContext('2d');
    if (!rim || !fr) throw new Error('canvas 2d unavailable');
    this.rim = rim;
    this.fr = fr;
    this.resize = new ResizeObserver(() => this.layout());
    this.seen = new IntersectionObserver((e) => (this.visible = e[e.length - 1]?.isIntersecting ?? true));
  }

  start(): void {
    listenOnce();
    live.add(this);
    this.resize.observe(this.p.box);
    this.seen.observe(this.p.box);
    this.reset();
    startClock();
  }

  destroy(): void {
    live.delete(this);
    this.resize.disconnect();
    this.seen.disconnect();
    this.p.onFrost(false);
    if (live.size === 0) stopClock();
  }

  /** Starts over: today's occasion, the current theme, frost growing again. */
  reset(): void {
    this.occ = occasionFor(new Date());
    this.dark = getComputedStyle(document.documentElement).colorScheme.includes('dark');
    this.parts = [];
    this.frostGrown = false;
    this.t = 0;
    this.p.onFrost(FROSTY.has(this.occ));
    this.layout();
  }

  /** Measures the box and redraws what does not move. Flakes keep falling. */
  private layout(): void {
    const box = this.p.box;
    const style = getComputedStyle(box);
    const b = parseFloat(style.borderTopWidth) || 0;
    const w = box.clientWidth;
    const h = box.clientHeight;
    if (!w || !h) return;
    const dpr = (this.dpr = Math.min(2, window.devicePixelRatio || 1));
    this.W = w + 2 * EDGE_SIDE;
    this.H = EDGE_TOP + h;
    this.cx = EDGE_SIDE - b;
    this.cy = EDGE_TOP - b;
    this.cw = w + 2 * b;
    this.r = Math.min(parseFloat(style.borderTopLeftRadius) || 0, (h + 2 * b) / 2);
    this.p.rim.width = Math.round(this.W * dpr);
    this.p.rim.height = Math.round(this.H * dpr);
    this.p.frost.width = Math.round(w * dpr);
    this.p.frost.height = Math.round(h * dpr);
    this.k = LARGE.has(this.occ) ? 1.4 : K;
    this.R = rng(hash(this.occ + (this.dark ? 'd' : 'l') + Math.round(this.cw)));

    this.fr.setTransform(dpr, 0, 0, dpr, 0, 0);
    this.frostSegs = FROSTY.has(this.occ) ? this.genFrost(w, h, Math.max(0, this.r - b)) : null;
    this.frostIdx = 0;
    this.frostOrd = 0;
    if (this.frostGrown || reducedMotion()) this.growFrost(true);

    this.dyn = [];
    this.capH = 0;
    const [under, ug] = this.layer();
    const [over, og] = this.layer();
    this.under = under;
    this.over = over;
    this.ug = ug;
    this.og = og;
    this.buildRim();
    if (this.parts.length === 0) for (let i = 0; i < COUNT[this.occ]; i++) this.parts.push(this.spawn(true));
    this.draw();
  }

  private layer(): [HTMLCanvasElement, Ctx] {
    const c = document.createElement('canvas');
    c.width = Math.max(1, Math.round(this.W * this.dpr));
    c.height = Math.max(1, Math.round(this.H * this.dpr));
    const g = c.getContext('2d') as Ctx;
    g.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    return [c, g];
  }

  /** y of the box's top edge at x, following the rounded corners. */
  private topY(x: number): number {
    const { cx, cy, cw, r } = this;
    let dx = 0;
    if (x < cx + r) dx = cx + r - x;
    else if (x > cx + cw - r) dx = x - (cx + cw - r);
    dx = Math.min(dx, r);
    return cy + r - Math.sqrt(r * r - dx * dx);
  }

  private taper(x: number, len: number): number {
    return Math.max(0, Math.min(1, (x - this.cx) / len, (this.cx + this.cw - x) / len));
  }

  tick(): void {
    if (!this.visible || !this.W) return;
    this.t++;
    if (this.t % 600 === 0 && occasionFor(new Date()) !== this.occ) {
      this.reset();
      return;
    }
    this.parts = this.parts.map((p) => (this.step(p) ? p : this.spawn(false)));
    this.growFrost(false);
    this.draw();
  }

  private draw(): void {
    const { rim: f, W, H, dpr } = this;
    f.setTransform(dpr, 0, 0, dpr, 0, 0);
    f.clearRect(0, 0, W, H);
    for (const p of this.parts) this.drawParticle(f, p);
    if (this.under) f.drawImage(this.under, 0, 0, W, H);
    for (const d of this.dyn) d(f, this.t);
    if (this.over) f.drawImage(this.over, 0, 0, W, H);
  }

  /* ----- frost: ice needles growing in from the edges, drawn once ----- */

  private genFrost(w: number, h: number, r: number): Seg[] {
    const R = rng(hash(`frost${Math.round(w)}`));
    const segs: Seg[] = [];
    const edge = 7;
    const corner = 15;
    const branch = (x: number, y: number, ang: number, len: number, depth: number, ord: number, maxR: number, wd: number): void => {
      let gone = 0;
      const step = 2.2;
      while (gone < len) {
        const nx = x + Math.cos(ang) * step;
        const ny = y + Math.sin(ang) * step;
        const ed = Math.min(nx, w - nx, ny, h - ny);
        if (ed < 0 || ed > maxR) break;
        segs.push([x, y, nx, ny, wd, ord]);
        if (depth > 0 && R() < 0.16) {
          const s = R() < 0.5 ? -1 : 1;
          branch(nx, ny, ang + s * (Math.PI / 3) * (0.8 + R() * 0.4), (len - gone) * (0.35 + R() * 0.35), depth - 1, ord + 1, maxR, wd * 0.7);
        } else if (R() < 0.5) {
          const a2 = ang + (R() < 0.5 ? -1 : 1) * (Math.PI / 3);
          const l = 1.2 + R() * 2.4;
          segs.push([nx, ny, nx + Math.cos(a2) * l, ny + Math.sin(a2) * l, wd * 0.55, ord + 1]);
        }
        x = nx;
        y = ny;
        ang += (R() - 0.5) * 0.22;
        gone += step;
        ord++;
      }
    };
    const corners: [number, number, number, number][] = [[r, r, -1, -1], [w - r, r, 1, -1], [r, h - r, -1, 1], [w - r, h - r, 1, 1]];
    for (const [ox, oy, sx, sy] of corners) {
      for (let i = 0; i < 3; i++) {
        const a = Math.atan2(sy, sx) + (R() - 0.5) * 1.3;
        branch(ox + Math.cos(a) * r * 0.92, oy + Math.sin(a) * r * 0.92, a + Math.PI + (R() - 0.5) * 0.9, corner * (1.2 + R() * 1.2), 3, Math.round(R() * 4), corner, 1.1);
      }
    }
    const ord = () => 4 + Math.round(R() * 8);
    for (let x = r; x < w - r; x += 14 + R() * 30) {
      if (R() < 0.55) branch(x, 0.5, Math.PI / 2 + (R() - 0.5) * 1.1, edge * (1 + R()), 2, ord(), edge, 0.9);
      if (R() < 0.55) branch(x, h - 0.5, -Math.PI / 2 + (R() - 0.5) * 1.1, edge * (1 + R()), 2, ord(), edge, 0.9);
    }
    for (let y = r; y < h - r; y += 12 + R() * 16) {
      if (R() < 0.6) branch(0.5, y, (R() - 0.5) * 1.1, edge * (1 + R()), 2, ord(), edge, 0.9);
      if (R() < 0.6) branch(w - 0.5, y, Math.PI + (R() - 0.5) * 1.1, edge * (1 + R()), 2, ord(), edge, 0.9);
    }
    segs.sort((a, c) => a[5] - c[5]);
    this.frostStep = (segs.at(-1)?.[5] ?? 1) / 20;
    const fr = this.fr;
    fr.save();
    fr.setTransform(1, 0, 0, 1, 0, 0);
    fr.clearRect(0, 0, this.p.frost.width, this.p.frost.height);
    fr.restore();
    return segs;
  }

  private growFrost(all: boolean): void {
    const segs = this.frostSegs;
    if (!segs) return;
    const target = all ? Infinity : (this.frostOrd += this.frostStep);
    const g = this.fr;
    const col = this.dark ? '214,232,250' : '112,158,201';
    g.lineCap = 'round';
    let i = this.frostIdx;
    for (let s = segs[i]; s && s[5] <= target; s = segs[i]) {
      g.strokeStyle = `rgba(${col},${(0.3 + 0.45 * Math.min(1, s[4])).toFixed(2)})`;
      g.lineWidth = s[4];
      g.beginPath();
      g.moveTo(s[0], s[1]);
      g.lineTo(s[2], s[3]);
      g.stroke();
      i++;
    }
    this.frostIdx = i;
    if (i >= segs.length) {
      this.frostSegs = null; // finished: never drawn again
      this.frostGrown = true;
    }
  }

  /* ----- what sits on the top edge ----- */

  private buildRim(): void {
    switch (this.occ) {
      case 'winter':
        this.snowCap(6 * this.k);
        break;
      case 'christmas':
        this.snowCap(6 * this.k);
        this.lights();
        this.tree();
        break;
      case 'newyear':
        this.snowCap(3.5 * this.k);
        this.streamers();
        this.sparkles();
        break;
      case 'spring': {
        const front = this.grass(SPRING, 1);
        this.flowers(['daisy', 'daisy', 'tulip', 'forget', 'forget']);
        front();
        break;
      }
      case 'easter': {
        const front = this.grass(SPRING, 1);
        this.flowers(['daisy', 'forget']);
        this.eggs();
        front();
        break;
      }
      case 'summer': {
        const front = this.grass(SUMMER, 1.35);
        this.flowers(['poppy', 'poppy', 'cornflower', 'wheat', 'wheat', 'daisy']);
        front();
        break;
      }
      case 'autumn':
        this.leafPile();
        this.chestnuts();
        this.grass(DRY, 0.8, 0.3)();
        break;
      case 'independence':
        this.ribbon();
        this.rosette();
        break;
    }
  }

  private snowCap(thick: number): void {
    const g = this.ug as Ctx;
    const { cx, cw, R, dark } = this;
    const a = R() * 6;
    const b = R() * 6;
    const c = R() * 6;
    const pts: [number, number, number][] = [];
    for (let x = cx + 3; x <= cx + cw - 3; x += 3) {
      const wave = 1 + 0.35 * Math.sin(x * 0.045 + a) + 0.22 * Math.sin(x * 0.11 + b) + 0.12 * Math.sin(x * 0.29 + c);
      pts.push([x, this.topY(x), thick * wave * Math.pow(this.taper(x, 46), 0.7)]);
    }
    const edge = (lift: number) => {
      g.beginPath();
      pts.forEach(([x, y, h], i) => (i ? g.lineTo(x, y - h + lift) : g.moveTo(x, y - h + lift)));
    };
    g.save();
    edge(0);
    for (const [x, y] of [...pts].reverse()) g.lineTo(x, y + 1.2);
    g.closePath();
    const gr = g.createLinearGradient(0, this.cy - thick * 1.6, 0, this.cy + 2);
    gr.addColorStop(0, dark ? '#f8fbff' : '#ffffff');
    gr.addColorStop(1, dark ? '#c3d3e5' : '#c3d6ea');
    g.shadowColor = dark ? 'rgba(0,0,0,.5)' : 'rgba(30,58,95,.2)';
    g.shadowBlur = 4;
    g.shadowOffsetY = 1.5;
    g.fillStyle = gr;
    g.fill();
    g.restore();
    if (!dark) {
      edge(0);
      g.strokeStyle = 'rgba(120,154,192,.75)';
      g.lineWidth = 0.9;
      g.stroke();
    }
    edge(1);
    g.strokeStyle = 'rgba(255,255,255,.9)';
    g.lineWidth = 1;
    g.stroke();
    this.capH = thick;
    const glints = Array.from({ length: Math.round(cw / 36) }, () => {
      const p = pick(pts, R);
      return { x: p[0], y: p[1] - p[2] * (0.3 + R() * 0.6), ph: R() * TAU, sp: 0.12 + R() * 0.2 };
    });
    const spr = star(dark ? '255,255,255' : '120,170,220');
    this.dyn.push((f, t) => {
      for (const s of glints) {
        const v = Math.sin(t * s.sp + s.ph);
        if (v < 0.55) continue;
        const z = (3 * thick * (v - 0.4)) / 6;
        f.globalAlpha = Math.min(1, (v - 0.55) * 2.5);
        f.drawImage(spr, s.x - z, s.y - z, z * 2, z * 2);
      }
      f.globalAlpha = 1;
    });
  }

  private lights(): void {
    const { cx, cw, R } = this;
    const x0 = cx + 14;
    const x1 = cx + cw - 14;
    const n = Math.max(2, Math.round((x1 - x0) / (62 * this.k)));
    const sag = 4.2 * this.k;
    const wire: [number, number][] = [];
    const bulbs: { x: number; y: number; c: number; ph: number }[] = [];
    const at = (x: number, u: number) => this.topY(x) + 0.5 + sag * 4 * u * (1 - u);
    for (let s = 0; s < n; s++) {
      const a = x0 + ((x1 - x0) * s) / n;
      const b = x0 + ((x1 - x0) * (s + 1)) / n;
      for (let u = 0; u <= 1.001; u += 0.05) wire.push([a + (b - a) * u, at(a + (b - a) * u, u)]);
      for (const u of [0.2, 0.5, 0.8]) bulbs.push({ x: a + (b - a) * u, y: at(a + (b - a) * u, u), c: bulbs.length % BULBS.length, ph: R() * TAU });
    }
    const L = 3.2 * this.k;
    this.dyn.push((f, t) => {
      f.strokeStyle = this.dark ? '#64748b' : '#334155';
      f.lineWidth = 0.9;
      f.beginPath();
      wire.forEach(([x, y], i) => (i ? f.lineTo(x, y) : f.moveTo(x, y)));
      f.stroke();
      for (const b of bulbs) {
        const on = 0.5 + 0.5 * Math.sin(t * 0.3 + b.ph);
        const m = 0.5 + 0.5 * on;
        const rgb = BULBS[b.c] as string;
        f.globalAlpha = on * (this.dark ? 0.9 : 0.55);
        f.drawImage(glow(rgb, 0.1), b.x - 7 * this.k, b.y + L * 0.7 - 7 * this.k, 14 * this.k, 14 * this.k);
        f.globalAlpha = 1;
        f.fillStyle = '#1f2937';
        f.fillRect(b.x - 0.9 * this.k, b.y, 1.8 * this.k, 1.4 * this.k);
        const [r, g, bl] = rgb.split(',').map((v) => Math.round(Number(v) * m));
        f.fillStyle = `rgb(${r},${g},${bl})`;
        f.beginPath();
        f.ellipse(b.x, b.y + 1.3 * this.k + L * 0.5, 1.4 * this.k, L * 0.6, 0, 0, TAU);
        f.fill();
      }
    });
  }

  private tree(): void {
    const g = this.og as Ctx;
    const R = this.R;
    const h = 30 * this.k;
    const x = this.cx + this.cw - h * 0.55 - 16;
    const base = this.topY(x) - this.capH * 0.5;
    const hw0 = h * 0.31;
    g.fillStyle = '#7c3f12';
    g.fillRect(x - h * 0.04, base - h * 0.13, h * 0.08, h * 0.13);
    for (let i = 3; i >= 0; i--) {
      const yt = base - h + i * h * 0.19;
      const yb = yt + h * 0.33;
      const hw = hw0 * (0.35 + (0.65 * (i + 1)) / 4);
      const n = Math.max(4, Math.round(hw / 6) * 2);
      g.beginPath();
      g.moveTo(x, yt);
      g.quadraticCurveTo(x + hw * 0.45, yt + (yb - yt) * 0.55, x + hw, yb);
      for (let j = 1; j <= n; j++) g.lineTo(x + hw - (2 * hw * j) / n, j % 2 ? yb - Math.min(3, h * 0.04) : yb);
      g.quadraticCurveTo(x - hw * 0.45, yt + (yb - yt) * 0.55, x, yt);
      const gr = g.createLinearGradient(x - hw, 0, x + hw, 0);
      gr.addColorStop(0, '#2f8f4e');
      gr.addColorStop(0.5, '#166534');
      gr.addColorStop(1, '#0f3f24');
      g.fillStyle = gr;
      g.fill();
      if (i > 0) {
        const bx = x + (R() * 2 - 1) * hw * 0.62;
        const by = yb - h * 0.06 - R() * h * 0.05;
        g.fillStyle = pick(['#dc2626', '#eab308', '#7e22ce', '#2563eb'], R);
        g.beginPath();
        g.arc(bx, by, h * 0.045, 0, TAU);
        g.fill();
      }
    }
    const sy = base - h - h * 0.02;
    const sr = h * 0.08;
    this.dyn.push((f, t) => {
      f.globalAlpha = (0.55 + 0.45 * Math.sin(t * 0.25)) * (this.dark ? 0.9 : 0.6);
      f.drawImage(glow('250,204,21', 0.1), x - sr * 2.6, sy - sr * 2.6, sr * 5.2, sr * 5.2);
      f.globalAlpha = 1;
      f.fillStyle = '#facc15';
      f.beginPath();
      for (let i = 0; i < 10; i++) {
        const rr = i % 2 ? sr * 0.45 : sr;
        const an = -Math.PI / 2 + (i * Math.PI) / 5;
        f.lineTo(x + Math.cos(an) * rr, sy + Math.sin(an) * rr);
      }
      f.closePath();
      f.fill();
    });
  }

  private streamers(): void {
    const g = this.ug as Ctx;
    const { R } = this;
    const cols = ['#eab308', '#7e22ce', '#94a3b8'];
    g.lineCap = 'round';
    g.lineWidth = 1.3 * Math.sqrt(this.k);
    for (let i = 0; i < 5; i++) {
      const x = this.cx + 30 + ((this.cw - 90) * (i + R() * 0.7)) / 5;
      const ph = R() * TAU;
      g.strokeStyle = cols[i % cols.length] as string;
      g.beginPath();
      for (let u = 0; u <= 1.0001; u += 0.02) {
        const px = x + u * 30 * this.k + 3 * this.k * Math.sin(u * 16 + ph);
        const py = this.topY(x + u * 30 * this.k) - this.capH * 1.1 - 3 * this.k * (0.5 + 0.5 * Math.cos(u * 16 + ph));
        if (u) g.lineTo(px, py);
        else g.moveTo(px, py);
      }
      g.stroke();
    }
  }

  private sparkles(): void {
    const { R } = this;
    const list = Array.from({ length: 6 }, () => {
      const x = this.cx + 20 + R() * (this.cw - 40);
      return { x, y: this.topY(x) - this.capH - (3 + R() * 18) * this.k, ph: R() * TAU, sp: 0.2 + R() * 0.25 };
    });
    this.dyn.push((f, t) => {
      const spr = star(this.dark ? '250,204,21' : '202,138,4');
      for (const s of list) {
        const v = Math.sin(t * s.sp + s.ph);
        if (v < 0.3) continue;
        const z = 5 * this.k * (v - 0.2);
        f.drawImage(spr, s.x - z, s.y - z, z * 2, z * 2);
      }
    });
  }

  /** Grass blades swaying in a slow wind; returns a function that adds the front blades. */
  private grass(pal: string[], hMul: number, dens = 1): () => void {
    const { R, cx, cw } = this;
    const step = 4.2 / dens;
    const blades: Blade[] = [];
    for (let x = cx + 6; x < cx + cw - 6; x += step * (0.6 + R() * 0.8)) {
      const tp = this.taper(x, 50);
      if (tp <= 0.05) continue;
      const h = this.k * hMul * (4 + R() * R() * 13 + (R() < 0.08 ? 6 : 0)) * (0.35 + 0.65 * tp);
      blades.push({ x, h, w: (1.1 + R() * 1.3) * Math.sqrt(this.k), lean: (R() - 0.5) * h * 0.5, c: Math.floor(R() * pal.length), front: R() < 0.28, ph: R() * TAU });
    }
    const draw = (f: Ctx, t: number, front: boolean) => {
      for (let ci = 0; ci < pal.length; ci++) {
        f.beginPath();
        for (const b of blades) {
          if (b.c !== ci || b.front !== front) continue;
          const base = this.topY(b.x) + 1.5;
          const sw = this.sway(b.x, b.h, b.ph, t);
          const mx = b.x + (b.lean + sw) * 0.35;
          f.moveTo(b.x - b.w / 2, base);
          f.quadraticCurveTo(mx - b.w * 0.15, base - b.h * 0.55, b.x + b.lean + sw, base - b.h);
          f.quadraticCurveTo(mx + b.w * 0.15, base - b.h * 0.55, b.x + b.w / 2, base);
          f.closePath();
        }
        f.fillStyle = pal[ci] as string;
        f.fill();
      }
    };
    this.dyn.push((f, t) => draw(f, t, false));
    return () => this.dyn.push((f, t) => draw(f, t, true));
  }

  private sway(x: number, h: number, ph: number, t: number): number {
    return Math.sin(t * 0.16 - x * 0.012) * h * 0.14 + Math.sin(t * 0.41 + ph) * h * 0.035;
  }

  private flowers(types: FlowerKind[]): void {
    const { R } = this;
    const n = 5;
    const fl = Array.from({ length: n }, (_, i) => ({
      x: this.cx + 40 + ((this.cw - 80) * (i + R() * 0.8)) / n,
      type: pick(types, R),
      h: this.k * (9 + R() * 9),
      ph: R() * TAU,
      lean: (R() - 0.5) * 4,
      s: this.k * (0.85 + R() * 0.4),
    }));
    this.dyn.push((f, t) => {
      for (const q of fl) {
        const base = this.topY(q.x) + 1;
        const sw = this.sway(q.x, q.h, q.ph, t);
        const hx = q.x + q.lean + sw;
        const hy = base - q.h;
        f.strokeStyle = '#3f7d2a';
        f.lineWidth = 0.9 * Math.sqrt(this.k);
        f.beginPath();
        f.moveTo(q.x, base);
        f.quadraticCurveTo(q.x + (q.lean + sw) * 0.2, base - q.h * 0.5, hx, hy);
        f.stroke();
        FLOWER[q.type](f, hx, hy, q.s, q.ph, this.dark);
      }
    });
  }

  private eggs(): void {
    const { R } = this;
    const n = 3;
    const eggs = Array.from({ length: n }, (_, i) => {
      const s = this.k * (6 + R() * 2.2);
      return {
        x: this.cx + this.cw * (0.1 + (0.8 * (i + 0.2 + R() * 0.6)) / n),
        s,
        rot: (R() - 0.5) * 0.7,
        spr: makeEgg(s, EGGS[(i * 2 + Math.floor(R() * 3)) % EGGS.length] as string, Math.floor(R() * 3), this.dpr),
      };
    });
    this.dyn.push((f) => {
      for (const e of eggs) {
        f.save();
        f.translate(e.x, this.topY(e.x) + 1 - e.s * 0.72);
        f.rotate(e.rot);
        f.drawImage(e.spr, -e.s * 0.85, -e.s * 1.05, e.s * 1.7, e.s * 2.1);
        f.restore();
      }
    });
  }

  private leafPile(): void {
    const g = this.ug as Ctx;
    const { R, cx, cw } = this;
    const sh = shapes();
    const leaves: { x: number; y: number; s: number; rot: number; col: string; maple: boolean; sx: number }[] = [];
    for (let i = 0; i < 16; i++) {
      const x = cx + 30 + R() * (cw - 60);
      const s = this.k * (3.6 + R() * 2.4);
      leaves.push({ x, y: this.topY(x) - R() * s * 0.5, s, rot: R() * TAU, col: pick(AUTUMN, R), maple: R() < 0.5, sx: 0.6 + R() * 0.4 });
    }
    leaves.sort((a, b) => b.y - a.y);
    for (const l of leaves) {
      g.save();
      g.translate(l.x, l.y);
      g.rotate(l.rot);
      g.scale(l.s * l.sx, l.s);
      g.fillStyle = l.col;
      g.fill(l.maple ? sh.maple : sh.oval);
      g.strokeStyle = 'rgba(60,20,0,.35)';
      g.lineWidth = 0.7 / l.s;
      g.beginPath();
      g.moveTo(0, -0.8);
      g.lineTo(0, 1.15);
      g.stroke();
      g.restore();
    }
  }

  private chestnuts(): void {
    const g = this.ug as Ctx;
    const x = this.cx + 50 + this.R() * (this.cw - 100);
    const r = 2.8 * this.k;
    const y = this.topY(x) - r * 0.8;
    const gr = g.createRadialGradient(x - r * 0.35, y - r * 0.4, r * 0.1, x, y, r);
    gr.addColorStop(0, '#b45309');
    gr.addColorStop(1, '#431407');
    g.fillStyle = gr;
    g.beginPath();
    g.arc(x, y, r, 0, TAU);
    g.fill();
    g.fillStyle = '#d6b48a';
    g.beginPath();
    g.ellipse(x, y + r * 0.6, r * 0.65, r * 0.35, 0, 0, TAU);
    g.fill();
  }

  private ribbon(): void {
    const x0 = this.cx + 26 * this.k;
    const x1 = this.cx + this.cw - 18;
    const bw = 5 * this.k;
    this.dyn.push((f, t) => {
      const top: [number, number][] = [];
      for (let x = x0; x < x1; x += 2) {
        const u = (x - x0) / (x1 - x0);
        const amp = 3 * this.k * Math.min(1, u * 4) * Math.min(1, (1 - u) * 6);
        const ph = x * 0.03 - t * 0.22;
        const yc = this.topY(x) - bw * 0.6 - 1.5 - Math.sin(ph) * amp;
        const sh = 0.82 + 0.18 * Math.cos(ph + 0.6);
        const w = Math.round(255 * sh);
        f.fillStyle = `rgb(${w},${w},${w})`;
        f.fillRect(x, yc - bw / 2, 2.6, bw / 2);
        f.fillStyle = `rgb(${Math.round(220 * sh)},${Math.round(20 * sh)},${Math.round(60 * sh)})`;
        f.fillRect(x, yc, 2.6, bw / 2);
        top.push([x, yc - bw / 2]);
      }
      if (!this.dark) {
        f.lineWidth = 0.7;
        f.strokeStyle = 'rgba(148,163,184,.7)';
        f.beginPath();
        top.forEach(([x, y], i) => (i ? f.lineTo(x, y) : f.moveTo(x, y)));
        f.stroke();
      }
    });
  }

  private rosette(): void {
    const g = this.og as Ctx;
    const R0 = 6 * this.k;
    const x = this.cx + 14 * this.k;
    const y = this.topY(x) - R0 * 0.6;
    for (const [s, col] of [[-1, '#dc143c'], [1, '#f8fafc']] as const) {
      g.fillStyle = col;
      g.beginPath();
      g.moveTo(x, y);
      g.lineTo(x + s * R0 * 0.9, y + R0 * 2);
      g.lineTo(x + s * R0 * 0.45, y + R0 * 1.7);
      g.lineTo(x + s * R0 * 0.1, y + R0 * 2.1);
      g.closePath();
      g.fill();
    }
    const disc = (rr: number, col: string, folds: number) => {
      g.beginPath();
      for (let i = 0; i <= 120; i++) {
        const a = (i / 120) * TAU;
        const q = rr * (1 + 0.07 * Math.sin(a * folds));
        g.lineTo(x + Math.cos(a) * q, y + Math.sin(a) * q);
      }
      g.closePath();
      g.fillStyle = col;
      g.fill();
    };
    disc(R0, '#dc143c', 28);
    disc(R0 * 0.66, '#ffffff', 20);
    disc(R0 * 0.32, '#dc143c', 12);
  }

  /* ----- flakes, petals and leaves in the strip above the box ----- */

  private spawn(initial: boolean): Particle {
    const R = Math.random;
    let kind = KIND[this.occ];
    if (this.occ === 'summer' && this.dark && R() < 0.45) kind = 'firefly';
    const x0 = this.cx + 20;
    const x1 = this.cx + this.cw - 20;
    const y0 = this.cy - BAND;
    const p: Particle = {
      kind,
      x: x0 + R() * (x1 - x0),
      y: initial ? y0 + R() * BAND : y0 - R() * 10,
      s: 1,
      vx: 0,
      vy: 0,
      amp: 0,
      sw: 0.05 + R() * 0.12,
      ph: R() * TAU,
      rot: R() * TAU,
      vr: 0,
      flip: R() * 6,
      vf: 0,
      col: '',
      maple: R() < 0.5,
    };
    switch (kind) {
      case 'snow':
        Object.assign(p, { s: (0.9 + R() * 1.6) * 0.8, vy: 0.7 + R() * 0.9, vx: (R() - 0.5) * 0.25, amp: 0.25 + R() * 0.3 });
        break;
      case 'leaf':
        Object.assign(p, { s: 4 + R() * 3.5, vy: 0.9 + R(), vx: 0.35 + R() * 0.5, amp: 1.2 + R() * 1.3, vr: (R() - 0.5) * 0.35, col: pick(AUTUMN), vf: 0.15 + R() * 0.3 });
        break;
      case 'petal':
        Object.assign(p, { s: 2.2 + R() * 2, vy: 0.6 + R() * 0.7, vx: 0.3 + R() * 0.5, amp: 0.8 + R() * 0.8, vr: (R() - 0.5) * 0.3, col: pick(this.occ === 'easter' ? PASTEL : BLOSSOM), vf: 0.2 + R() * 0.3 });
        break;
      case 'seed':
        Object.assign(p, { s: 3.5 + R() * 2.5, vy: -(0.05 + R() * 0.3), vx: 0.4 + R() * 0.6, amp: 0.4 });
        if (!initial) {
          p.x = x0;
          p.y = y0 + 20 + R() * (BAND - 20);
        }
        break;
      case 'firefly':
        Object.assign(p, { s: 1, vy: (R() - 0.5) * 0.3, vx: (R() - 0.5) * 0.5, amp: 0.5, y: y0 + 20 + R() * (BAND - 20) });
        break;
      case 'confetti':
        Object.assign(p, {
          s: 2.5 + R() * 2.5,
          vy: 0.8 + R() * 0.8,
          vx: (R() - 0.5) * 0.4,
          amp: 0.6,
          vr: (R() - 0.5) * 0.5,
          vf: 0.3 + R() * 0.4,
          col: this.occ === 'independence' ? pick(['#dc143c', '#ffffff']) : pick(['#eab308', '#c084fc', '#f472b6', this.dark ? '#e2e8f0' : '#94a3b8']),
        });
        break;
    }
    return p;
  }

  /** Moves a particle; false when it landed on the box or left the strip. */
  private step(p: Particle): boolean {
    p.x += p.vx + Math.sin(this.t * p.sw + p.ph) * p.amp;
    p.y += p.vy;
    p.rot += p.vr;
    p.flip += p.vf;
    const over = p.x > this.cx + 4 && p.x < this.cx + this.cw - 4;
    if (!over || p.y < this.cy - BAND - 20) return false;
    if (p.vy > 0 && p.y > this.topY(p.x) - this.capH * 0.6) return false;
    return !(p.kind === 'firefly' && p.y > this.cy);
  }

  private drawParticle(c: Ctx, p: Particle): void {
    const a = Math.min(1, (p.y - (this.cy - BAND)) / 25);
    if (a <= 0) return;
    c.globalAlpha = a;
    const sh = shapes();
    switch (p.kind) {
      case 'snow': {
        const r = p.s * 1.6;
        c.drawImage(glow(this.dark ? '241,245,249' : '140,178,218', 0.45), p.x - r, p.y - r, r * 2, r * 2);
        break;
      }
      case 'leaf':
      case 'petal':
        c.save();
        c.translate(p.x, p.y);
        c.rotate(p.rot);
        c.scale(p.s * (0.3 + 0.7 * Math.abs(Math.cos(p.flip))), p.s);
        c.fillStyle = p.col;
        c.fill(p.kind === 'petal' ? sh.petal : p.maple ? sh.maple : sh.oval);
        c.restore();
        break;
      case 'seed': {
        c.save();
        c.translate(p.x, p.y);
        c.rotate(Math.sin(this.t * 0.1 + p.ph) * 0.4);
        c.strokeStyle = this.dark ? 'rgba(241,245,249,.85)' : 'rgba(100,116,139,.75)';
        c.lineWidth = 0.6;
        c.beginPath();
        c.moveTo(0, 0);
        c.lineTo(0, p.s);
        for (let i = 0; i < 7; i++) {
          const an = -Math.PI / 2 + (i - 3) * 0.42;
          c.moveTo(0, 0);
          c.lineTo(Math.cos(an) * p.s * 0.8, Math.sin(an) * p.s * 0.8);
        }
        c.stroke();
        c.restore();
        break;
      }
      case 'firefly':
        c.globalAlpha = a * Math.max(0, Math.sin(this.t * 0.2 + p.ph));
        c.drawImage(glow('190,242,100', 0.12), p.x - 4, p.y - 4, 8, 8);
        break;
      case 'confetti':
        c.save();
        c.translate(p.x, p.y);
        c.rotate(p.rot);
        c.scale(1, Math.cos(p.flip));
        c.fillStyle = p.col;
        c.fillRect(-p.s / 2, -p.s / 4, p.s, p.s / 2);
        if (p.col === '#ffffff' && !this.dark) {
          c.strokeStyle = '#cbd5e1';
          c.lineWidth = 0.6;
          c.strokeRect(-p.s / 2, -p.s / 4, p.s, p.s / 2);
        }
        c.restore();
        break;
    }
    c.globalAlpha = 1;
  }
}
