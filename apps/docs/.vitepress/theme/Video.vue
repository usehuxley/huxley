<script setup lang="ts">
// A short video in a page, or a placeholder for one until it's recorded.
// Without `src` it shows a dashed box with the title and what it should cover.
import { withBase } from 'vitepress';

const props = defineProps<{
	/** What the video is called. */
	title: string;
	/** What it should show, e.g. its length and the steps it covers. */
	summary?: string;
	/** The video file, e.g. /video/servicedesk/escalate.mp4 (from docs/public/). */
	src?: string;
}>();
</script>

<template>
	<figure v-if="props.src" class="hx-figure">
		<video :src="withBase(props.src)" :title="props.title" controls preload="metadata"></video>
		<figcaption>{{ props.title }}</figcaption>
	</figure>
	<div v-else class="hx-placeholder" role="note">
		<span class="hx-placeholder-label">Video needed</span>
		<p class="hx-placeholder-text">{{ props.title }}</p>
		<p v-if="props.summary" class="hx-placeholder-note">{{ props.summary }}</p>
	</div>
</template>
