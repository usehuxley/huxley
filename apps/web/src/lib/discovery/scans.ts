// How network discovery scans read (ADR-158), shared by the Discovery page
// and a device's page.
import type { BadgeTone } from '@usehuxley/ui';

export type ScanStatus = { label: string; tone: BadgeTone };

const STATUS: Record<string, ScanStatus> = {
	queued: { label: 'Queued', tone: 'neutral' },
	delivered: { label: 'Sent', tone: 'info' },
	accepted: { label: 'Accepted', tone: 'info' },
	running: { label: 'Running', tone: 'info' },
	succeeded: { label: 'Finished', tone: 'success' },
	failed: { label: 'Failed', tone: 'danger' },
	timed_out: { label: 'Timed Out', tone: 'warning' },
	rejected: { label: 'Refused', tone: 'danger' },
	expired: { label: 'Expired', tone: 'neutral' }
};

/** The scan's status as a badge: a scan handed to the next collector says so. */
export const scanStatus = (s: { status: string; reissuedAs?: string | null }): ScanStatus =>
	s.status === 'expired' && s.reissuedAs
		? { label: 'Handed On', tone: 'neutral' }
		: (STATUS[s.status] ?? { label: s.status, tone: 'neutral' });

/** Still waiting for a collector, or running. */
export const scanOpen = (s: { status: string }) =>
	['queued', 'delivered', 'accepted', 'running'].includes(s.status);

export const METHODS = [
	{ value: 'neighbours', label: 'Neighbour tables (ARP and NDP)' },
	{ value: 'nudge', label: 'ARP nudge on attached subnets' },
	{ value: 'icmp', label: 'Ping' },
	{ value: 'tcp', label: 'TCP ports' },
	{ value: 'mdns', label: 'mDNS (Bonjour) services' },
	{ value: 'ssdp', label: 'SSDP (UPnP) devices' },
	{ value: 'netbios', label: 'NetBIOS names' },
	{ value: 'snmp', label: 'SNMP (with credentials from the vault)' }
];

/** What a new profile uses: SNMP needs credentials, so it's added by choice. */
export const DEFAULT_METHODS = ['neighbours', 'nudge', 'icmp', 'tcp'];

export const CREATE_MISSING = [
	{ value: 'review', label: 'Wait for review' },
	{ value: 'auto', label: 'Make assets when sure' },
	{ value: 'never', label: 'Only update linked assets' }
];
