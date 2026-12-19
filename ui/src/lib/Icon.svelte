<script lang="ts" module>
  const icons = {
    dashboard:
      "M4 4h7v7H4V4zm9 0h7v5h-7V4zM4 13h7v7H4v-7zm9 3h7v4h-7v-4z",
    syncplay:
      "M8 6.5v11l9-5.5-9-5.5z",
    voice:
      "M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zm-7 9a7 7 0 0 0 14 0M12 19v3",
    jellyfin:
      "M5 6h14v12H5V6zm3 3v6l5-3-5-3z",
    plex:
      "M6 5h5l2 3h5v11H6V5z",
    network:
      "M12 4a3 3 0 1 1 0 6 3 3 0 0 1 0-6zM5 18a3 3 0 1 1 0-6 3 3 0 0 1 0 6zm14 0a3 3 0 1 1 0-6 3 3 0 0 1 0 6zM12 10v3m-5.2 2.2L9 13m6 0 2.2 2.2",
    logs:
      "M6 5h12v14H6V5zm3 4h6M9 12h6M9 15h4",
    about:
      "M12 4a8 8 0 1 1 0 16 8 8 0 0 1 0-16zm0 4v.5M12 11v5",
  } as const;

  export type IconName = keyof typeof icons;
</script>

<script lang="ts">
  let { name, size = 18 }: { name: IconName; size?: number } = $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="1.8"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  <path d={icons[name]} />
</svg>
