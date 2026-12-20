# The Full pop-up's figures

Small PNGs of 144x136 pixels, shown at 72x68, for each persona (Glen, Linda): the figure's head
turned through a grid of `YAWS` (9, from 30 degrees left to 30 right) by `PITCHES` (3: 15 degrees
up, level, 15 down) poses, each as a dark silhouette (`<name>-silhouette-<yaw>-<pitch>.png`) and
the lit figure (`<name>-lit-<yaw>-<pitch>.png`), with the body's small turn coupled. The faces have
no mouth: three front-facing mouth sprites (`<name>-mouth-closed|half|open.png`) are drawn on the lit
frame at the place `<name>-pose.json` gives for the pose (`anchors[pitch][yaw]`: the projected mouth
centre in the frame's pixels and the sprite's horizontal and vertical scale there), which the bake
projects from the model, so the mouth sits on the jaw at every pose. They are renders of the Tap to
Yap website's own three.js characters, original artwork by Smitner Studio, made once offline: head
and torso large, cut by the card's edge, in front of the site's cyan perspective grid, with a key
light and a fill light and a faint warm spot behind (Linda is framed a little further back, for her
shoulder pads). The silhouette is the same model in one flat dark colour with a faint cyan rim, on
the grid gone nearly dark and with no spot. The app only shows the pose nearest the head's eased
place, the lit one fading in over the silhouette; it carries no 3D engine and draws no grid.

One more frame per figure, `<name>-shocked.png`, has both hands up beside the head, the head
tilted, worried brows and an open mouth baked in, framed further back so the arms show. The pop-up
shows it alone, in place of the pose and the mouth, while a paste that went nowhere is on show.

The cast paints eyes and brows as one picture on the face, so the eyes cannot look further than
the head turns.

The grid and the spot are baked into the frames, not drawn by the app: the fade between the two
frames then lights the figure, the grid and the spot together with nothing more to draw.

Each frame is one headless-chromium screenshot of a page that renders the cast with three.js
(orthographic camera, software WebGL) over the grid and spot as plain CSS, 144x136 with a
transparent background. The bake lives with the website's source, beside the cast it renders, and writes the files into a
folder you name, only when every frame is good.

These images are licensed under the Apache License 2.0, like the rest of this repository.

## Adding a figure

Bake its files into this folder with the same names, then add one row to the table in
`src/persona.rs`. The framing facts the bake needs (how far back a figure stands) live with the
bake in the site's repository; the app reads none of them.
