<script lang="ts" module>
  // The beak grows out of the box with the very same edges: panel, dark
  // outline, thin light edge and (some notices) a coloured inner frame. They
  // are worked out together, pixel by pixel, so all of them follow its steps
  // evenly and both halves mirror each other.
  const HALF = [7, 5, 3, 1]; // half its width, every STEP pixels outwards
  const STEP = 2;
  const LINE = 3; // like --px
  const HALO = 2; // like --halo-w
  const FRAME = 2; // like --box-inset
  const DEPTH = HALF.length * STEP;
  /** From its middle to where the box's own straight edge starts again. */
  const REACH = HALF[0] + LINE + HALO;

  type Run = { d: number; s: number; n: number; fill: string };

  /** d: pixels outwards from the box (inside it is negative); s: along it. */
  function draw(): Run[] {
    const panel = (d: number, s: number) =>
      d < 0 || (d < DEPTH && Math.abs(s + 0.5) < HALF[Math.floor(d / STEP)]);
    const near = (test: (d: number, s: number) => boolean, d: number, s: number, r: number) => {
      for (let i = -r; i <= r; i++) if (test(d + i, s) || test(d, s + i)) return true;
      return false;
    };
    const line = (d: number, s: number) => near(panel, d, s, LINE);
    const inner = (d: number, s: number) => {
      for (let i = -FRAME; i <= FRAME; i++) for (let j = -FRAME; j <= FRAME; j++) if (!panel(d + i, s + j)) return false;
      return true;
    };
    const fill = (d: number, s: number) =>
      panel(d, s)
        ? inner(d, s) ? "var(--panel)" : "var(--box-frame, var(--panel))"
        : line(d, s) ? "var(--line)" : near(line, d, s, HALO) ? "var(--halo)" : "";

    const runs: Run[] = [];
    for (let d = -FRAME; d < DEPTH + LINE + HALO; d++)
      for (let s = -REACH; s < REACH; s++) {
        const f = fill(d, s);
        const last = runs[runs.length - 1];
        if (!f) continue;
        if (last && last.d === d && last.fill === f && last.s + last.n === s) last.n++;
        else runs.push({ d, s, n: 1, fill: f });
      }
    return runs;
  }
  const RUNS = draw();
</script>

<script lang="ts">
  import type { Tail } from "./app.svelte";

  // The comic bubble's beak: points at the squirrel from the side of the box
  // that faces her. Goes directly inside the box.
  let { tail }: { tail: Tail } = $props();

  let svg = $state<SVGSVGElement>();
  let box = $state({ x: 0, y: 0, w: 0, h: 0 });

  $effect(() => {
    const parent = svg?.parentElement;
    if (!parent) return;
    const measure = () =>
      (box = { x: parent.offsetLeft, y: parent.offsetTop, w: parent.offsetWidth, h: parent.offsetHeight });
    const ro = new ResizeObserver(measure);
    ro.observe(parent);
    ro.observe(document.documentElement);
    measure();
    return () => ro.disconnect();
  });

  const upright = $derived(tail.edge === "bottom" || tail.edge === "top");
  // Towards her, without touching the corners; a low box has it in its middle.
  const at = $derived.by(() => {
    const size = upright ? box.w : box.h;
    const room = REACH + LINE;
    if (size < 4 * REACH) return Math.round(size / 2);
    return Math.round(Math.min(Math.max(upright ? tail.x - box.x : tail.y - box.y, room), size - room));
  });

  function place(r: Run) {
    switch (tail.edge) {
      case "right": return { x: r.d, y: r.s, width: 1, height: r.n };
      case "left": return { x: -r.d - 1, y: r.s, width: 1, height: r.n };
      case "top": return { x: r.s, y: -r.d - 1, width: r.n, height: 1 };
      default: return { x: r.s, y: r.d, width: r.n, height: 1 };
    }
  }
</script>

<svg
  bind:this={svg}
  class="beak"
  width="1"
  height="1"
  shape-rendering="crispEdges"
  aria-hidden="true"
  style:left={tail.edge === "right" ? `${box.w}px` : upright ? `${at}px` : "0"}
  style:top={tail.edge === "bottom" ? `${box.h}px` : upright ? "0" : `${at}px`}
>
  {#if box.w}
    {#each RUNS as r}
      <rect {...place(r)} style:fill={r.fill} />
    {/each}
  {/if}
</svg>

<style>
  .beak {
    position: absolute;
    pointer-events: none;
    display: block;
    overflow: visible;
  }
</style>
