/**
 * Whether run graphs are shown taller. Shared by every run graph while the
 * app is open, so it holds from one run to the next; a reload starts small.
 */
export const graphSize = $state({ tall: false });
