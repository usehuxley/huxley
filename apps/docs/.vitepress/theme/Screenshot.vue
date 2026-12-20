<script setup lang="ts">
// A screenshot in a page, or a placeholder for one until it's taken.
// Without `src` it shows a dashed box saying what the picture should show.
import { withBase } from 'vitepress';

const props = defineProps<{
	/** What the screenshot shows: the image's alt text, and the brief for whoever captures it. */
	alt: string;
	/** The image, e.g. /img/servicedesk/escalate.png (from docs/public/). */
	src?: string;
	/** A line under the image. */
	caption?: string;
}>();
</script>

<template>
	<figure v-if="props.src" class="hx-figure">
		<img :src="withBase(props.src)" :alt="props.alt" loading="lazy" />
		<figcaption v-if="props.caption">{{ props.caption }}</figcaption>
	</figure>
	<div v-else class="hx-placeholder" role="note">
		<span class="hx-placeholder-label">Screenshot needed</span>
		<p class="hx-placeholder-text">{{ props.alt }}</p>
		<p v-if="props.caption" class="hx-placeholder-note">Caption: {{ props.caption }}</p>
	</div>
</template>
