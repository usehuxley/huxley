<script lang="ts">
	import { huxleyMarkUrl } from '@usehuxley/ui';
	import { platformInfo } from '#lib/platform.ts';

	/** The sign-in pages' logo: the MSP's own if set, else the Huxley robot. Decorative. */
	let logo = $derived(platformInfo().logo);
</script>

<img
	src={logo ? `/branding/logo?v=${logo}` : huxleyMarkUrl}
	alt=""
	aria-hidden="true"
	data-testid="sign-in-logo"
	class="h-16 max-w-56 object-contain"
/>
