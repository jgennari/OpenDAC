I’d give the coding agent the following specification. I've used FiiO's published physical dimensions and materials, with the individual component measurements and color values estimated from your reference image.

## FiiO SNOWSKY ECHO NANO — Simulator visual specification

### 1. Overall presentation

Create a high-fidelity, skeuomorphic representation of the physical FiiO SNOWSKY ECHO NANO digital audio player. The simulator should look like a carefully rendered physical product sitting on the desktop, with functional hardware controls and a live OLED display.

Render the device in a **perfectly orthographic, straight-on, horizontal orientation**.

- OLED display facing directly toward the viewer.
- Red rotary wheel on the right.
- Physical buttons protruding below the bottom edge. The measurements below use this wheel-right view. At startup rotate the body 180° so the wheel is on the left and the buttons are above the display. Keep the text upright.
- SNOWSKY emblem and ECHO NANO branding on the left.
- No perspective distortion, camera rotation or isometric projection.
- No visible rear panel, headphone jack, USB port or microSD slot.

### 2. Physical dimensions

The actual device measures approximately 84 × 23 × 14 mm and features a CNC-machined 6-series aluminum-magnesium alloy enclosure with a 0.91-inch OLED display. [fiio.com](https://www.fiio.com/ECHONANO_parameters?utm_source=chatgpt.com)

Preserve these proportions at every rendering scale.

| Property | Physical | Suggested rendering |
|---|---:|---:|
| Overall width | 84 mm | 1008 px |
| Overall height | 23 mm | 276 px |
| Physical depth | 14 mm | Implied through shading |
| Aspect ratio | 3.652:1 | 3.652:1 |
| Rendering scale | — | 12 px/mm |

Use a resolution-independent coordinate system based on physical millimeters where practical.

### 3. Chassis geometry

The enclosure is a long, narrow, precision-machined metal extrusion with a distinctly angular industrial design.

- Predominantly rectangular silhouette.
- Flat central front face.
- Continuous longitudinal chamfers running along the upper and lower edges.
- Approximately 2–3 mm wide chamfered surfaces.
- Very small edge radii, approximately 0.3–0.6 mm.
- Thin, sharp highlights along machined edges.
- A separate left end cap delineated by a fine, dark vertical seam.
- A separate right-end assembly housing the rotary wheel.
- Angular, clipped corners around the wheel assembly.

The chassis should communicate the physical mass and precision of machined aluminum. Avoid excessively rounded corners, pill-shaped enclosures or exaggerated bevels.

### 4. Materials and color palette

Match the dark graphite colorway shown in the reference photograph. The aluminum has a subtle cool blue-gray undertone and a finely textured satin anodized finish.

| Component | Approximate color | Hex |
|---|---|---|
| Main aluminum face | Cool graphite | `#535664` |
| Illuminated aluminum | Slate gray | `#696D7B` |
| Upper chamfer | Light gunmetal | `#777C89` |
| Lower chamfer | Dark gunmetal | `#292C36` |
| Outer chassis edges | Charcoal | `#1B1D25` |
| Panel seams | Near black | `#101116` |
| Machined edge highlights | Cool silver | `#9298A6` |
| Button surfaces | Dark graphite | `#35363A` |
| Button recesses | Black | `#0C0D10` |
| OLED cover glass | Smoked black | `#19191B` |
| OLED inactive pixels | Almost black | `#050506` |
| OLED active pixels | Neutral white | `#F5F5F5` |
| Wheel primary | Anodized crimson | `#BC3038` |
| Wheel highlights | Bright metallic red | `#F26368` |
| Wheel shadows | Deep burgundy | `#651016` |

These are visual targets sampled by eye from the photograph. Use gradients and lighting to produce the final appearance.

**Aluminum finish**

- Fine, nearly imperceptible surface grain.
- Low-gloss satin finish.
- Broad, soft specular reflections.
- Very subtle luminance variation across the flat face.
- Crisp reflections confined primarily to chamfered edges.
- Avoid obvious brushed-metal lines, chrome effects or heavy procedural noise.

### 5. Front panel layout

Use the following approximate coordinates as a starting point. The coordinate origin is the upper-left corner of the chassis, with positive X extending right and positive Y extending downward.

All dimensions are in millimeters.

| Element | X | Y | Width | Height |
|---|---:|---:|---:|---:|
| Chassis | 0 | 0 | 84 | 23 |
| Left end cap | 0 | 0 | 3 | 23 |
| ECHO NANO wordmark* | 5 | 7 | 2 | 9 |
| SNOWSKY emblem | 12 | 8.5 | 6 | 6 |
| Display cover glass | 29 | 5 | 43 | 13 |
| OLED active area | 39.3 | 8.7 | 22.4 | 5.6 |
| Right wheel assembly | 74 | 0 | 10 | 23 |
| Exposed red wheel | 77 | 3.5 | 5.5 | 16 |
| Navigation rocker | 42 | 23 | 16 | 1.5 |
| Play/pause button | 61 | 23 | 6.5 | 1.5 |

\*The model wordmark is rotated vertically in this landscape orientation, consistent with the physical device.

Treat these individual component coordinates as adjustable estimates. The overall enclosure dimensions are the authoritative constraint.

### 6. OLED display assembly

The display consists of two visually distinct elements.

**Outer protective glass**

- A long, narrow inset rectangle of dark smoked glass.
- Approximately half the overall width of the device.
- Small corner radii of approximately 0.7 mm.
- Flush with or slightly recessed into the aluminum face.
- Extremely thin dark perimeter seam.
- Subtle diagonal glass reflection running across part of the surface.
- A faint highlight along the upper and left edges.

**Active OLED panel**

- A small monochrome display centered within the much larger protective glass.
- Approximately 0.91 inches diagonally.
- White illuminated pixels against an essentially black background.
- Preserve the substantial inactive black margins surrounding the active display.
- No visible backlighting, gray LCD background or colored illumination.
- Sharp, individually defined pixels with extremely subtle optical bloom.

The active OLED should render the firmware's actual framebuffer at its native resolution, using nearest-neighbor scaling. Avoid font substitution, antialiasing, interpolation or independent recreation of the firmware UI.

The estimated active-area dimensions above assume a 128 × 32 pixel panel. Use the actual firmware configuration as the source of truth for resolution and aspect ratio.

Glass reflections should be rendered as a separate, extremely subtle overlay so they never compromise framebuffer readability.

### 7. Rotary scroll wheel

The red wheel is the most distinctive visual feature of the device and the only strongly saturated color.

It is a cylindrical, anodized red metal knurled wheel integrated into a recessed opening in the right end of the enclosure.

**Geometry**

- Cylinder axis runs horizontally, parallel to the long axis of the device.
- The viewer sees the curved knurled circumference of the cylinder.
- Approximately 15–16 mm in diameter.
- Approximately 5–6 mm wide.
- Centered vertically within the right-end housing.
- Partially surrounded by a protective graphite metal frame.
- Deep black negative space between the wheel and surrounding enclosure.
- Slightly narrower red shoulders on either side of the main knurled surface.
- Small machined bevels on the wheel edges.

**Surface treatment**

- Rich metallic crimson anodized finish.
- Dense, extremely fine, parallel straight knurling.
- Individual machined ridges should remain visible at larger simulator scales.
- Bright, narrow specular highlights along the ridges.
- Deep burgundy shading toward the edges of the visible cylinder.
- A broad soft highlight across the upper portion of the curved surface.

The wheel must have visible cylindrical curvature. Avoid rendering it as a flat red rectangle, circular dial or conventional on-screen volume control.

**Interaction**

- Mouse wheel scrolling over the control generates encoder events.
- Click-and-drag vertically rotates the wheel.
- Clicking the wheel generates its physical button event.
- Support press, hold and release independently.
- Animate the movement of the knurled texture during rotation.
- Keep lighting and specular highlights stationary relative to the enclosure while the underlying texture rotates.

The physical wheel supports volume adjustment, power and display wake functionality. [fiio.com](https://fiio.com/ECHONANO?utm_source=chatgpt.com)

### 8. Bottom-edge buttons

Two physical button assemblies protrude slightly from the lower edge of the chassis in this wheel-right view.

**Navigation rocker**

- Long, narrow, dark graphite button.
- Two independently actionable ends representing previous and next.
- Slightly rounded ends.
- Fine recessed directional markings.
- Subtle highlight along its exposed upper edge.
- Narrow black separation between the button and chassis.

**Play/pause button**

- Located to the right of the navigation rocker, closer to the wheel.
- Approximately 40% of the rocker's length.
- Same material, finish and protrusion height.
- Rounded rectangular profile.

Because the camera is perfectly head-on, only the exposed side profiles of these buttons should be visible. Do not rotate the camera to reveal their top surfaces or relocate them onto the front panel.

Animate button presses with approximately 0.5–0.8 mm of inward travel, accompanied by a small change in contact shadow.

Use invisible expanded hit areas for desktop usability without increasing the apparent physical dimensions of the buttons.

### 9. Branding and engraving

The left portion of the front face contains minimal, understated branding.

- Reproduce the small SNOWSKY snowflake-like geometric emblem.
- Include the small uppercase `ECHO NANO` model designation near the left end cap.
- Both markings should appear laser-engraved or shallowly machined into the aluminum.
- Use dark, low-contrast engraving with a very fine opposing edge highlight.
- Preserve the orientation of the markings relative to the physical enclosure.
- No large FiiO logo, white printed branding or decorative typography.

The large SNOWSKY wordmark and gold Hi-Res Audio badge belong to the rear enclosure and should be omitted.

### 10. Lighting and presentation

Use restrained studio-product lighting.

- Large diffuse light source above and slightly to the left.
- Soft ambient fill.
- Stronger highlights on the upper machined chamfer.
- Darker lower chamfer providing visual depth.
- Ambient occlusion around buttons, seams, display recess and wheel housing.
- Soft, low-opacity contact shadow beneath the device.
- Neutral light-gray or transparent background.

The device should retain convincing three-dimensional material properties while remaining completely orthographic.

### 11. Rendering architecture

Keep the simulator's visual layers separate so the hardware representation remains independent of the firmware.

| Layer | Rendering responsibility |
|---|---|
| 1 | Background and contact shadow |
| 2 | Chassis silhouette and extrusion |
| 3 | Aluminum material, chamfers and seams |
| 4 | Engraved branding |
| 5 | Display recess and inactive glass |
| 6 | Live firmware framebuffer |
| 7 | Glass reflections |
| 8 | Rotary wheel and animated knurling |
| 9 | Physical buttons and press states |
| 10 | Invisible interaction regions |

Cache static rendering layers where possible. Only the framebuffer, wheel and physical button states should require frequent updates.

Keep debugging controls, firmware logs, input diagnostics and simulation settings outside the physical device representation.

---

**Primary design objective:** At normal viewing size, the simulator should resemble a straight-on studio photograph of the actual graphite-and-red ECHO NANO. The user should be able to operate the simulated hardware exactly as they would operate the physical device, with all on-screen content generated by the firmware itself.