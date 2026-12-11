<script lang="ts">
  import { Avatar, AvatarFallback } from "$lib/components/ui/avatar/index.js";
  let { title, hue = 210, sizeClass = "size-10" }: { title: string; hue?: number; sizeClass?: string } = $props();
  const initials = $derived(title.trim().split(/\s+/).slice(0, 2).map((w) => w[0]?.toUpperCase() ?? "").join("") || "?");
</script>

<Avatar class={sizeClass} aria-label={title}>
  <AvatarFallback style={"background-color: hsl(" + hue + " 55% 45%); color: white; font-weight: 600;"}>{initials}</AvatarFallback>
</Avatar>