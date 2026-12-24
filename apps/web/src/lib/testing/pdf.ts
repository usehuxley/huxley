import type { Download } from '@playwright/test';
import { inflateSync } from 'node:zlib';

/** A download's bytes. */
export async function pdfBytes(download: Download) {
	const chunks: Buffer[] = [];
	for await (const chunk of await download.createReadStream()) chunks.push(chunk as Buffer);
	return Buffer.concat(chunks);
}

/** The text lines a PDF reader extracts from a PDF Huxley wrote: each shown string's
 * CIDs through its font's ToUnicode map (the fonts are embedded subsets). */
export function pdfLines(pdf: Buffer): string[] {
	const raw = pdf.toString('latin1');
	const dict = (n: string) => {
		const at = raw.indexOf(`\n${n} 0 obj\n`) + `\n${n} 0 obj\n`.length;
		return raw.slice(at, raw.indexOf('\n', at));
	};
	const stream = (n: string) => {
		const d = dict(n);
		const length = Number(/\/Length (\d+)/.exec(d)![1]);
		const at = raw.indexOf('stream\n', raw.indexOf(`\n${n} 0 obj\n`)) + 'stream\n'.length;
		const data = pdf.subarray(at, at + length);
		return (d.includes('/FlateDecode') ? inflateSync(data) : data).toString('latin1');
	};
	const lines: string[] = [];
	const kids = /\/Kids \[([^\]]*)\]/.exec(dict('2'))![1].match(/\d+(?= 0 R)/g)!;
	for (const kid of kids) {
		const page = dict(kid);
		const maps = new Map<string, Map<string, string>>();
		const fonts = /\/Font << ([^>]*)>>/.exec(page)![1];
		for (const [, name, ref] of fonts.matchAll(/\/(F\d+) (\d+) 0 R/g)) {
			const cmap = stream(/\/ToUnicode (\d+)/.exec(dict(ref))![1]);
			const map = new Map<string, string>();
			for (const [, cid, units] of cmap.matchAll(/^<([0-9A-F]{4})> <([0-9A-F]+)>$/gm)) {
				const codes = units.match(/.{4}/g)!.map((u) => parseInt(u, 16));
				map.set(cid, String.fromCharCode(...codes));
			}
			maps.set(name, map);
		}
		const content = stream(/\/Contents (\d+)/.exec(page)![1]);
		for (const [, font, hex] of content.matchAll(/\/(F\d+) [\d.]+ Tf .*<([0-9A-F]*)> Tj/g)) {
			lines.push((hex.match(/.{4}/g) ?? []).map((cid) => maps.get(font)!.get(cid)!).join(''));
		}
	}
	return lines;
}
