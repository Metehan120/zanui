# Write a theme

You can write your own look for ZanUI, right inside ZanUI.

1. Turn on **Settings → Advanced → Use my own theme**. An editor opens with your current look.
2. Change what you like. ZanUI checks it while you type and tells you what is wrong, and usually on which line.
3. Press **Save** or `Ctrl+S` (`⌘S` on macOS). The whole app changes right away.

A theme with a mistake isn’t saved, so you can’t break the one in use. What you typed stays there if you visit another page, but not after you close ZanUI. **Undo changes** goes back to what is saved, and **Start over** fills in your look from Appearance. **Save as…** writes what is in the editor to a file of your choice, for a backup or to share. **Import from…** puts such a file in the editor in place of what is there. Press **Save** to use it.

The theme goes before **Settings → Appearance** for everything it sets. Leave something out, or make it `null`, and ZanUI decides it as usual. Turning the setting off brings your normal look back and keeps your theme.

## Example

A small theme is fine:

```json
{
  "base": "dark",
  "colors": {
    "background": "#101014",
    "accent": "#FF8DC4",
    "card": "#FFFFFF10"
  },
  "radius": { "control": 4, "card": 6 }
}
```

## Everything you can set

| Name | What it is |
| --- | --- |
| `base` | `"dark"` or `"light"`: the built-in theme that fills in the main colors you leave out. With `null`, the theme from Appearance does. |
| `border_width` | How thick borders are, from 0 to 4. |
| `font` | The name of an installed font. `""` is the system’s font. |
| `help` | A link to this page. ZanUI ignores it. |

### `colors`

Write colors as `#RRGGBB`, or `#RRGGBBAA` to make them see-through.

| Name | Where it is |
| --- | --- |
| `background` | Behind every page |
| `sidebar` | The sidebar |
| `surface` | Dialogs, menus and other solid areas |
| `text`, `muted` | Normal text, and quieter text |
| `accent` | Links, selections and highlights |
| `logo` | The logo |
| `gold` | Scores and warnings |
| `border` | Borders and dividers |

ZanUI works these out from the ones above unless you set them:

| Name | Where it is |
| --- | --- |
| `card` | Cards and panels on a page |
| `button`, `button_hover` | Buttons, and buttons under the mouse |
| `input` | Text fields |
| `selection` | Selected text |
| `scroll_bar` | Scrollbars |
| `danger` | Buttons that delete something |
| `dim` | What covers the page behind a dialog |
| `shadow` | The shadow under dialogs, menus and notifications |

### `radius`

How round corners are, in pixels, from 0 to 40.

| Name | What it rounds | Usual |
| --- | --- | --- |
| `small` | Badges, covers and other small parts | 6 |
| `control` | Buttons, fields and rows | 8 |
| `card` | Cards, menus and notifications | 12 |
| `dialog` | Dialogs | 16 |
| `window` | Full-page dialogs, like the welcome screen | 24 |

Circles, such as your avatar, stay round.

### `glass`

How far the page behind is blurred, in pixels, from 0 to 60. 0 is solid. This needs **Glass pages** on in **Settings → Appearance**, and below it **Glass dialogs and menus** or **Glass sidebar**.

| Name | What it is | Usual |
| --- | --- | --- |
| `dialogs` | Dialogs and the quick switcher | 24 |
| `menus` | Menus and popovers | 24 |
| `notifications` | Notification popups | 24 |
| `sidebar` | The sidebar while it is widened over the page | 24 |
| `opacity` | How much of its own color covers the blur, in percent | 75 |

The welcome screen and the lists of dropdowns stay solid.

## Good to know

- **Accent from artwork** still colors a title’s page if you have it on in Appearance.
- It is separate from **Export theme JSON** in Appearance, which only has colors.
- To share a theme, copy the text and paste it into the other editor. It has nothing personal in it.
- It is saved as `zanui_theme.json`, which **Open folder** shows. You can also use an editor of your own: ZanUI shows a saved file within about a second, once no dialog or reader is open.
