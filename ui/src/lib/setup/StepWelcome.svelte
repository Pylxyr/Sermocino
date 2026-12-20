<script lang="ts">
  // Step 1: what setup is for and how long it takes.
  let { onstart }: { onstart: () => void } = $props();
</script>

<p class="step-text">Let's connect Twitch. It takes about 3 minutes, and you can come back to any step later.</p>
<div class="step-actions">
  <button type="button" class="button" onclick={onstart}>Start setup</button>
</div>
