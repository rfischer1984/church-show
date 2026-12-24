# The .bcog presentation format

Church Show's individual presentation files use `.bcog`: gzip-compressed JSON
(plain JSON also loads). The internal `format` marker is `bcog`.

The whole workspace is saved separately as a `.finn` project archive. Saving a
project does not rename or convert its individual `.bcog` presentations.

```jsonc
{
  "format": "bcog",            // always "bcog"
  "version": 1,                // newer versions are refused with a message to update
  "id": "uuid",
  "name": "John 3:16-18 (KJV)",
  "size": { "w": 1920, "h": 1080 },
  "background": Fill | null,   // default for slides that don't set one
  "transition": 0.5 | null,    // seconds
  "groups": [ { "id": "uuid", "name": "Verse 1", "color": "#548cf2" } ],
  "slides": [ {
    "id": "uuid",
    "group": "group id" | null,
    "label": "",
    "background": Fill | null,
    "media": { "path": "/abs/path.mp4", "kind": "image|video|audio",
               "scale": "fit|fill|stretch", "end": "stop|clear|loop",
               "poster": 0.0, "transition": null } | null,
    "transition": null,
    "notes": "",
    "boxes": [ {
      "id": "uuid", "name": "Verse",
      "x": 120, "y": 110, "w": 1680, "h": 760,      // slide points
      "margins": [0, 0, 0, 0],                      // left, top, right, bottom
      "valign": "top|middle|bottom",
      "fit": "none|shrink|fill",                     // fill = auto-size text
      "fill": Fill | null, "opacity": 1,
      "style": Style,                                // look for newly typed text
      "align": "left|center|right|justify",
      "paragraphs": [ { "align": "center", "runs": [ { "text": "16", ...Style } ] } ],
      "role": "body|reference"                       // optional: in a template, which box gets the words / the Bible reference
    } ]
  } ]
}
```

- **Style**: `{ "font", "size" (points), "color" ("#rrggbb" or "#rrggbbaa"), "bold", "italic", "script": "normal|super|sub" }`
- **Fill**: `{ "type": "color", "color" }` · `{ "type": "gradient", "kind": "linear|radial", "angle", "stops": [[pos, color]] }` · `{ "type": "image", "path", "scale" }`

Where they live: Settings → General → Presentations folder (default
`Documents/Church Show Library`). Media copied in on import goes to
Settings → Media → Media folder (default: `Media` inside the presentations folder).
