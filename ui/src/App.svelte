<script lang="ts">
  import { onMount } from "svelte";
  import logo from "./assets/logo.svg";
  import { store } from "./lib/store.svelte";
  import { api, errorText } from "./lib/api";
  import { jellyfinPill, plexPill, syncplayPill, tlsPill, upnpPill, voicePill, type Pill } from "./lib/status";
  import Dashboard from "./screens/Dashboard.svelte";
  import Syncplay from "./screens/Syncplay.svelte";
  import Voice from "./screens/Voice.svelte";
  import Jellyfin from "./screens/Jellyfin.svelte";
  import Plex from "./screens/Plex.svelte";
  import Network from "./screens/Network.svelte";
  import Logs from "./screens/Logs.svelte";
  import About from "./screens/About.svelte";
  import Icon, { type IconName } from "./lib/Icon.svelte";

  type Screen = "dashboard" | "syncplay" | "voice" | "jellyfin" | "plex" | "network" | "logs" | "about";
  let screen = $state<Screen>("dashboard");
  let loadError = $state<string | null>(null);

  onMount(() => {
    store.init().catch((e) => (loadError = errorText(e)));
  });

  const nav = $derived.by(() => {
    const s = store.snap;
    const pill = (f: (s: NonNullable<typeof store.snap>) => Pill) => (s ? f(s) : null);
    return [
      { id: "dashboard" as Screen, label: "Dashboard", icon: "dashboard" as IconName, pill: null },
      { id: "syncplay" as Screen, label: "Syncplay", icon: "syncplay" as IconName, pill: pill(syncplayPill) },
      { id: "voice" as Screen, label: "Voice", icon: "voice" as IconName, pill: pill(voicePill) },
      { id: "jellyfin" as Screen, label: "Jellyfin", icon: "jellyfin" as IconName, group: "Servers", pill: pill(jellyfinPill) },
      { id: "plex" as Screen, label: "Plex", icon: "plex" as IconName, group: "Servers", pill: s?.settings.plex.enabled ? pill(plexPill) : null },
      {
        id: "network" as Screen,
        label: "Network",
        icon: "network" as IconName,
        group: "Servers",
        pill: s ? (s.settings.tls.enabled ? tlsPill(s) : upnpPill(s)) : null,
      },
      { id: "logs" as Screen, label: "Logs", icon: "logs" as IconName, group: "App", pill: null },
      { id: "about" as Screen, label: "About", icon: "about" as IconName, group: "App", pill: null },
    ];
  });
</script>

<div class="shell">
  <aside>
    <div class="brand">
      <img src={logo} alt="" width="40" height="40" />
      <div class="title">Yarmiplay<span>ServerTV</span></div>
    </div>
    <nav>
      {#each nav as item, i (item.id)}
        {#if item.group && item.group !== nav[i - 1]?.group}
          <div class="group">{item.group}</div>
        {/if}
        <button class:active={screen === item.id} onclick={() => (screen = item.id)}>
          <span class="label"><Icon name={item.icon} />{item.label}</span>
          {#if item.pill && item.pill.kind}<span class="dot {item.pill.kind}" title={item.pill.text}></span>{/if}
        </button>
      {/each}
    </nav>
    <div class="foot">
      {#if store.snap}<span class="muted">v{store.snap.version}</span>{/if}
      <button class="small" onclick={() => api.quit()}>Quit</button>
    </div>
  </aside>

  <main>
    {#if store.connection && !loadError}
      <div class="notice warn">{store.connection}</div>
    {/if}
    {#if loadError}
      <div class="notice err">Could not load the app state: {loadError}</div>
    {:else if !store.snap}
      <p class="muted">Loading…</p>
    {:else if screen === "dashboard"}
      <Dashboard snap={store.snap} go={(s: Screen) => (screen = s)} />
    {:else if screen === "syncplay"}
      <Syncplay snap={store.snap} />
    {:else if screen === "voice"}
      <Voice snap={store.snap} />
    {:else if screen === "jellyfin"}
      <Jellyfin snap={store.snap} />
    {:else if screen === "plex"}
      <Plex snap={store.snap} />
    {:else if screen === "network"}
      <Network snap={store.snap} />
    {:else if screen === "logs"}
      <Logs />
    {:else}
      <About snap={store.snap} />
    {/if}
  </main>

  {#if store.toast}
    <div class="toast {store.toast.kind}" role="status">{store.toast.text}</div>
  {/if}
</div>

<style>
  .shell {
    display: grid;
    grid-template-columns: 220px 1fr;
    height: 100%;
  }
  aside {
    display: flex;
    flex-direction: column;
    gap: 18px;
    padding: 20px 14px;
    border-right: 1px solid var(--line);
    background: color-mix(in srgb, var(--card) 60%, var(--bg));
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 6px;
  }
  .brand img {
    flex-shrink: 0;
  }
  .title {
    min-width: 0;
    font-weight: 800;
    font-size: 1.12em;
    line-height: 1.15;
    letter-spacing: -0.01em;
  }
  .title span {
    display: block;
    color: var(--accent);
  }
  nav {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  nav button {
    display: flex;
    justify-content: space-between;
    align-items: center;
    text-align: left;
    background: transparent;
    border-color: transparent;
    color: var(--muted);
    padding: 9px 12px;
  }
  nav button.active {
    background: var(--card-high);
    color: var(--text);
    border-color: var(--line);
  }
  nav .label {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  nav .group {
    margin: 10px 12px 2px;
    font-size: 0.72em;
    font-weight: 700;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--muted);
    opacity: 0.75;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
  }
  .dot.ok {
    background: var(--ok);
  }
  .dot.warn {
    background: var(--warn);
  }
  .dot.err {
    background: var(--err);
  }
  .dot.busy {
    background: var(--accent);
  }
  .foot {
    margin-top: auto;
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 0 6px;
    font-size: 0.88em;
  }
  main {
    overflow-y: auto;
    padding: 26px 30px 40px;
  }
  .toast {
    position: fixed;
    bottom: 20px;
    right: 24px;
    max-width: 460px;
    padding: 10px 16px;
    border-radius: 10px;
    background: var(--card-high);
    border: 1px solid var(--line);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.4);
    user-select: text;
  }
  .toast.ok {
    border-color: color-mix(in srgb, var(--ok) 60%, transparent);
  }
  .toast.err {
    border-color: var(--err);
    color: var(--err);
  }
</style>
