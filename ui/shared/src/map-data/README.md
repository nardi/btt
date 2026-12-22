# Data of the offline base map

The map shows these files when no tile of OpenFreeMap is available. See `offline-basemap.ts` for the
way the map uses them.

## `basemap.geojson`

The file contains the land, the lakes, the country borders and the rail lines of Europe and North
America, the land and the lakes of the rest of the world, and the names of the 150 biggest cities on
each of the two continents. `tools/offline-basemap.js` writes the file. Run
`node tools/offline-basemap.js` from the root of the repository to write it again.

- The land, the lakes and the borders come from Natural Earth at the scale of 1:50 million. The rail
  lines come from Natural Earth at the scale of 1:10 million. The tool simplifies them to within
  about 1.5 kilometres of the original. This data is in the public domain.
- The land and the lakes of the rest of the world come from Natural Earth at the scale of 1:110
  million. The file has them only outside the two boxes of the detailed data, with an overlap of 0.1
  degrees. The map draws the borders and the rail lines faintly below zoom level 5 and not at all
  below zoom level 3, because these end at the boxes.
- The rail lines are an approximation. They show the main network and many regional lines, but not
  every line. The map shows them below zoom level 8 and when the tiles are missing. From zoom level
  8 on, it shows the rail lines of the tiles of OpenFreeMap. The lines of the planned train rides
  follow these stored lines, as `ui/shared/src/rail-snap.ts` describes.
- The cities come from `crates/btt-model/data/cities.tsv` and their populations from
  `crates/btt-planner/data/city_details.tsv`. Both files are derived from GeoNames, which is licensed
  under CC BY 4.0.

## `glyphs`

The folder contains the glyph ranges 0-255 and 256-511 of the fonts Noto Sans Regular and Noto Sans
Bold, which cover the Latin alphabets. The files come from the font server of OpenFreeMap. Noto Sans
is licensed under the SIL Open Font License 1.1. A range that the folder does not contain is
requested from OpenFreeMap, so a name in the Greek or Cyrillic alphabet needs a network connection.