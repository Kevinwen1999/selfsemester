<script lang="ts">
  // Settings: the web interface (see src-tauri/src/web.rs), to read and work on courses in a browser.
  import { onMount } from "svelte";
  import { api, type WebView } from "#lib/api.ts";
  import Icon from "#lib/Icon.svelte";

  let view = $state<WebView | null>(null);
  let port = $state(8787);
  let busy = $state(false);
  let error = $state<string | null>(null);

  onMount(() => {
    api.webSettings().then((v) => {
      view = v;
      if (v.port) port = v.port;
    }).catch((e) => (error = String(e)));
  });

  async function set(on: boolean) {
    busy = true;
    error = null;
    try {
      view = await api.setWeb(on ? port : null);
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  const address = $derived(view?.running ? `http://127.0.0.1:${view.running}` : null);
</script>

<section class="card" id="web">
  <h2><Icon name="courses" size={18} /> Web interface</h2>
  <p class="small muted">
    Read your courses and do their work in a browser. It listens on this computer only (127.0.0.1), while SelfSemester
    is open. Building courses and settings stay here in the app.
  </p>
  <div class="row">
    <label class="inline" for="web-port">Port</label>
    <input id="web-port" type="number" min="1024" max="65535" bind:value={port} style="max-width: 8rem" disabled={busy} />
    {#if view?.running}
      <button onclick={() => set(true)} disabled={busy || port === view.running}>Change port</button>
      <button class="ghost" onclick={() => set(false)} disabled={busy}>Turn off</button>
    {:else}
      <button onclick={() => set(true)} disabled={busy}>Turn on</button>
    {/if}
  </div>
  {#if address}
    <p>Serving at <a href={address}>{address}</a>.</p>
    <p class="small muted">
      To reach it from your phone or another computer, run a tunnel to this address (for example
      <code>cloudflared tunnel --url {address}</code>). Anyone who has the tunnel's address can open your courses and
      submit work, so put sign-in in front of it, such as Cloudflare Access.
    </p>
  {:else if view}
    <p class="small muted">Off.</p>
  {/if}
  {#if error}<p class="small bad">{error}</p>{/if}
</section>
