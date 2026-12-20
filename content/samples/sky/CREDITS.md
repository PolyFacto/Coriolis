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
