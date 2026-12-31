<script lang="ts">
  import logo from "../assets/logo.svg";
  import type { Snapshot } from "../lib/api";
  import { api } from "../lib/api";
  import { store } from "../lib/store.svelte";
  import { updatedBy } from "../lib/status";

  let { snap }: { snap: Snapshot } = $props();

  const links = [
    { label: "Website", url: "https://servertv.yarmiplay.com/", hint: "Downloads for Windows, macOS and Linux" },
    { label: "Setup guide", url: "https://servertv.yarmiplay.com/setup/", hint: "How to configure Syncplay, Jellyfin and Plex" },
    { label: "Internet access", url: "https://servertv.yarmiplay.com/internet-access/", hint: "Port forwarding, DuckDNS and free HTTPS" },
    { label: "Comfyplay", url: "https://tv.yarmiplay.com/", hint: "The watch-together app this server is made for" },
    { label: "Source code", url: "https://github.com/Yarmiplay/YarmiplayServerTV", hint: "Report problems and follow development on GitHub" },
  ];
</script>

<div class="stack">
  <header>
    <h1>About</h1>
  </header>

  <section class="card intro">
    <img src={logo} alt="" width="56" height="56" />
    <div>
      <h2>Comfyplay Server</h2>
      <p class="muted">
        Version {snap.version}{#if snap.update.managedBy}. {updatedBy(snap.update.managedBy)}{/if}
      </p>
    </div>
  </section>

  <section class="card">
    <h2>Links</h2>
    <div class="links">
      {#each links as l (l.url)}
        <button class="link" onclick={() => api.openUrl(l.url)}>
          <span class="label">{l.label}</span>
          <span class="hint">{l.hint}</span>
        </button>
      {/each}
    </div>
  </section>

  <section class="card">
    <h2>Appearance</h2>
    <p class="sub">Lilac is the default. Classic keeps the previous blue control panel. The choice is saved with the other settings.</p>
    <div class="themes">
      <button class:primary={snap.settings.ui?.theme !== "classic"} onclick={() => store.save((s) => (s.ui.theme = "lilac"), "Lilac theme")}>Lilac</button>
      <button class:primary={snap.settings.ui?.theme === "classic"} onclick={() => store.save((s) => (s.ui.theme = "classic"), "Classic theme")}>Classic</button>
    </div>
  </section>

  <section class="card">
    <h2>License</h2>
    <p class="sub">
      Free software under the GNU General Public License, version 3 or later. Jellyfin is made by the Jellyfin project
      and keeps its own license. Plex is a trademark of Plex, Inc.; this app works with a Plex Media Server you install
      yourself and isn't made or endorsed by Plex. The Syncplay server reports itself as
      Syncplay {snap.syncplayVersion} and works with Syncplay 1.7 clients.
    </p>
  </section>
</div>

<style>
  header h1 {
    font-size: 1.6em;
  }
  .intro {
    display: flex;
    align-items: center;
    gap: 16px;
  }
  .intro h2 {
    margin: 0;
  }
  .intro p {
    margin: 2px 0 0;
  }
  .links {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-top: 10px;
  }
  .link {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    text-align: left;
    padding: 10px 14px;
  }
  .label {
    color: var(--accent);
    font-weight: 600;
  }
  .hint {
    color: var(--muted);
    font-size: 0.9em;
  }
  .card .sub {
    margin: 8px 0 0;
  }
  .themes {
    display: flex;
    gap: 8px;
    margin-top: 12px;
  }
</style>
