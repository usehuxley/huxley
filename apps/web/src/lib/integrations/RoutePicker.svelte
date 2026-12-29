<!--
	A connection's Route (ADR-151, ADR-162): directly from the Huxley
	server, or through a Huxley Agent device with tunnels, or the devices at
	a site. Sends `field.via` like the other settings.
-->
<script lang="ts">
	import { Select } from '@usehuxley/ui';
	import { routeOptions } from './connections.ts';

	interface Props {
		id: string;
		value?: string;
		/** Devices with tunnels in the person's scope (`GET /api/v1/agents/tunnels`). */
		devices?: { deviceId: string; hostname: string; connected?: boolean }[];
		/** Sites with agents (`GET /api/v1/agents/sites`). */
		sites?: { siteId: string; name: string }[];
	}

	let { id, value = '', devices = [], sites = [] }: Props = $props();

	// The saved route, until the person picks another.
	let chosen = $derived(value);
	let options = $derived(routeOptions(devices, sites, value));
</script>

<Select {id} name="field.via" {options} bind:value={chosen} />
