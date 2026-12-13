# Optionales Full-Frame-Post-Processing

VERA20K kann eine Effektkette im ReShade-Stil über das fertige Match-Bild
legen. Sie ist reine Darstellung: Simulation, Determinismus und der originale
1:1-Kopierpfad bleiben unverändert, und jeder Effekt ist standardmäßig aus.
Die Kette ist in jedem Build enthalten und wird über die eigenständige Datei
`POSTPROCESS.INI` im Spiel- oder ausgewählten Mod-Ordner eingeschaltet;
Retail-Daten behalten das Originalbild und seine Kosten. Die Datei ist reine
Client-Darstellung: Sie geht nie in die Regeln oder eine Netzwerkvereinbarung
ein. VERA prüft ihre Änderungszeit etwa alle 200 ms und liest sie während eines
Matches neu, sodass eine Wertänderung keinen Neustart braucht. Fehlt die Datei
oder ist sie leer, bleiben alle Effekte aus.

```ini
[PostProcess]
ColorGrade=no
ColorGrade.Brightness=0
ColorGrade.Contrast=1
ColorGrade.Saturation=1
FilmicPass=no
FXAA=no
SMAA=no
DLAA=no
Bloom=no
Bloom.Threshold=0.3
Bloom.Intensity=0.6
Bloom.Radius=1.5
Blur=no
Sharpen=no
Tonemap=no
Deband=no
Clarity=no
Vibrance=no
```

`ColorGrade` arbeitet in linearem RGB; `FilmicPass`, `Colourfulness` und
`Sepia` arbeiten wie ihre ReShade-Quellen im Gamma-Raum. `FXAA`, `SMAA` und
`DLAA` glätten die Darstellung, `Bloom` ist eine vierstufige Bright-Pass-Kette,
und `Deband`, `Clarity`, `Vibrance` sowie `Tonemap` schließen das Bild ab.
Sind alle Effekte aus, gibt der Shader das Quelltexel unverändert zurück, und
der Renderer bleibt bei der Retail-Texturkopie. `ArcaneBloom`, `AmbientLight`,
`MagicBloom`, `PirateBloom`, `DLAA`, `Curve`, `DepthOfField`, `SSAO`, `Lut`
und `Lut.Atlas` werden aus demselben Abschnitt gelesen; die vollständige
Schlüsselliste mit Standardwerten steht oben in `src/rules/post_process.rs`.
`.cube`-Tabellen und ein eigenes `MultiLUT`-PNG werden aus dem Spielordner
neben `RULESMD.INI` geladen; ein leeres `Lut.AtlasFile` nutzt das eingebettete
Blatt.

Die Kette läuft nach der Match-Komposition und erhält das Rechteck des
taktischen Viewports; die Sidebar-Spalte und der untere Streifen außerhalb
bleiben dadurch native Pixel. Fenster-UI und Software-Cursor werden erst nach
der Kette gezeichnet und bleiben unverändert. Ein gezoomtes Match wird nach
dem Zoom-Pass über ein Zwischenbild direkt im Ziel gefiltert.

## Wasseroberfläche

`Water=yes` schaltet einen ReShade-artigen Screen-Space-Wasser-Pass ein. Wie
ein generischer ReShade-Effekt erhält er das zusammengesetzte Bild und den
Szenentiefenpuffer statt spielspezifischer `WATER`/`WATERDEPTH`/`TOPMASK`-
Texturen. Er findet offenes Wasser über den blaugrauen Farbton im Bild,
mittelt ihn in einer Nachbarschaft und nutzt den Tiefenpuffer, um Einheiten,
Brücken, Gebäude oder Auflagen davor unverändert zu lassen. Standardmäßig ist
der Effekt aus.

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

`Sigma` ist der Radius der Wasserfarben-Nachbarschaft in Bildpixeln;
`Magnification` skaliert die rollenden Wellennormalen; `Speed` ist der Divisor
der Frame-Uhr für deren Fortschritt. `Reflection` ist die
Himmelsreflexionsstärke, `Diffuse` die Tiefwasser-Tönungsstärke und
`Specular` die breite Sonnenglanzstärke, jeweils 0..1. `MaxLand` begrenzt den
Ufer-Landfarbenanteil; `LandColor`, `DeepColor` und `ReflectionColor` sind
RGB-Bytes von 0 bis 255. `Water.NormalTexture` und `Water.SkyTexture` benennen
eine Wellennormalen- und eine Himmelsreflexionsdatei (PNG oder JPEG) relativ
zum Spielordner; Unterordner sind erlaubt. Leere Namen oder unlesbare Dateien
behalten die eingebetteten Texturen. Die Normalen werden im ursprünglichen
512×512-Layout abgetastet; andere Größen werden auf dieses Maß gestreckt.
Texturen sind auf 4096 Pixel pro Kante begrenzt. Sidebar und unterer Streifen
liegen außerhalb des Passes.

`WaterRipple` ist ein separater älterer VERA-Effekt und schaltet diesen Pass
nicht ein. Ohne `Water` oder mit `Water=no` bleiben Retail-Bild und
Post-Chain-Pfad byteweise unverändert.
