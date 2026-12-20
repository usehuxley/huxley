<script lang="ts">
	import { page } from '$app/state';
	import { platformName } from '#lib/platform.ts';
	import { ErrorPage, HuxleyMark } from '@usehuxley/ui';
</script>

<!-- Errors outside the app's shell: signing in, setup, or the shell itself failing. -->
<ErrorPage
	status={page.status}
	message={page.error?.message}
	reference={page.error?.errorId}
	signIn="/login"
	siteName={platformName()}
>
	{#snippet brand()}<HuxleyMark size={44} label="Huxley" />{/snippet}
</ErrorPage>
