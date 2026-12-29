---
title: 字体
description: 系统字体与通用字体族、回退列表、从 Rust crate 的资源或 TSX 导入发布 .ttf、.otf、.woff 和 .woff2 文件、在应用运行时注册字体、含多个字重和斜体的字体族，以及在类型化样式和 Tailwind 类中使用字体。
order: 80
group: ui
---

# 字体

除非字体族另有指定（Rust 中的 `.font_family(..)`，TSX 中的 `fontFamily`），文字使用系统字体（iOS 上是 San Francisco，Android 上是 Roboto）。字体族可以是通用字体族、设备上已安装的字体，或随应用发布的字体文件。

## 系统字体与通用字体族

| `fontFamily` | 字体 |
|---|---|
| （不设置）、`"system-ui"`、`"sans-serif"`、`"ui-sans-serif"`、`"-apple-system"` | 系统字体 |
| `"serif"`、`"ui-serif"` | 系统衬线字体（iOS 上是 New York，Android 上是 Noto Serif） |
| `"monospace"`、`"ui-monospace"` | 系统等宽字体（iOS 上是 SF Mono） |
| `"ui-rounded"` | 系统圆体（SF Pro Rounded），仅限 iOS |
| `"ui-cjk"` | 系统为这段文字的语言提供的中文、日文或韩文字体（iOS 上是苹方或 Hiragino Sans）。排在列表最前面时，引号和破折号也用这种语言的字形；浏览器和 Android 12 之前会跳过它 |

系统字体支持 100 到 900 的所有字重。Tailwind 的 `font-sans`、`font-serif` 和 `font-mono` 分别对应前三行；主题设置了字体时，`font-sans` 和 `font-mono` 对应主题的字体（[应用的默认字体](#应用的默认字体)）。

设备上已安装的字体族可以直接用名称指定（iOS 上的 `"Georgia"`、`"Avenir Next"`）。不同平台和系统版本安装的字体各不相同，所以设计依赖的字体请随应用发布。在 iOS 上，不存在的字体族会回退到系统字体，并在日志中输出警告（`font family 'X' is not available`）；指定一个列表可以选择用什么代替（[回退列表](#回退列表)）。

## 发布字体

Rust crate 发布其 `assets/` 目录中的文件：在 `#[native_module]` 函数中调用 `registry.assets(assets!())` 会发布全部文件，`asset!("fonts/Pacifico-Regular.ttf")` 是一个 `FontAsset`，它的 `family` 是字体的字体族名，在 crate 编译时从文件中读取。在 TSX 中，导入一个 `.ttf`、`.otf`、`.woff` 或 `.woff2` 文件，导入的值就是字体的字体族名。两种方式下字体都会在第一帧之前注册，文字首次渲染时即可使用。WOFF 和 WOFF2 文件是压缩过的 TrueType 或 OpenType 字体（WOFF2 文件通常只有其 TrueType 的一半大小，应用的安装包和 Web 的下载都因此更小）：NSH 在所有平台上都把它们当作其中的字体读取：

```tsx tabs
import { Text } from "nsh";
import Pacifico from "./fonts/Pacifico-Regular.ttf";

<Text style={{ fontFamily: Pacifico, fontSize: 30 }}>Custom fonts</Text>
```

```rust tabs
use nsh_core::{element::FontAsset, prelude::*};

const PACIFICO: FontAsset = asset!("fonts/Pacifico-Regular.ttf");

#[native_module("app/native")]
fn native(registry: &mut Registry) {
    registry.assets(assets!());
}

text("Custom fonts").font_family(PACIFICO.family).text_size(px(30.0))
```

`PACIFICO.family` 和 TSX 导入的 `Pacifico` 都是字符串 `"Pacifico"`：它是字体文件中存储的字体族名（优先取排版字体族名，否则取字体族名），而不是文件名。使用资源的值而不是手写名称，可以让两者始终一致；缺失或损坏的文件会让 Rust 构建失败，导入的文件则一定会被打包。

这些文件会像其他[资源](./images-and-assets.md)一样随应用发布。字体只为应用进程注册，不会安装到设备上。

> [!WARNING]
> 在 TSX 中，值从未被使用的导入会被 TypeScript 的导入消除（import elision）移除，字体也随之丢失。如果你只通过名称引用某个字体族（例如在 Tailwind 主题中），请以副作用方式导入文件：`import "./fonts/Inter-Bold.ttf";`。Rust crate 通过 `assets!()` 发布 `assets/` 中的每一个文件。

## 回退列表

`fontFamily` 和 CSS 一样接受列表：用逗号分隔的字体族，按偏好从高到低排列，含空格的名称可加引号也可不加（`"Brand, 'Noto Sans SC', sans-serif"`），加引号的名称保留其中的逗号（`'ACME, Inc'`）。文字用平台拥有的第一个字体族排版，该字体族缺少的字符（其他文字、符号）取自列表中下一个拥有它的字体族，再取自系统的回退字体。借助列表，只覆盖拉丁字母的品牌字体可以用相配的字体显示中文，应用下载的字体在到达之前也可以先用系统字体显示：

```tsx tabs
<Text style={{ fontFamily: "Brand, 'Noto Sans SC', sans-serif" }}>Brand 品牌</Text>
```

```rust tabs
text("Brand 品牌").font_family("Brand, 'Noto Sans SC', sans-serif")
```

各平台都用自己的字体机制保持列表的顺序：iOS 和 macOS 上的级联列表、Windows 上的字体回退（每段一个：取段落第一个样式的列表）、Linux 上的 Pango 字体族列表、Web 上浏览器的列表、GPUI 的回退字体。在 Android 上，文字用它拥有的第一个字体族排版；该字体族是应用注册的字体时，列表中排在它之后的已注册字体是它的回退字体（Android 10 及更高版本）。

## 在应用运行时注册字体

应用发布时还不知道的字体（用户从字体目录中挑选的、服务器随文档发送的、应用自己生成的）在应用运行时注册：Rust 中为 `register_font(data)`，TSX 中为 `registerFont(source)`。它接受 TrueType、OpenType、WOFF 或 WOFF2 数据（在 TSX 中为 `Uint8Array`，或字体文件的 URL：应用自己的文件 `asset:/...`，或网络上的文件，按 `fetch` 的方式读取，因此适用 `network` 权限），并解析为字体的字体族名（在 TSX 中为 `{ family }`）。此后，使用该字体族的文字都会用它排版，字体到达之前已显示的文字也会重新排版：

```tsx tabs
import { registerFont, signal, Text } from "nsh";

const family = signal("");
registerFont("https://fonts.example.com/Brand.woff2").then((font) => family.set(font.family));

<Text style={{ fontFamily: family() }}>Branded</Text>
```

```rust tabs
use nsh_core::prelude::*;

let family = signal(String::new());
spawn(async move {
    let Ok(response) = fetch("https://fonts.example.com/Brand.woff2").await else { return };
    if let Ok(name) = register_font(response.body).await {
        family.set(name);
    }
});
text("Branded").font_family(move || family.get())
```

URL 无法加载或数据不是字体时，`registerFont` 以 `Error` 拒绝；`network` 权限不允许该 URL 或它的重定向时，该 `Error` 的 `code` 为 `"ERR_ACCESS_DENIED"`；Rust 的 `register_font` 解析为原因。再次注册同一字体没有影响。与导入的字体一样，注册的字体只属于该应用，不会安装到设备上。

## 字重与斜体

一个字体族通常由多个文件组成，每个字重和样式一个。逐个发布它们（Rust 中放进 `assets/`，TSX 中逐个导入）；它们会注册在同一个字体族名下，由字重和样式选择具体字形：

```tsx tabs
import { Text } from "nsh";
import Inter from "./fonts/Inter-Regular.ttf";
import "./fonts/Inter-Medium.ttf";
import "./fonts/Inter-Bold.ttf";
import "./fonts/Inter-Italic.ttf";

const body = { fontFamily: Inter, fontSize: 16 } as const;

<Text style={body}>
  Regular, <Text style={{ fontWeight: "500" }}>medium</Text>, <Text style={{ fontWeight: "bold" }}>bold</Text> and{" "}
  <Text style={{ fontStyle: "italic" }}>italic</Text>.
</Text>
```

```rust tabs
// assets/fonts：Inter-Regular.ttf、Inter-Medium.ttf、Inter-Bold.ttf、Inter-Italic.ttf
const INTER: FontAsset = asset!("fonts/Inter-Regular.ttf");

text("Regular, ")
    .font_family(INTER.family)
    .text_size(px(16.0))
    .child(text("medium").font_weight(FontWeight::MEDIUM))
    .child(", ")
    .child(text("bold").font_weight(FontWeight::BOLD))
    .child(" and ")
    .child(text("italic").italic())
    .child(".")
```

当没有已注册字形恰好匹配所需字重时，会使用最接近的一个。字体族没有斜体字形时（例如系统的中文字体，或发布时没带斜体文件的字体族），斜体文字在 iOS 和 Android 上都会把正体字形倾斜后显示，和浏览器一样。缺少某个字重的字形时，两个平台的表现不同：

| | iOS | Android |
|---|---|---|
| 没有对应字重的字形 | 最接近的已注册字形 | 最接近的字形，在适用时由 Android 合成粗体 |

发布你用到的所有字形，才能在两个平台上得到一致的结果。

## 在类型化样式和 Tailwind 类中使用字体

在 Rust 中，任何可以写样式的地方，`.font_family(..)` 都接受资源的字体族，字重方法（`.font_weight(FontWeight::SEMIBOLD)`）选择字形。对于类名，在 `nsh.json` 的 Tailwind 主题中为字体族命名，就可以把它们当作 `font-*` 类使用：

```json
{
  "tailwind": {
    "fontFamily": { "display": "Pacifico", "body": "Inter" }
  }
}
```

```tsx tabs
import { Text } from "nsh";
import "./fonts/Pacifico-Regular.ttf";
import "./fonts/Inter-Regular.ttf";
import "./fonts/Inter-Bold.ttf";

<Text class="font-display text-3xl text-violet-600">Custom fonts</Text>
<Text class="font-body font-bold">Bold Inter</Text>
```

```rust tabs
use nsh_core::element::palette::VIOLET;

text("Custom fonts").font_family(PACIFICO.family).text_3xl().text_color(VIOLET.shade(600))
text("Bold Inter").font_family(INTER.family).font_weight(FontWeight::BOLD)
```

不在主题中登记也可以使用任意字体族：`font-[Pacifico]`。字重类（`font-light`、`font-semibold`、`font-bold` 等）与 `fontWeight` 一样选择字形。视图上的文字样式会传给其内部的文字，因此视图上的 `.font_family(INTER.family)` 或 `<View class="font-body">` 可以为整个页面设置字体族。

## 宿主注册的字体

嵌入 NSH 的应用也可以自己注册这些文件，一次即可供它加载的每个 bundle 使用：Android 的 `NshView.registerFont` 和 iOS 的 `NshAppView.registerFont` 接收字体文件的字节。应用在 `fontFamily` 里写文件里的字体族名（即导入该文件时得到的名字），不再导入文件，因此文件不会打进每个 bundle。加载前注册的字体在该应用的第一帧就可用。

## 应用的默认字体

主题的 `font-sans` 是应用的字体：没有设置自己字体族的文字都用它绘制，Rust 组件和 TSX 都一样，就像网页使用 Tailwind 的 `--font-sans`。`font-mono` 是等宽字体，用于 `font-mono` 类和 `TextView` 中的代码。在应用的主题（`nsh.json` 的 `"theme"`，[用 Rust 开发](./rust.md#主题)）中设置它们，并像上文那样发布字体文件：

```json
{
  "cssVars": {
    "theme": {
      "font-sans": "Inter, sans-serif",
      "font-mono": "JetBrains Mono, monospace"
    }
  }
}
```

完整的回退列表都会保留，与 `fontFamily` 一致（[回退列表](#回退列表)）；列表只包含通用无衬线/衬线字体族（`system-ui`、`sans-serif`、`serif`）时使用系统字体。字体也可以设置在容器上，内部的文字会继承它。

CJK 字体画出的汉字常常比同字号的拉丁字体大。`font-cjk` 给系统字体、`font-sans` 或 `font-mono` 文字中的中文和日文字符（汉字、假名、注音及其标点，以及紧挨着它们的弯引号、破折号和省略号；后引号跟随与它配对的前引号，所以中文里的 `“config.json”` 两侧引号都用 CJK 字体）单独指定字体，`cjk-size-adjust` 缩放它们，与 CSS 在 CJK `@font-face` 上设置 `size-adjust` 的效果一样：`"font-cjk": "'PingFang SC', 'Noto Sans CJK SC', sans-serif"`、`"cjk-size-adjust": "0.94"` 和 `"cjk-size-adjust-min": "11px"` 让它们按 `max(字号 × 0.94, min(字号, 11))` 绘制，旁边的拉丁文字保持原字号。韩文和自己设置了字体族的文字保持原字体与字号。只有文字元素参与：输入框的文字、占位文字以及 `Canvas` 绘制的文字保持各自的字体与字号。

系统的 CJK 字体只有几档固定字重，介于两档之间的字重（例如 560）在有的平台上是 Medium，在有的平台上是 Semibold。`cjk-weight-<字重>` 令牌设置每一档从哪个字重开始，与 `@font-face` 的 `font-weight` 范围作用一样。下面的设置让这些文字中的中文、日文和韩文字符在字重 449 及以下时用 400 绘制，450 到 599 用 500，600 起用 600；旁边的拉丁字母仍使用准确的字重：

```json
{
  "cssVars": {
    "theme": {
      "cjk-weight-400": 100,
      "cjk-weight-500": 450,
      "cjk-weight-600": 600
    }
  }
}
```

`font-smoothing` 设置应用文字的平滑方式，视图自己设置的 [`fontSmoothing`](./text.md) 优先，与网页根元素上的 `-webkit-font-smoothing` 作用一样：`"font-smoothing": "antialiased"` 让应用的所有窗口、对话框、弹出层和输入框在 macOS 上使用更轻的笔画；`"subpixel-antialiased"` 在 Windows 上使用 ClearType，遵循用户的 ClearType 设置，半透明窗口上的文字也一样。默认值是 `"auto"`，使用平台原有的渲染方式。

```tsx tabs
import { mount, View } from "nsh";
import { Window } from "nsh/desktop";

mount(() => (
  <Window id="main">
    <View class="flex-1 font-body">
      <App />
    </View>
  </Window>
));
```

```rust tabs
use nsh_core::{element::desktop::window, prelude::*};

#[component]
pub fn Root() -> impl IntoElement {
    window()
        .id("main")
        .content(view().flex_1().font_family(INTER.family).child(app()))
}
```

## 按语言和文字种类选择字体

用 Rust 编写的 UI 集合可以自己决定每一段文字的字体，做到上面的令牌做不到的事：每个段落按自己的语言使用系统的 CJK 字体，让旁边的拉丁字母字重与它相配，或者让文字与旁边的字母上下居中。给它的 registry 一个 `BlockFonts`：

```rust
use std::collections::HashMap;

use nsh_core::{
    AttributedText, BlockFonts, FontFace, FontFamily, FontProbe, ResolvedTextStyle, RunFont, TextBlock, TextRun,
    TextScript, platform::Locale, prelude::*,
};

#[derive(Default)]
struct Fonts {
    /// 每款字体上移多少，只算一次。
    raises: HashMap<FontFace, f32>,
}

impl BlockFonts for Fonts {
    /// 有假名的文字块是日文，与应用的界面语言无关。
    fn language(&mut self, block: &TextBlock<'_>) -> Locale {
        if block.text.contains(|c| matches!(c, '\u{3041}'..='\u{30FF}')) {
            return Locale::parse("ja").unwrap_or(block.language);
        }
        block.language
    }

    /// 把系统为这种语言选的字体排在最前面，旁边的引号、破折号也用它的字形。
    fn font(&mut self, run: &TextRun, font: RunFont, _probe: FontProbe<'_>) -> RunFont {
        match run.script {
            TextScript::ChineseJapanese => RunFont {
                family: Some(FontFamily::new("ui-cjk, Inter, sans-serif")),
                ..font
            },
            _ => font,
        }
    }

    /// 让文字的中线与 0.7em 高的大写字母对齐。
    fn raise(&mut self, run: &TextRun, font: RunFont, face: Option<FontFace>, text: &str, probe: FontProbe<'_>) -> f32 {
        let Some(face) = face else { return 0.0 };
        *self
            .raises
            .entry(face)
            .or_insert_with(|| 0.35 - middle(run, font, text, probe).unwrap_or(0.35))
    }
}

/// `text` 的中线在基线上方多少 em。
fn middle(run: &TextRun, font: RunFont, text: &str, probe: FontProbe<'_>) -> Option<f32> {
    let mut line = AttributedText { locale: Some(run.language), ..Default::default() };
    line.push(text, ResolvedTextStyle {
        font_family: font.family,
        font_weight: font.weight,
        font_size: run.size,
        ..Default::default()
    });
    let drawn = probe.draw(&line)?;
    let mut rows = drawn.alpha.chunks(drawn.width.max(1)).map(|row| row.iter().any(|alpha| *alpha > 127));
    let (top, bottom) = (rows.clone().position(|inked| inked)?, rows.rposition(|inked| inked)? + 1);
    Some((drawn.baseline - (top + bottom) as f32 / 2.0) / drawn.scale / run.size.0)
}

#[native_module("acme/ui")]
fn native(registry: &mut Registry) {
    registry.block_fonts_from(|| Box::<Fonts>::default());
}
```

- `language` 对每个文字块只问一次，给出整块文字、[应用显示的语言](./i18n.md#应用显示的语言)和用户的首选语言列表。字形、断行和系统回退字体都按它返回的语言来。
- `font` 对一段文字里出现的每种文字（`ChineseJapanese`、`Hangul`、`Other`）各问一次，给出样式和主题已经选好的字体；返回字体族、字重，以及字形上移多少（单位 em）。
- `raise` 对中日韩文字再问一次，这时已经知道它们实际由哪款字体绘制：`FontFace` 是某个字体文件在某一字重下的一款字体。这款字体缺少的字由另一款字体绘制，会单独再问。平台不提供这一信息时（浏览器、Android 12 之前），`face` 是 `None`。
- 返回值里没有字号和行高：行高始终由样式决定，上移的字形不会推动周围的行。
- `FontProbe` 用来测量设备上的字体：`draw` 用任意字体画出一行文字，`faces` 给出这行文字实际使用的字体。两者都需要时间，所以要按 `FontFace` 保存测量结果，它在应用运行期间一直有效；注册了新字体时会调用 `fonts_changed`，表示同样的要求现在可能由另一款字体绘制。
- 输入框的全部文字共用一个字体，所以只问一次，文字为空，种类是 `Other`。

## 让 Windows 上的小字更清晰

Windows 上的灰度文字在任何字号都保持字体本来的形状，所以在 100% 缩放下，小写字母的顶边会落在两行像素之间。应用可以自带一条规则，把它们移到整行像素上。在 UI 集合里调用 `Registry::fit_glyphs_with`，传入一个函数：它拿到字体里各个字符的高度和以像素计的字号，返回一组高度以及各自移到哪里：

```rust
use nsh_core::{FaceHeights, GlyphFit, geometry::ScaledPixels};

/// 18 像素以内，小写字母的顶边落在整像素上。
fn fit(face: &FaceHeights<'_>, size: ScaledPixels) -> Option<GlyphFit> {
    let height = face.of('x')?.1 * size.0;
    let stops = [(0.0, 0.0), (height, height.round())];
    (size.0 <= 18.0)
        .then(|| GlyphFit::new(stops.map(|(from, to)| (ScaledPixels(from), ScaledPixels(to))).to_vec()))
        .flatten()
}

#[native_module("acme/ui")]
fn native(registry: &mut Registry) {
    registry.fit_glyphs_with(fit);
}
```

两个高度之间的部分按比例伸缩，最后一个高度以上的部分跟着它整体移动。字宽不变，换行位置也就不变。设置了 `fontSmoothing: "subpixel-antialiased"` 的文字按 ClearType 自己的规则绘制。

## 字体特性

`fontVariant` 用于开启字体的 OpenType 特性：`"tabular-nums"`、`"proportional-nums"`、`"lining-nums"`、`"oldstyle-nums"` 和 `"small-caps"`（Rust 中的 `.tabular_nums()`、`.small_caps()` 等；[文字](./text.md#文字样式)）。字体本身必须包含这些特性，不同字体的支持情况各异。

对于已有高级属性的特性，优先使用 `fontVariant` 及其类（如 `tabular-nums`）。通过 `fontFeatureSettings` 可以单独设置 OpenType 特性，例如连字和风格集：

```tsx
<Text style={{ fontFeatureSettings: '"liga" off, "ss01" 2' }}>Office</Text>
```

Rust 中的 `font_feature_settings` 接受同样的文本（也接受由标签和数值构造的 `FontFeatureSettings`）：

```rust
text("Office").font_feature_settings("'liga' off, 'ss01' 2")
```

Tailwind：`font-features-['liga'_off,'ss01'_2]` 或 `font-features-[normal]`。

- 标签必须由四个 ASCII 字母、数字或下划线（`[A-Za-z0-9_]{4}`）组成，用单引号或双引号包围，支持 CSS 字符串转义。
- 省略数值或使用 `on` 表示 1，`off` 表示 0。数值范围为 0 到 2,147,483,647。
- 不支持 CSS 注释。输入和规范化后的 CSS 值均不得超过 1,024 字节（Rust 构造函数也检查规范化后的长度）。重复标签以最后一次设置为准。无效或超出限制的设置会被拒绝。
- 设置沿文字树继承。`normal` 清除继承的显式设置，但不清除 `fontVariant`。显式标签覆盖同名的 variant 标签，其余 variant 标签仍然生效。
- NSH 在进程生命周期内保留每种不同的设置。建议复用少量设置，不要持续生成新的组合。
- 对于频繁变化的数字，优先使用 `tabular-nums`。Web 上显式特性需要测量整个字符串，无法复用单个数字和相邻字符对的宽度。

NSH 在 macOS、iOS、Android、Linux、Windows、GPUI 和 Web 上支持这些设置；终端忽略它们。实际字形和度量取决于字体和文字排版引擎。标签语法限于原生特性字符串解析器能够识别的形式。浏览器与原生平台的排版效果可能不同，回退字体也是如此。

在 macOS 和 iOS 的文字排版中，非零 `letterSpacing` 优先于 `"kern" 0`。
在 Windows 上，`fontFeatureSettings` 适用于文字和输入框的占位文字，但不适用于原生 RichEdit 输入框中的可编辑文字。

## 可变字体

`fontWeight` 设置可变字体的字重轴（`wght`）。`fontVariationSettings` 用 CSS 的写法设置其他轴：字宽（`wdth`）、光学尺寸（`opsz`）、笔画粗细等级（`GRAD`），或字体自定义的轴。

```tsx tabs
<Text style={{ fontFamily: RobotoFlex, fontVariationSettings: "'GRAD' 150, 'wdth' 75" }}>Selected</Text>
```

```rust tabs
text("Selected")
    .font_family(ROBOTO_FLEX.family)
    .font_variation_settings("'GRAD' 150, 'wdth' 75")
```

Tailwind：`[font-variation-settings:'GRAD'_150,'wdth'_75]`。提高 `GRAD` 会加粗笔画，但每个字符的宽度不变，因此悬停或选中的行可以突出显示，而文字不会移动：

```tsx
<View class="group">
  <Text class="group-hover:[font-variation-settings:'GRAD'_150]">Inbox</Text>
</View>
```

- 值为数字，超出轴的范围时取最近的端点。字体没有的轴不起作用；字体的文档会列出它支持的轴。
- 设置沿文字树继承。新值整体替换继承的值；`normal` 清除设置。
- 其中的 `wght` 优先于 `fontWeight`。
- 改变立即生效：[过渡](./animation.md)不会为它们生成动画。
- 与字体特性一样，NSH 在进程生命周期内保留每种不同的设置。

NSH 在 macOS、iOS、Android、Linux、Windows 和 Web 上支持这些设置；GPUI 和终端忽略它们。在 Windows 上，它们适用于文字和输入框的占位文字，但不适用于输入框中的可编辑文字。

## 相关内容

- [文字](./text.md)：文字样式、字号以及系统字号设置。
- [Tailwind](./tailwind.md#主题)：主题的各个键。
- [图片与资源](./images-and-assets.md)：应用的文件如何发布。
