# 可选的全帧后处理

VERA20K 可以在完成的战斗画面之上运行一条 ReShade 风格的效果链。它只影响
显示：模拟、确定性和原版 1:1 拷贝路径都不变，所有效果默认关闭。效果链编进
每个构建，由游戏目录或所选 mod 目录中的独立 `POSTPROCESS.INI` 打开，因此
零售数据保持原版画面和开销。该文件只是客户端表现配置，不进入规则，也不进入
联机规则校验。VERA 约每 200 毫秒检查一次修改时间并重读，所以调整参数不需要
重启游戏；文件缺失或为空时所有效果关闭。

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

## 水面效果

`Water=yes` 打开一个 ReShade 风格的屏幕空间水面通道。和通用 ReShade 效果
一样，它接收的是合成画面和场景深度缓冲，而不是游戏专用的
`WATER`/`WATERDEPTH`/`TOPMASK` 纹理。它从画面中的蓝灰色调判断露出水面的
区域，并在邻域内平均；场景深度用于排除画在水面前的单位、桥、建筑或覆盖物。
默认关闭。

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

`Sigma` 是判断水面颜色的邻域半径（按画面像素计）；`Magnification` 缩放滚动
法线；`Speed` 是推进动画的帧时钟除数。`Reflection` 是天空反射强度，
`Diffuse` 是深水染色强度，`Specular` 是较宽的太阳光泽强度，范围均为 0–1；
`MaxLand` 限制岸边陆地色混合比例，`LandColor`、`DeepColor`、
`ReflectionColor` 为 0–255 的 RGB。`Water.NormalTexture` 和
`Water.SkyTexture` 可以指定法线图和天空反射文件（PNG 或 JPEG），路径相对于
游戏文件夹，可以包含子目录；留空或读取失败时使用程序内嵌的同名纹理。法线图
按原效果的 512×512 布局采样，换用其它尺寸时会按固定比例拉伸；贴图边长上限
为 4096。侧边栏和底部条在通道之外，保持原版像素。

`WaterRipple` 是另一套较早的 VERA 效果，不会打开本通道。`Water` 缺省或
写 `no` 时，原版画面和后处理链路径保持逐字节不变。
