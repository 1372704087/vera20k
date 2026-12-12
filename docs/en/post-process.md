# Optional full-frame post-processing

VERA20K can run a ReShade-style effect chain over the finished match frame.
It is presentation only: the simulation, determinism and the retail 1:1 copy
path are untouched, and every effect defaults off. The chain is in every build
and switches on from the game's `[PostProcess]` section, so retail data keeps
the original picture and its cost.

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
