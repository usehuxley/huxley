<script lang="ts">
	import { page } from '$app/state';
	import { platformName } from '#lib/platform.ts';
	import { ErrorPage } from '@usehuxley/ui';
</script>

<!-- Errors in a page of the app: shown in the content area, navigation kept. -->
<ErrorPage
	variant="inline"
	status={page.status}
	message={page.error?.message}
	reference={page.error?.errorId}
	signIn="/login"
	siteName={platformName()}
/>
