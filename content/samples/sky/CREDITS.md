# Sky

What the engine draws in the night sky that comes from real data rather
than from the owner's own work (see `docs/decisions.md`).

## The moon

`T_Moon_BaseColor.png`, 2048 by 1024 pixels, 8-bit sRGB: the colour of the
whole lunar surface in an equirectangular projection, north up, centred on
longitude 0 (the middle of the side that faces the Earth), longitude growing
to the right.

- Source: the CGI Moon Kit of NASA's Scientific Visualization Studio, its
  2025 colour map (`lroc_color_16bit_srgb_4k.tif`, 4096 by 2048 pixels,
  16-bit sRGB), <https://svs.gsfc.nasa.gov/4720>. Visualizer Ernie Wright
  (USRA), scientist Noah Petro (NASA/GSFC). It is built from three bands of
  the Hapke-normalised colour mosaic of the Wide Angle Camera of the Lunar
  Reconnaissance Orbiter (LROC WAC; NASA/GSFC/Arizona State University).
- Licence: NASA's [images and media usage
  guidelines](https://www.nasa.gov/nasa-brand-center/images-and-media/):
  texture maps NASA publishes "generally are not subject to copyright in the
  United States"; they may be used, commercially too, as long as NASA is
  acknowledged as the source and nothing suggests NASA endorses the use. No
  NASA logo or insignia is part of the map.
- Credit: NASA's Scientific Visualization Studio; LRO LROC,
  NASA/GSFC/Arizona State University.
- Conversion: resized to 2048 by 1024 pixels with a Lanczos filter and
  written as an 8-bit PNG, since the engine reads PNG only.
- Its brightness is relative: the mosaic is normalised so that every part of
  the surface looks lit the same way, and the map is far brighter than the
  real surface reflects. Only its variations count; how bright the moon
  looks comes from the light of the sun and the moon's phase.

## The stars

`stars.ron`: the 8,880 stars of visual magnitude 6.5 or brighter, those the
naked eye sees on a dark night, each with its right ascension and
declination in degrees (J2000), its visual magnitude (V) and its colour
index B-V.

- Source: the HYG database (Hipparcos, Yale, Gliese), version 4.4, by
  astronexus, `data/hyg/CURRENT/hyg_v44.csv.gz` of
  <https://codeberg.org/astronexus/hyg> (SHA-256 of the file downloaded on
  2026-12-20: `00b349893b9a53106dd488d8371e8d2fa586043e500bb3cdb8bff3931682197d`).
  HYG gathers the Hipparcos catalogue, the Yale Bright Star Catalogue and
  the Gliese catalogue of nearby stars.
- Licence: the [Creative Commons Attribution-ShareAlike 4.0 International
  License](https://creativecommons.org/licenses/by-sa/4.0/), as HYG's
  repository states for every version since 4.0. `stars.ron` is derived
  from HYG and is under the same licence: whoever copies or changes this
  file must credit HYG and keep the file, and what they derive from it,
  under CC BY-SA 4.0. The share-alike binds this data file only; the
  engine's code that reads it is not derived from HYG and is not bound by
  it.
- Credit: HYG database v4.4, astronexus, <https://codeberg.org/astronexus/hyg>,
  CC BY-SA 4.0. The header of `stars.ron` carries the same credit.
- Conversion: of HYG's 119,614 rows, the Sun is left out, 110,693 stars
  fainter than magnitude 6.5 are left out, and 40 stars without a colour
  index are left out; none of the rest falls outside what the engine's
  reader accepts. Right ascension is turned from hours into degrees and
  rounded to 0.0001 degree, declination rounded to 0.0001 degree, magnitude
  kept to 0.01 and colour index to 0.001; the order is HYG's. Nothing else
  is changed.
