# Optional full-frame post-processing

VERA20K can run a ReShade-style effect chain over the finished match frame.
It is presentation only: the simulation, determinism and the retail 1:1 copy
path are untouched, and every effect defaults off. The chain is in every build
and switches on from a standalone `POSTPROCESS.INI` in the game folder or the
selected mod folder, so retail data keeps the original picture and its cost.
The file is client-side only: it never enters the rules or a network agreement.
VERA checks its modification time about every 200 ms and reloads it while a
match renders, so tuning a value does not need a restart. A missing or empty
file leaves every effect off.

```ini
[PostProcess]
ColorGrade=no
ColorGrade.Brightness=0
ColorGrade.Contrast=1
ColorGrade.Saturation=1
FilmicPass=no
FilmicPass.Strength=0.85
FilmicPass.Fade=0.4
FilmicPass.Contrast=1
FilmicPass.Linearization=0.5
FilmicPass.Bleach=0
FilmicPass.Saturation=-0.15
Colourfulness=no
Colourfulness.Amount=0.4
Colourfulness.LimLuma=0.7
Sepia=no
Sepia.Strength=0.58
Sepia.TintR=0.55
Sepia.TintG=0.43
Sepia.TintB=0.42
FXAA=no
FXAA.Subpix=0.25
FXAA.EdgeThreshold=0.125
FXAA.EdgeThresholdMin=0
SMAA=no
SMAA.Threshold=0.1
SMAA.SearchSteps=8
DLAA=no
DLAA.Strength=1
DLAA.Lambda=3
DLAA.Epsilon=0.05
DLAA.LongEdgeThreshold=0.35
DLAA.EdgeContrast=2
Bloom=no
Bloom.Threshold=0.3
Bloom.Intensity=0.6
Bloom.Radius=1.5
Blur=no
Blur.Radius=2
Blur.Strength=0.5
Sharpen=no
Sharpen.Strength=0.4
Sharpen.Clamp=0.035
Tonemap=no
Tonemap.Operator=Reinhard
Tonemap.Exposure=0.8
Deband=no
Deband.Radius=16
Deband.Threshold=0.02
Deband.Grain=0.02
Clarity=no
Clarity.Radius=5
Clarity.Strength=0.4
Vibrance=no
Vibrance.Amount=0.6
```

`ColorGrade` runs in linear RGB. `FilmicPass`, `Colourfulness` and `Sepia`
run in gamma space, as their ReShade sources do. `FXAA`, `SMAA` and `DLAA`
antialias the presentation; `Bloom` is a four-level bright-pass chain.
`Deband`, `Clarity`, `Vibrance` and `Tonemap` finish the image. With no
effect enabled the shader returns the source texel unchanged, and the
renderer keeps the retail texture copy. `ArcaneBloom`, `AmbientLight`,
`MagicBloom`, `PirateBloom`, `DLAA`, `Curve`, `DepthOfField`, `SSAO`, `Lut`
and `Lut.Atlas` are read from the same section; the complete key list and
defaults live at the top of `src/rules/post_process.rs`. `.cube` tables and a
custom `MultiLUT` PNG are loaded from the game folder (next to `RULESMD.INI`);
an empty `Lut.AtlasFile` uses the sheet shipped in the executable.

The chain runs after the match composition and receives the tactical viewport
rect, so the sidebar column and bottom strip outside it keep their native
pixels. Window UI and the software cursor are drawn after the chain and stay
native too. A zoomed match is filtered in place after the zoom pass through an
intermediate frame.

## Water surface

`Water=yes` adds a ReShade-style screen-space water pass. Like a generic
ReShade effect, it receives the composed frame and the scene depth buffer
rather than engine-specific `WATER`/`WATERDEPTH`/`TOPMASK` textures. It finds
open water from the frame's blue-grey cue, averages that cue over a
neighbourhood, and uses the depth buffer to reject a unit, bridge, building or
overlay drawn in front. The effect is off by default.

```ini
[PostProcess]
Water=no
Water.NormalTexture=
Water.SkyTexture=
Water.Sigma=24
Water.Magnification=1
Water.Speed=30000
Water.Reflection=1
Water.Diffuse=1
Water.Specular=1
Water.MaxLand=0.6
Water.LandColor=153,97,31
Water.DeepColor=13,13,77
Water.ReflectionColor=255,255,255
```

`Sigma` is the water-colour neighbourhood radius in frame pixels.
`Magnification` scales the scrolling wave normals; `Speed` is the divisor of
the frame clock that advances them. `Reflection` is the sky-reflection
strength, `Diffuse` the deep-water tint strength, and `Specular` the broad
sun-sheen strength, all 0..1. `MaxLand` caps the shore land-colour mix;
`LandColor`, `DeepColor` and `ReflectionColor` are RGB bytes.
`Water.NormalTexture` and `Water.SkyTexture` name a wave-normal map and a
sky-reflection image (PNG or JPEG), relative to the game folder; subfolders
are allowed. Empty names, or files that cannot be read, keep the embedded
textures. The normal map is sampled on the authored 512×512 layout, so a
different size is stretched to that scale. Textures are capped at 4096 pixels
per edge. The sidebar and bottom strip stay outside the pass.

`WaterRipple` is a separate, older VERA effect and does not switch this pass
on. An empty or `no` `Water` key keeps the retail frame and post-chain path
byte-for-byte unchanged.
