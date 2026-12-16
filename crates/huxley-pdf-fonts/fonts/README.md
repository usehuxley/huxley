# PDF fonts

The fonts Huxley's PDFs print with (reports, dashboard exports and asset
labels; ADR-133), embedded in each PDF as a subset of the glyphs it uses.
Licensed under the SIL Open Font License 1.1: see [OFL.txt](OFL.txt).

| File | Source |
| --- | --- |
| `NotoSans-Regular.ttf`, `NotoSans-Bold.ttf` | [notofonts/latin-greek-cyrillic](https://github.com/notofonts/latin-greek-cyrillic) release `NotoSans-v2.015`, `NotoSans/unhinted/ttf/` |
| `NotoSansMono-Regular.ttf`, `NotoSansMono-Bold.ttf` | the same repository, release `NotoSansMono-v2.014`, `NotoSansMono/unhinted/ttf/` |

Each file is cut down to Latin, Greek, Cyrillic and common symbols, without
OpenType layout tables (the layout doesn't shape text), with
[fontTools](https://github.com/fonttools/fonttools):

```sh
pyftsubset NotoSans-Regular.ttf \
  --unicodes="U+0000-036F,U+0370-03FF,U+0400-052F,U+1C80-1C8F,U+1D00-1DBF,U+1E00-1FFF,U+2000-206F,U+2070-209F,U+20A0-20CF,U+2100-218F,U+2190-21FF,U+2200-22FF,U+2460-24FF,U+25A0-25FF,U+2600-26FF,U+2C60-2C7F,U+2DE0-2DFF,U+A640-A69F,U+A720-A7FF,U+FB00-FB06,U+FFFD" \
  --layout-features='' --no-hinting --drop-tables+=GSUB,GPOS,GDEF,DSIG,STAT \
  --name-IDs='*' --notdef-outline --output-file=out/NotoSans-Regular.ttf
```

To cover more characters, subset from the release files again with more
ranges (each file grows; the PDFs don't, as they only carry what they use).
