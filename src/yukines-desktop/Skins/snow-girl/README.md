# Snow Girl

蓝色冰雪主题、成年白发二次元女孩、冰晶电视与蓝白 FC 主机。
从 `Skin > snow-girl` 加载。电视右侧的蓝色电源按钮打开菜单。
背景和电视开口使用真实 PNG alpha。皮肤默认缩放为 100%，使用 `crt` 着色器，游戏视口默认不透明度为 100%。
固定 5:4 PAR，游戏显示为 4:3；透明开口为 712×534。

插画使用内置 imagegen 生成及编辑。最终提示要求：保留白发冰雪女孩和蓝白设备；
人物位于左下，电视占据中央；手柄按键朝向人物，外侧显示背面；
一根连续线从手柄顶部沿电视下方连接至 FC 前部接口，不穿过游戏区域；
保留纤细完整边框；将外部及电视内部棋盘格替换为透明通道，
无法直接输出 alpha 的区域使用纯绿色底供 SkinPack 转换。

运输底图：`tools/YukiNES.SkinPack/assets/snow-girl-matte.png`。
底图开口 712×558；只将电视高度区段调整为 534，边框厚度保持原尺寸，
下方插画整体上移 24。打包命令（在项目根目录执行）：

```powershell
dotnet run --project tools/YukiNES.SkinPack -- tools/YukiNES.SkinPack/assets/snow-girl-matte.png src/YukiNES.Desktop/Skins/snow-girl/skin.png 500 130 712 558 --aspect-4x3
```
