<script lang="ts">
	import { page } from '$app/state';
	import { ErrorPage } from '@usehuxley/ui';
</script>

<!-- Errors in a page of the portal: shown in the content area, navigation kept. -->
<ErrorPage
	variant="inline"
	status={page.status}
	message={page.error?.message}
	reference={page.error?.errorId}
	signIn="/login"
	siteName="Support portal"
/>
