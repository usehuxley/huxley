<script lang="ts">
	import { page } from '$app/state';
	import { ErrorPage } from '@usehuxley/ui';
</script>

<!-- Errors outside the portal's shell: signing in, surveys, or the shell itself failing. -->
<ErrorPage
	status={page.status}
	message={page.error?.message}
	reference={page.error?.errorId}
	signIn="/login"
	siteName="Support portal"
/>
