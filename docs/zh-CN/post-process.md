# 可选的全帧后处理

VERA20K 可以在完成的战斗画面之上运行一条 ReShade 风格的效果链。它只影响
显示：模拟、确定性和原版 1:1 拷贝路径都不变，所有效果默认关闭。效果链编进
每个构建，由游戏的 `[PostProcess]` 段打开；零售数据保持原版画面和开销。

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

`ColorGrade` 在线性 RGB 中运行；`FilmicPass`、`Colourfulness` 和 `Sepia`
按其 ReShade 源码在 gamma 空间运行。`FXAA`、`SMAA`、`DLAA` 负责抗锯齿，
`Bloom` 是四级亮部提取得出的泛光链，`Deband`、`Clarity`、`Vibrance` 和
`Tonemap` 完成画面。所有效果都关闭时着色器原样返回源纹理，渲染器仍走
原版纹理拷贝。`ArcaneBloom`、`AmbientLight`、`MagicBloom`、`PirateBloom`、
`DLAA`、`Curve`、`DepthOfField`、`SSAO`、`Lut` 和 `Lut.Atlas` 也从同一段
读取；完整键名和默认值见 `src/rules/post_process.rs` 顶部。`.cube` 表和
自定义 `MultiLUT` PNG 从游戏目录（`RULESMD.INI` 所在目录）加载；
`Lut.AtlasFile` 为空时使用程序内置的图集。

效果链在战斗合成之后运行，并接收战术视口矩形，因此视口之外的侧边栏
列和底部条保持原版像素。窗口 UI 和软件光标也在效果链之后绘制，不受
滤镜影响。缩放过的战斗画面会在缩放通道之后经过一个中间帧原地过滤。
