# ProCraft brushes

A plugin for ProCraft and ToonCraft (one file, a version 2 plugin naming both in its manifest's
`apps`) that is a brush engine behind the `brush_engine` door (see the guide's "Brush engines of its
own" and "Doors"): it reads `.brush` and `.brushset` files (and `.brushlibrary` files handed to it
without a name) as they are imported, and draws their brushes with ProCraft's own engine. Its code
is ProCraft's `crates/engine` (the brush files, the brush settings and the stroke builder), built
into the plugin's module, so a brush draws through it as ProCraft draws it. The app hands it each
stroke's input and lays the dabs it answers with its own stamp engine.

ProCraft reads these files itself, so it doesn't come with the plugin; it is for the other apps.

## What it does

- Importing: each brush of the file becomes a brush whose data is its own `.brush` file (its
  settings, its shape and grain pictures, its dual brush's second), with the file's preview.
- Loading: the data read as ProCraft reads a brush file: every setting and pressure curve, the
  shape and grain pictures made grey as ProCraft makes them (their alpha taken in, inverted where
  the file says), and for a stock shape or grain the file names without carrying, the stand-in
  ProCraft draws for it from its engine's shapes and grains and the stock images' measurements.
- Its look: the shape as its tip (at its own size up to 1024 pixels, as ProCraft keeps it; the
  round tip drawn at its hardness), how its stamps build up (build-up, capped, strongest, gradual),
  its blend mode, its grain as a texture (its brightness and contrast in it; its tile as ProCraft
  tiles it; fixed to the canvas or moving with each stamp; turned), its dual brush's second as a
  second stroke combined by its dual blend mode, and the range its opacity slider sets.
- Strokes: ProCraft's stroke builder, from the samples the app hands it: streamline and
  stabilisation of the brush's own, spacing, jitter and scatter, rotation (following the stroke,
  the pen's lean and barrel, at random), count, tapers, pressure, tilt and speed dynamics, colour
  dynamics (each dab its own colour where its tint or the secondary colour moves it), and the grain's
  place and depth under each stamp. Each stamp is laid as a dab once it no longer changes; those the
  end taper may still change are laid as the stroke ends, so the stroke comes out as ProCraft's
  builder finishes it. A dual brush's second goes along the same path, sized by the same slider and
  seeded as ProCraft seeds it.

## Not yet

What the dabs and looks don't carry yet, so a brush using it draws without it:

- the tilt gradation, the pressure and tilt bleed, a grain turned or tiled differently under each
  stamp (a moving grain following the stamp's size is read at the stroke's tile, from where the
  stamp's own would put it);
- wet mix (dilution, charge, attack, pull, grade, blur): such a brush lays its paint as a dry one;
- a dual brush's second's grain;
- the stock pictures ProCraft draws some stock shapes and grains from: a brush naming one is drawn
  with the stand-in ProCraft draws when it hasn't that picture;
- the canvas's zoom, which the speed dynamics go by in ProCraft (taken as 100%).
