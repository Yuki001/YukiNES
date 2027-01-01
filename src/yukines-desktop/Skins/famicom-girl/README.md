# Famicom Girl 示例皮肤

原创示例插画：成年二次元女孩拿着红白手柄，面向 CRT 显示器，显示器下方有红白 FC 主机和卡带。
显示器红色电源按钮是菜单入口；角色、边框和主机定义拖动区域。

资源：`skin.png`，1536×1052 RGBA，透明外背景和矩形显示器开口，边缘保留部分 alpha。皮肤默认缩放为 100%，使用 `crt` 着色器，游戏视口默认不透明度为 100%。

使用内置 imagegen 工具生成，未引用第三方角色立绘。工具的本次图像传输输出 RGB，故通过 chroma matte 导入工具生成最终 RGBA；没有把画出的棋盘格当成 alpha。
当前版沿用第一版成年人物和服装，人物缩小放在左下角，双腿采用第二版自然盘坐姿势，大屏幕居中；手柄背面朝向观看者，按键朝向玩家。电视保留奶油色外框和深色内框，机身加高，最终屏幕透明开口按坐标校准为 856×642（4:3）。`aspectRatio: 2` 固定 5:4 PAR，菜单/设置置灰，退出皮肤恢复原全局比例。
源 matte 保存在 `tools/YukiNES.SkinPack/assets/famicom-girl-v5-matte.png`，可复现导入：

```powershell
dotnet run --project tools/YukiNES.SkinPack -- tools/YukiNES.SkinPack/assets/famicom-girl-v5-matte.png src/YukiNES.Desktop/Skins/famicom-girl/skin.png 442 106 856 614 --aspect-4x3
```

打包读取实际绿色开口 `(442,106,856,614)`，将该高度段归一化为 642 像素，其下方整体平移 28 像素。上框、下框原始厚度不变，最终开口 `(442,106,856,642)`，画布高度 1052；菜单/拖动区域同步换算。此高度段内的其他插画元素也会有约 4.56% 的纵向变化。导入器检查开口内部必须是绿色 matte，拒绝通过清除边框强凑比例。

当前版最终插画编辑提示（内置 imagegen；输入为 v4 皮肤，打包工具随后按实际开口归一化）：

> Precise-object edit of original CRT emulator skin. Keep the SAME substantial dark brown inner bevel (~40px thick) AND SAME cream outer border as this reference. Do NOT thin away the dark bevel, and do NOT make the side bevel thicker. Keep screen width856px, and extend screen height from578 to642px by moving its BOTTOM edge downward64px, no change to top or side edges. Green screen approximately x442,y107,width856,height642. Move the lower dark bevel, lower cream border, red base and feet DOWN64px together so their ORIGINAL THICKNESS is unchanged. Upper and side CRT frame must look exactly as original. This yields a4:3 screen, with a visible medium-thickness retro bezel on every side. Speaker grille and menu button stay on right as-is. Lower-right console stays fixed in foreground, partially in front of extended monitor base. Preserve adult girl, outfit, natural crossed legs, shoes, hands, controller and cable exactly. Keep1536x1024canvas, flat #00FF00 technical green in screen and exterior. No text/logo/checkerboard.

上一版腿部编辑提示（内置 imagegen；输入 1 为 v3 人物布局，输入 2 为 v2 腿部姿势参考）：

> Image 1 is the edit target, Image 2 is ONLY a seated leg-pose reference. Change ONLY the lower-body leg pose of the adult gamer in Image 1 to the natural cross-legged seated pose of Image 2, with clearly coherent hips, knees, ankles and feet, relaxed crossed shins and visible casual burgundy sneakers. Preserve Image 1's burgundy skirt and stockings, ivory cardigan, upper-body pose, adult face, hair and red bow, hands and correctly oriented controller. Skirt drapes naturally over lap, neutral gaming posture. Do not use the trousers or sweater from Image 2. Keep the character small in exactly the same lower-left area. Preserve ALL monitor and console geometry, huge central rectangular screen aperture x442 y107 width856 height578, menu button, cable, and1536x1024canvas. Background and screen aperture remain perfectly flat chroma green #00FF00 for RGBA import. No checkerboard, no text, no logos.

上一版人物编辑提示（内置 imagegen；输入 1 为 v2 大屏幕布局，输入 2 为第一版人物）：

> Image 1 is the edit target: new large-screen emulator skin layout. Image 2 is the original adult character reference. Replace ONLY the small lower-left character in Image 1 with the adult woman from Image 2, retaining her dark bob, red ribbon, ivory cardigan with burgundy trim, burgundy skirt and matching stockings. Scale her entire seated figure down to the same small lower-left footprint as Image 1. Keep a neutral seated gaming pose, happy face toward monitor, no emphasis on body parts. Correct controller grip: viewer sees its back/underside, controls face the player; thumbs reach the upward-facing controls and fingers wrap naturally under the controller, anatomically correct hands. Keep Image 1's huge central CRT, exact rectangular aperture x442 y107 width856 height578, red button, console, cable routing, canvas1536x1024 unchanged. Keep flat pure #00FF00 matte in all exterior background and screen aperture for technical RGBA import. No text or logo.

生成提示（第一版）：

> Use case: illustration-story. Asset type: transparent PNG skin for a desktop NES emulator. Create a polished charming anime illustration on a truly transparent background, landscape canvas 1536x1024. An adult anime Famicom girl with dark bob hair, red hair ribbon, ivory and burgundy casual outfit sits on the LEFT holding a wired red and cream controller, smiling toward a vintage CRT monitor on the RIGHT. A red and ivory Japanese FC game console and cartridge sit below the monitor. Isolated cohesive cutout, no room background, tasteful soft semitransparent edge shading. CRITICAL software layout: CRT display faces perfectly straight toward viewer, absolutely no perspective tilt, screen opening is a clean large axis-aligned rectangle located approximately x=800,y=180,width=560,height=525 on 1536x1024 canvas. Screen interior must be fully transparent, with a straight rectangular interior edge; no reflection, no scanlines, no image, no lettering. Girl, cable and console must never cover the screen rectangle. Rich hand drawn cel shading, retro cozy warm colors, beautifully detailed CRT bezel, tiny red power button below screen usable as menu button. Entire character and console fully contained with transparent outer margins. No words, no logo, no watermark. Output real alpha transparency around cutout and inside monitor screen.

最终 matte 编辑提示：

> Change ONLY the checkerboard transparency placeholder regions into a perfectly flat pure chroma green #00FF00 (R=0,G=255,B=0) matte. This is a technical cutout import asset. Preserve girl, monitor outer bezel, FC console, cables exactly as-is. Every checkerboard pixel outside the character and hardware AND within the monitor screen must become pure bright green. No shading, no checkerboard, no pattern in green areas. Crisp silhouettes with antialiasing. Keep full 1536x1024 composition. The solid green matte will be decoded to alpha by the skin packaging tool because current transport cannot retain alpha.
