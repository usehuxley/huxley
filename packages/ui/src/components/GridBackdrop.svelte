<!--
	A faint blueprint grid behind a page, fading out from the middle: the
	product website's look, so a centered card (sign-in) stands out. Put it
	first inside a `relative isolate` container. Decorative and static.
-->
<script lang="ts">
	// No props: purely decorative.
</script>

<div class="grid-backdrop" aria-hidden="true"></div>

<style>
	.grid-backdrop {
		position: absolute;
		inset: 0;
		z-index: -1;
		pointer-events: none;
		background-image:
			linear-gradient(var(--hx-border) 1px, transparent 1px),
			linear-gradient(90deg, var(--hx-border) 1px, transparent 1px);
		background-size: 48px 48px;
		background-position: center;
		mask-image: radial-gradient(ellipse 70% 65% at 50% 45%, #000 15%, transparent 75%);
	}
</style>
