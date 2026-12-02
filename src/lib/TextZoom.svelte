<script lang="ts">
  // Lesson text size: smaller, back to normal, larger. Also Ctrl+minus, Ctrl+0 and Ctrl+plus on the reading page.
  import { prefs, readingSteps, zoomReading } from "#lib/prefs.svelte.ts";

  const min = readingSteps[0];
  const max = readingSteps[readingSteps.length - 1];
</script>

<span class="zoom" role="group" aria-label="Text size">
  <button class="ghost" onclick={() => zoomReading(-1)} disabled={prefs.readingScale <= min} title="Smaller text (Ctrl+−)" aria-label="Smaller text">A−</button>
  <button class="ghost pct" onclick={() => zoomReading(0)} title="Normal size (Ctrl+0)" aria-label="Text size {prefs.readingScale}%, reset to normal">{prefs.readingScale}%</button>
  <button class="ghost" onclick={() => zoomReading(1)} disabled={prefs.readingScale >= max} title="Larger text (Ctrl++)" aria-label="Larger text">A+</button>
</span>

<style>
  .zoom {
    display: inline-flex;
    align-items: center;
    gap: 0.1rem;
  }
  .zoom button {
    padding: 0.2rem 0.55rem;
    font-size: 0.85rem;
    line-height: 1.4;
  }
  .pct {
    min-width: 3.6rem;
    font-variant-numeric: tabular-nums;
  }
</style>
