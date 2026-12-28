# Gallery assets

Use [HANDOFF.md](HANDOFF.md) and [tokens.json](tokens.json) together. All design references needed for offline review are in this folder. No Figma login is needed to review the PNGs. In the [editable file](https://www.figma.com/design/d5Et7rL0iclj1RciuHLMiF) the two selected frames occupy the first row. The six sheets beneath each are independent states. The compact controls sit below those. Frames labelled Exploration are historical.

## Final boards · Approved option B

The five exports below come from the updated Figma frames. The Slate Blue roles and exact colour pairs are recorded in [tokens.json](tokens.json) and [contrast.csv](contrast.csv).

| Local file | Figma | Contents |
| --- | --- | --- |
| [dark.png](dark.png) | [8:119](https://www.figma.com/design/d5Et7rL0iclj1RciuHLMiF?node-id=8-119) | 1440 × 820, Slate Blue & Graphite |
| [light.png](light.png) | [8:219](https://www.figma.com/design/d5Et7rL0iclj1RciuHLMiF?node-id=8-219) | 1440 × 820, Slate Blue & Chalk |
| [dark-sheets.png](dark-sheets.png) | [9:135](https://www.figma.com/design/d5Et7rL0iclj1RciuHLMiF?node-id=9-135) | Save, detail, drive choice, copy plan, verification, damage |
| [light-sheets.png](light-sheets.png) | [9:338](https://www.figma.com/design/d5Et7rL0iclj1RciuHLMiF?node-id=9-338) | Matched light states |
| [controls.png](controls.png) | [10:159](https://www.figma.com/design/d5Et7rL0iclj1RciuHLMiF?node-id=10-159) | Appearance menu, contextual actions, focus, search, progress and interruption |

## Local art

Original generated PNG masters derived from the chosen paper gallery study. Four [Figma components](https://www.figma.com/design/d5Et7rL0iclj1RciuHLMiF?node-id=7-119) supply all visible artwork. Labels, controls and typography remain editable. Both modes use identical covers at full brightness. No overlay, external art request, embedded model thumbnail, watermark or text.

| Asset | Component | Visual cue |
| --- | --- | --- |
| [cedar.png](covers/cedar.png) | 7:120 | Evergreen valley and yellow sun |
| [dune.png](covers/dune.png) | 7:121 | Warm folded sand and cream sun |
| [luna.png](covers/luna.png) | 7:122 | Indigo mountains and ivory moon |
| [estuary.png](covers/estuary.png) | 7:123 | Blue islands and sailboat |

Preserve masters at 1536 × 1024 outside the binary. If approved, generate local 360 × 240 and 720 × 480 derivatives at build time. Preserve sRGB, centre and cover 3:2, reserve aspect ratio before decode. Cache the four art files once and lazy-load offscreen covers. The sheet thumbnail is 60 × 40. Use empty alt text because the adjacent name identifies the model. For real models, select from the local set using a stable projection of the existing content ID, independent of name, sort order and theme. Never treat a repeated cover as identity or evidence. Missing artwork falls back to the Layers glyph on the selection tint. Do not fetch publisher art or write image choices to a vault.

## Icons

Review exports from Figma’s Simple Design System community library. The SVGs retain the exported paths with the ancestor canvas and labels removed. The stroke inherits currentColor. The check path keeps its original viewBox offset. Preserve geometry when resizing. Verify permissions and applicable notices for distribution before bundling. No release or licence exception is implied.

| File | Figma layer | Placement |
| --- | --- | --- |
| [layers](icons/layers.svg) | 4:93 | 28 px brand symbol and fallback |
| [drive](icons/drive.svg) | 4:102 | Drive, 17 px |
| [check](icons/check.svg) | 4:106 | Selected option or verified result, 16 px |
| [warning](icons/warning.svg) | 4:126 | 18 px notice or 15 px status |
| [search](icons/search.svg) | 4:139 | 17 px search |
| [chevron](icons/chevron.svg) | 4:146 | 14 px details, rotate clockwise for sort |
| [moon](icons/moon.svg) and [sun](icons/sun.svg) | 8:139 and 8:239 | 19 px current appearance |
| [plus](icons/plus.svg) | 8:151 | 16 px save |
| [arrow](icons/arrow.svg) | 8:162 | 17 px inline action |
| [more](icons/more.svg) | 8:179 | 20 px model menu |

For delivery, use trusted bundled symbols only. Hide supporting icons from assistive technology. Name icon buttons in Fluent. Use Source Serif 4 SemiBold for the brand and page or sheet heading. Use Inter Regular, Medium and Semi Bold for controls and information. Fonts are referenced by family, no font files are included. Use local Georgia and system sans fallbacks. Verify text metrics on each OS. No webfont requests.
