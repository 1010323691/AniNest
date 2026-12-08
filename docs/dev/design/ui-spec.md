# AniNest 界面美化方案与设计规范

> 状态：已实现（2026-12-03）。设计稿见 `docs/dev/design/mockup.html`；插画只保留应用内用的 480px 版本，在 `src/assets/illustrations/`。

## 1. 结论

- 基础很好：token 集中在 `src/styles/globals.css`，深浅色、动效、`prefers-reduced-motion`、`public/boot.js` 防闪烁都已具备，主题三态（深色/浅色/跟随系统）也已实现。
- 主要问题有两个：一是界面「干净但没有记忆点」，空状态只有一个 lucide 图标；二是有 6 处提示或加载状态会引起布局位移（见 §3.1）。
- 方向是「克制的萌」：九成界面保持精致中性，萌系只出现在品牌位、空状态、错误页、首启和少量微交互里，正文区、列表、设置页不加装饰。

## 2. 视觉方向

### 2.1 吉祥物「番栖」

Q 版二头身「雪峰王冠骑士」（贴纸风：深藏青细描线、柔和平涂、外围一圈白色贴纸描边）。玫红高马尾，发尾渐变为冰蓝与雪白；琥珀色眼睛；头戴雪山峰形小银冠（冰晶尖、玫红宝石），发间白羽毛与胶片带发饰；银白铠甲配冰晶护肩，玫红白毛边小斗篷，黑色百褶短裙与黑长袜，银白小铠靴。招牌道具是一杆长枪：墨黑玫红缠绳枪杆，银白枪刃，金色藤枝护手嵌嫩芽绿宝石，枪下挂白玫红燕尾胶片小旗与冰蓝飘带。名字与产品同名，叫「番栖」。设定图见 `docs/dev/design/assets/mascot-sheet-v4.png`。2026-12-08 起替换旧版卫衣少女形象（`v3`），所有插画、图标、横幅与安装包图片都已换成新形象。应用图标分两种：macOS Dock 用的 `icon.icns` 保留粉色圆角底板（系统惯例）；Windows 的 exe、任务栏、托盘与 macOS 菜单栏托盘用的 `icon.ico` 及各尺寸 png 是不带底板的透明抠图头像（戴银冠的 Q 版头像）。只用作插画，不做 UI 控件，不在列表或卡片里出现。

出现位置（且只在这些位置）：

| 位置 | 姿态 | 说明 |
|---|---|---|
| 侧栏品牌区 | 头像版 Logo | 现 Logo 保留为折叠态图标，展开态可换成番栖头像 + 字标 |
| 发现：无搜索结果 | 举放大镜东张西望，长枪夹在臂弯 | |
| 番表：本日/关注为空 | 抱着台历打瞌睡，长枪靠在身旁 | |
| 订阅：空 | 抱着爱心 | 配主按钮「去发现」 |
| 下载：空 | 蜷在胶片软垫窝里抱着下载抱枕睡觉，斗篷当被子 | |
| 媒体库：空 | 坐在胶片盘上抱着爆米花 | 配「打开媒体库目录」 |
| 错误页 | 连人带枪被网线缠住、头上冰蓝汗滴 | 语气轻松，按钮仍是「重试」 |
| 关闭到托盘确认 | 上半身挥手道别，长枪扛在肩上 | 弹窗左侧 48px 小图 |

### 2.2 色彩

现有 token 不动，新增四个柔和辅助色，只用于标签、星期色点、插画衬底，不用于按钮和正文：

```css
:root {
  --sakura: #f7c6d3;  --sakura-soft: rgb(247 198 211 / 0.35);
  --mint:   #9fdcc4;  --mint-soft:   rgb(159 220 196 / 0.30);
  --sky:    #a9cdf2;  --sky-soft:    rgb(169 205 242 / 0.30);
  --apricot:#f6d49a;  --apricot-soft:rgb(246 212 154 / 0.32);
  --illust-bg: radial-gradient(closest-side, var(--accent-soft), transparent);
}
.dark {
  --sakura-soft: rgb(247 198 211 / 0.14);
  --mint-soft:   rgb(159 220 196 / 0.12);
  --sky-soft:    rgb(169 205 242 / 0.12);
  --apricot-soft:rgb(246 212 154 / 0.12);
}
```

- 浅色背景 `--bg` 由 `#f5f6f8` 微调为 `#f6f5f8`（略带暖紫，与玫粉更协调）。
- 深色下插画加 `filter: brightness(0.92) saturate(0.95)`，避免发光刺眼。

### 2.3 形状、字体、图标

- 圆角：保留现有 6/8/12/16，新增 `--radius-2xl: 20px` 仅给插画衬底和首启卡片。
- 数字一律 `tabular-nums`（速度、进度、集数、评分），避免数字跳动造成横向抖动。
- 图标继续用 lucide，统一 `strokeWidth 1.75`、圆角端点；激活态 2.1（已是）。不混用填充图标，爱心「已关注」除外。

### 2.4 微交互（全部只动 transform/opacity）

| 交互 | 效果 | 时长 |
|---|---|---|
| 关注 | 爱心 scale 1→1.25→1 + 6 颗小粒子散开 | 360ms |
| 下载完成 | toast 图标换成番栖点头的 24px 小图 | — |
| 主题切换 | 颜色过渡 150ms，仅在切换瞬间给 `html` 加 `.theme-transition` | 150ms |
| 封面悬停 | 现有上浮 4px 保留 | 200ms |

## 3. 无位移规范（硬性）

提示、校验、横幅、加载出现或消失时，任何已有元素的位置和尺寸都不得改变。

### 3.1 现状问题清单

| # | 位置 | 问题 |
|---|---|---|
| 1 | `features/settings/components.tsx` `SettingRow` | error 替换 hint，行数不同时行高跳动；无 hint 的行出现 error 会多出一行 |
| 2 | `features/anime/subscription-panel.tsx` `sub.lastError` | 错误横幅内联插入，下方发布列表整体下推 |
| 3 | `features/download/download-page.tsx` 任务行 `state === "error"` | 错误文字插入，行高变化 |
| 4 | `features/discovery/discovery-page.tsx` 加载更多 | 按钮文案「加载更多 / 加载中…」切换，宽度变化 |
| 5 | `LoadingState`、`ReleaseList` 的 `h-24` 占位 | 占位尺寸与最终内容不一致，加载完成时跳动 |
| 6 | 页面滚动容器 | 内容从不足一屏变为超出时出现滚动条，内容横向左移 10px |

已符合的做法（保留并推广）：Toaster 是 fixed 浮层；设置页版本号用 `invisible` 预留；封面用固定宽高比。

### 3.2 规则

1. **提示走浮层。** toast 固定在右下、固定宽 320px、最多 3 条；新条从下方滑入，旧条用 transform 上移。全局横幅（离线、更新可用）做成顶部居中的浮动胶囊，`position: fixed`，不占文档流。
2. **字段消息共用一个预留槽。** 每个可校验字段下方始终渲染一个高 16px 的 `FieldMessage` 槽：平时显示 hint（或留空），出错时 error 在同一槽内交叉淡入；单行 `truncate`，完整内容放 tooltip。禁止条件渲染新的一行。
3. **加载不换尺寸。** 列表、卡片用与最终布局同尺寸的骨架。按钮进入 loading 时文案不变、宽度锁定：文字 `opacity: 0`，居中叠一个 spinner。
4. **状态位预留。** 卡片、行内的错误或状态用固定尺寸的状态点（8px）加 tooltip/popover 展示详情；需要文字时预留一行，空时 `invisible`。
5. **滚动条预留。** 所有滚动容器加 `scrollbar-gutter: stable`。
6. **动效只用 transform 和 opacity**，不动 width/height/margin/top。折叠面板等用户主动展开的操作除外。
7. **数字等宽**（见 §2.3）。

### 3.3 验收

已在开发服务器（mock 数据）中手动验证：设置页校验错误出现前后行高均为 66px、下一行位置不变，`layout-shift` 记录中无非用户输入造成的位移。后续可把下述检查写成自动化脚本：在 Playwright 中注入 `PerformanceObserver({ type: "layout-shift" })`，依次触发：字段校验错误、toast、订阅错误、加载更多、主题切换。累计 `value` 必须为 0（排除 `hadRecentInput` 的用户主动操作）。（未实现：项目未引入 Playwright。）

## 4. 主题三态

- 选项顺序改为「跟随系统 / 浅色 / 深色」，新安装默认「跟随系统」。`boot.js` 的回退值同步改为跟随系统。
- 插画全部透明底，色板在深浅两套背景上都校验过对比度；深色加 §2.2 的滤镜。
- 标题栏关闭按钮的 `#e81123` 属系统约定色，保留。

## 5. 资源规格

- 路径：`src/assets/illustrations/<name>.webp`，透明底，2 倍图（宽 480px，显示 240px 以内），每张不超过 60KB。
- 仓库只保留界面实际使用的 webp，不另存高清源图。生成方式：cli-manager 的 Codex 生图，以定稿主图与 Q 版图（AniNestPR 仓库 `video/assets/mascot/`）及 `mascot-sheet-v4.png` 为参考图，提示词要求透明背景、Q 版头身比约 1:2.2、外围白色贴纸描边；导出后把 alpha 低于 24 的像素置零去掉杂点，裁边、补成正方形（留约 4% 边距）再缩放，webp 质量自动下调到 60KB 以内。
- 组件：`<Illustration name="download" />`，内部带 `--illust-bg` 柔光衬底，`alt=""`（装饰图），文字信息由标题承担。
- `EmptyState` 增加可选 `illustration` 属性，有插画时替代图标块，尺寸固定 160×160，保证有无插画高度一致。

## 6. 实施步骤（每步一个提交）

1. token：新增辅助色、`--radius-2xl`、`--bg` 微调、`scrollbar-gutter`、`tabular-nums` 工具类、主题切换过渡。
2. 主题：选项顺序与默认值改为跟随系统，同步 `boot.js`。
3. `FieldMessage` 预留槽，修 `SettingRow` 与订阅面板自定义 RSS 字段（问题 1）。
4. `Button` 的 `loading` 属性，修加载更多（问题 4）。
5. 订阅错误、下载任务错误改为状态点 + popover 或预留行（问题 2、3）。
6. 骨架与最终布局对齐（问题 5）。
7. `Illustration` 组件与 7 张插画，替换各页空状态和错误页。
8. 品牌区与关注微交互。
9. Playwright 位移回归检查（未实现）。
